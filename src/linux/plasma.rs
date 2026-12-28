//! Janelas abertas dos outros programas, pelo protocolo do KWin
//! (`org_kde_plasma_window_management`, o mesmo da barra do Plasma).
//!
//! Só liga quando uma janela da Ilhota pede (`cx.vigiar_abertas()`), e daí em diante o KWin
//! avisa: nada aqui consulta de tempos em tempos.
//!
//! Permissão: no Plasma 6.8 qualquer programa fora de sandbox recebe o protocolo. Nas
//! versões antigas o KWin só o entrega a quem tem `X-KDE-Wayland-Interfaces` no `.desktop`
//! (o nosso, em `install.rs`, tem). Negado, chega `Evento::Abertas(None)` e a dock fica só
//! com os fixados.

use super::janelas::Host;
use smithay_client_toolkit::registry::RegistryState;
use std::sync::Arc;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

/// Gerado do XML do pacote plasma-wayland-protocols (LGPL-2.1-or-later, ver o arquivo).
#[allow(non_upper_case_globals, non_camel_case_types, dead_code, unused, clippy::all)]
mod proto {
    use wayland_client;
    use wayland_client::protocol::*;
    pub mod __interfaces {
        use wayland_client::backend as wayland_backend;
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("src/linux/protocolos/plasma-window-management.xml");
    }
    use self::__interfaces::*;
    wayland_scanner::generate_client_code!("src/linux/protocolos/plasma-window-management.xml");
}

use proto::org_kde_plasma_window::{Event as EvJanela, OrgKdePlasmaWindow};
use proto::org_kde_plasma_window_management::{Event as EvLista, OrgKdePlasmaWindowManagement};

const ATIVA: u32 = 1;
const MINIMIZADA: u32 = 2;
const TELA_CHEIA: u32 = 8;
const ATENCAO: u32 = 0x80;
const FORA_DA_BARRA: u32 = 0x1000;

/// Uma janela aberta de outro programa.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aberta {
    pub id: u32,
    /// Identificador do KWin (serve no D-Bus dele).
    pub uuid: String,
    pub app_id: String,
    pub titulo: String,
    /// Ícone do tema, quando o programa diz qual é.
    pub icone: String,
    pub pid: u32,
    /// Janela mãe (diálogos), 0 = nenhuma.
    pub mae: u32,
    /// x, y, largura, altura em pixels lógicos da área de trabalho.
    pub geo: (i32, i32, i32, i32),
    estado: u32,
}

impl Aberta {
    #[cfg(test)]
    pub fn com_estado(mut self, e: u32) -> Aberta {
        self.estado = e;
        self
    }
    pub fn maximizada(&self) -> bool {
        self.estado & 4 != 0
    }
    pub fn ativa(&self) -> bool {
        self.estado & ATIVA != 0
    }
    pub fn minimizada(&self) -> bool {
        self.estado & MINIMIZADA != 0
    }
    pub fn tela_cheia(&self) -> bool {
        self.estado & TELA_CHEIA != 0
    }
    pub fn pede_atencao(&self) -> bool {
        self.estado & ATENCAO != 0
    }
    /// O programa pediu para não aparecer em barras.
    pub fn fora_da_barra(&self) -> bool {
        self.estado & FORA_DA_BARRA != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Acao {
    Ativar,
    Minimizar,
    Fechar,
}

struct Item {
    j: Aberta,
    p: OrgKdePlasmaWindow,
    /// O KWin manda tudo em pedaços e fecha com `initial_state`: antes disso não mostra.
    pronta: bool,
}

#[derive(Default)]
pub struct Plasma {
    gestor: Option<OrgKdePlasmaWindowManagement>,
    itens: Vec<Item>,
    prox: u32,
    mesa: bool,
    /// Algo mudou desde o último aviso às janelas.
    pub mudou: bool,
}

impl Plasma {
    pub(super) fn ligar(&mut self, reg: &RegistryState, qh: &QueueHandle<Host>) {
        if self.gestor.is_none() {
            // 17: a lista passa a vir por uuid e sem a ordem embutida
            self.gestor = reg.bind_one(qh, 17..=18, ()).ok();
            if self.gestor.is_none() {
                crate::log("dock: o compositor não deixou ver as janelas abertas; só os fixados funcionam");
            }
        }
        self.mudou = true;
    }

    /// `None`: o compositor não oferece (ou negou) a lista.
    pub fn lista(&self) -> Option<Arc<Vec<Aberta>>> {
        self.gestor.as_ref()?;
        Some(Arc::new(self.itens.iter().filter(|i| i.pronta).map(|i| i.j.clone()).collect()))
    }

    pub fn agir(&self, id: u32, a: Acao) {
        let Some(i) = self.itens.iter().find(|i| i.j.id == id) else { return };
        match a {
            // ativar uma minimizada não basta em todas as versões: tira o minimizado junto
            Acao::Ativar => i.p.set_state(ATIVA | MINIMIZADA, ATIVA),
            Acao::Minimizar => i.p.set_state(MINIMIZADA, MINIMIZADA),
            Acao::Fechar => i.p.close(),
        }
    }

    /// Para onde o KWin anima a janela ao minimizar (`None` = como antes), relativo a `s`.
    pub fn icone_em(&self, id: u32, s: &WlSurface, r: Option<(u32, u32, u32, u32)>) {
        let Some(i) = self.itens.iter().find(|i| i.j.id == id) else { return };
        match r {
            Some((x, y, w, h)) => i.p.set_minimized_geometry(s, x, y, w, h),
            None => i.p.unset_minimized_geometry(s),
        }
    }

    /// Mostra a área de trabalho, ou devolve as janelas.
    pub fn mostrar_mesa(&self) {
        if let Some(g) = &self.gestor {
            g.show_desktop(!self.mesa as u32);
        }
    }
}

impl Dispatch<OrgKdePlasmaWindowManagement, ()> for Host {
    fn event(h: &mut Self, g: &OrgKdePlasmaWindowManagement, e: EvLista, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        match e {
            EvLista::WindowWithUuid { uuid, .. } => {
                h.plasma.prox += 1;
                let id = h.plasma.prox;
                let p = g.get_window_by_uuid(uuid.clone(), qh, id);
                h.plasma.itens.push(Item { j: Aberta { id, uuid, ..Default::default() }, p, pronta: false });
            }
            EvLista::ShowDesktopChanged { state } => h.plasma.mesa = state != 0,
            _ => {}
        }
    }
}

impl Dispatch<OrgKdePlasmaWindow, u32> for Host {
    fn event(h: &mut Self, p: &OrgKdePlasmaWindow, e: EvJanela, id: &u32, _: &Connection, _: &QueueHandle<Self>) {
        let mae = match &e {
            EvJanela::ParentWindow { parent } => parent.as_ref().and_then(|m| h.plasma.itens.iter().find(|i| i.p.id() == m.id())).map_or(0, |i| i.j.id),
            _ => 0,
        };
        let Some(n) = h.plasma.itens.iter().position(|i| i.j.id == *id) else { return };
        if matches!(e, EvJanela::Unmapped) {
            h.plasma.itens.remove(n);
            p.destroy();
            h.plasma.mudou = true;
            return;
        }
        let i = &mut h.plasma.itens[n];
        let antes = (i.pronta, i.j.clone());
        match e {
            EvJanela::TitleChanged { title } => i.j.titulo = title,
            EvJanela::AppIdChanged { app_id } => i.j.app_id = app_id,
            EvJanela::StateChanged { flags } => i.j.estado = flags,
            EvJanela::ThemedIconNameChanged { name } => i.j.icone = name,
            EvJanela::PidChanged { pid } => i.j.pid = pid,
            EvJanela::Geometry { x, y, width, height } => i.j.geo = (x, y, width as i32, height as i32),
            EvJanela::ParentWindow { .. } => i.j.mae = mae,
            EvJanela::InitialState => i.pronta = true,
            _ => {}
        }
        h.plasma.mudou |= i.pronta && antes != (true, i.j.clone());
    }
}
