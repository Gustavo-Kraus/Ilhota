//! Página "Conexões": pontos TCP e UDP com o processo dono, em lista ou agrupados
//! por programa, com filtros, busca por porta e encerramento de conexão TCP IPv4.

#[cfg_attr(windows, path = "../sis_conexoes.rs")]
#[cfg_attr(not(windows), path = "../sis_conexoes_linux.rs")]
mod sis;

use super::servicos::comum::{self, Vigia};
use crate::render::{Align, Rect};
use crate::platform::por_sistema;
use crate::tarefas::base::*;
use crate::tarefas::coleta::Proc;
use crate::tarefas::pagina::{Dados, Efeito, ItemMenu, Pagina, VK_DELETE, VK_DOWN, VK_LEFT, VK_RETURN, VK_RIGHT, VK_UP};
use sis::{encerravel, Conexao};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

const AGRUPADO: u16 = 1;
const LISTA: u16 = 2;
const OCULTAR: u16 = 3;
const FILTRO_PROTOCOLO: u16 = 4;
const FILTRO_ESTADO: u16 = 5;
const IR: u32 = 6;
const ENCERRAR: u32 = 7;
/// Menus dos filtros: base + índice.
const PROTOCOLO: u32 = 10;
const ESTADO: u32 = 20;
const PROTOCOLOS: [&str; 5] = ["Todos", "TCP", "TCP v6", "UDP", "UDP v6"];
const ESTADOS: [&str; 3] = ["Todos", "Escutando", "Estabelecida"];

fn estado_nome(e: u32) -> &'static str {
    match e {
        1 => "Fechada",
        2 => "Escutando",
        3 => "SYN enviado",
        4 => "SYN recebido",
        5 => "Estabelecida",
        6 => "FIN espera 1",
        7 => "FIN espera 2",
        8 => "Espera fechar",
        9 => "Fechando",
        10 => "Último ACK",
        11 => "Tempo de espera",
        _ => "",
    }
}

/// Nome, chave do ícone e a chave do grupo do dono.
fn dono(pid: u32, procs: &HashMap<u32, &Proc>) -> (String, String, String) {
    match procs.get(&pid) {
        _ if pid == 0 => (por_sistema("Sem processo", "Do sistema").into(), String::new(), "\0sem".into()),
        Some(p) => (p.titulo.clone(), p.chave_icone().into(), if !p.app.is_empty() || p.caminho.is_empty() { p.grupo() } else { p.caminho.to_lowercase() }),
        None => ("Processo encerrado".into(), String::new(), "\0fim".into()),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Linha {
    Grupo { chave: String, titulo: String, caminho: String, n: usize, aberto: bool },
    Conexao { c: Conexao, titulo: String, caminho: String, filha: bool },
}

#[derive(Clone, PartialEq, Debug)]
enum Sel {
    Grupo(String),
    Conexao(Conexao),
}

fn sel_de(l: &Linha) -> Sel {
    match l {
        Linha::Grupo { chave, .. } => Sel::Grupo(chave.clone()),
        Linha::Conexao { c, .. } => Sel::Conexao(*c),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Col {
    Processo,
    Pid,
    Protocolo,
    Local,
    PortaLocal,
    Remoto,
    PortaRemota,
    Estado,
}

const COLUNAS: [Col; 8] = [Col::Processo, Col::Pid, Col::Protocolo, Col::Local, Col::PortaLocal, Col::Remoto, Col::PortaRemota, Col::Estado];

pub struct Conexoes {
    lista: Vec<Conexao>,
    carregado: bool,
    vigia: Vigia<Vec<Conexao>>,
    col: Col,
    inverte: bool,
    agrupado: bool,
    ocultar: bool,
    protocolo: usize,
    estado: usize,
    busca: String,
    abertos: HashSet<String>,
    sel: Option<Sel>,
    rol: Rolagem,
    aviso: Option<String>,
    pintadas: Vec<Linha>,
    pendente: Option<Conexao>,
}

impl Default for Conexoes {
    fn default() -> Self {
        Conexoes {
            lista: Vec::new(),
            carregado: false,
            vigia: Default::default(),
            col: Col::PortaLocal,
            inverte: false,
            agrupado: false,
            ocultar: false,
            protocolo: 0,
            estado: 0,
            busca: String::new(),
            abertos: HashSet::new(),
            sel: None,
            rol: Default::default(),
            aviso: None,
            pintadas: Vec::new(),
            pendente: None,
        }
    }
}

impl Conexoes {
    /// Filtra e ordena; no modo agrupado, junta por programa (mantendo essa ordem).
    fn linhas(&self, procs: &[Proc]) -> Vec<Linha> {
        let mapa: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
        let b = self.busca.trim().to_lowercase();
        // só números = porta exata
        let porta = b.parse::<u16>().ok();
        let mut v: Vec<(Conexao, String, String, String)> = self
            .lista
            .iter()
            .filter(|c| {
                let protocolo = match self.protocolo {
                    1 => !c.udp && !c.v6(),
                    2 => !c.udp && c.v6(),
                    3 => c.udp && !c.v6(),
                    4 => c.udp && c.v6(),
                    _ => true,
                };
                let estado = match self.estado {
                    1 => c.estado == 2,
                    2 => c.estado == 5,
                    _ => true,
                };
                protocolo && estado
            })
            .map(|c| {
                let (titulo, caminho, chave) = dono(c.pid, &mapa);
                (*c, titulo, caminho, chave)
            })
            .filter(|(c, titulo, caminho, _)| {
                // do sistema: sem dono, System ou programa da pasta do Windows
                let sistema = if cfg!(windows) { c.pid <= 4 || caminho.to_lowercase().starts_with("c:\\windows\\") } else { c.pid <= 1 };
                if self.ocultar && sistema {
                    return false;
                }
                if let Some(p) = porta {
                    return c.porta_local == p || c.remoto.is_some_and(|r| r.1 == p);
                }
                b.is_empty() || titulo.to_lowercase().contains(&b) || c.local.to_string().contains(&b) || c.remoto.is_some_and(|r| r.0.to_string().contains(&b))
            })
            .collect();
        v.sort_by(|(a, na, ..), (b, nb, ..)| {
            let o = match self.col {
                Col::Processo => na.to_lowercase().cmp(&nb.to_lowercase()),
                Col::Pid => a.pid.cmp(&b.pid),
                Col::Protocolo => (a.udp, a.v6()).cmp(&(b.udp, b.v6())),
                Col::Local => a.local.cmp(&b.local),
                Col::PortaLocal => a.porta_local.cmp(&b.porta_local),
                Col::Remoto => a.remoto.cmp(&b.remoto),
                Col::PortaRemota => a.remoto.map(|r| r.1).cmp(&b.remoto.map(|r| r.1)),
                Col::Estado => estado_nome(a.estado).cmp(estado_nome(b.estado)),
            };
            let o = if self.inverte { o.reverse() } else { o };
            o.then((a.porta_local, a.udp, a.local, a.remoto).cmp(&(b.porta_local, b.udp, b.local, b.remoto)))
        });
        let linha = |(c, titulo, caminho, _): (Conexao, String, String, String), filha| Linha::Conexao { c, titulo, caminho, filha };
        if !self.agrupado {
            return v.into_iter().map(|x| linha(x, false)).collect();
        }
        let mut grupos: Vec<Vec<(Conexao, String, String, String)>> = Vec::new();
        let mut onde = HashMap::new();
        for x in v {
            let i = *onde.entry(x.3.clone()).or_insert_with(|| {
                grupos.push(Vec::new());
                grupos.len() - 1
            });
            grupos[i].push(x);
        }
        let mut out = Vec::new();
        for g in grupos {
            if g.len() == 1 {
                out.extend(g.into_iter().map(|x| linha(x, false)));
                continue;
            }
            // a busca abre os grupos que casaram
            let aberto = !b.is_empty() || self.abertos.contains(&g[0].3);
            out.push(Linha::Grupo { chave: g[0].3.clone(), titulo: g[0].1.clone(), caminho: g[0].2.clone(), n: g.len(), aberto });
            if aberto {
                out.extend(g.into_iter().map(|x| linha(x, true)));
            }
        }
        out
    }

    /// A conexão selecionada, se ainda estiver aparecendo.
    fn selecionada(&self) -> Option<Conexao> {
        match &self.sel {
            Some(Sel::Conexao(c)) if self.pintadas.iter().any(|l| matches!(l, Linha::Conexao { c: o, .. } if o == c)) => Some(*c),
            _ => None,
        }
    }

    /// PID da seleção (grupo: só se todas forem do mesmo processo).
    fn pid_selecionado(&self, procs: &[Proc]) -> Option<u32> {
        let pid = match &self.sel {
            Some(Sel::Conexao(c)) => c.pid,
            Some(Sel::Grupo(chave)) => {
                let mapa: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
                let mut pids = self.lista.iter().filter(|c| dono(c.pid, &mapa).2 == *chave).map(|c| c.pid);
                let p = pids.next()?;
                pids.all(|o| o == p).then_some(p)?
            }
            None => return None,
        };
        mapa_tem(procs, pid).then_some(pid)
    }

    fn pedir_encerrar(&mut self) -> Efeito {
        let Some(c) = self.selecionada().filter(encerravel) else { return Efeito::Nada };
        let (ip, porta) = c.remoto.unwrap_or((c.local, 0));
        let texto = format!("Encerrar a conexão {}:{} → {ip}:{porta} (PID {})? O programa dono pode perder dados em trânsito.", c.local, c.porta_local, c.pid);
        self.pendente = Some(c);
        Efeito::Confirmar { titulo: "Encerrar conexão".into(), texto, codigo: 0 }
    }

    fn abrir_grupo(&mut self, i: usize) {
        if let Some(Linha::Grupo { chave, .. }) = self.pintadas.get(i) {
            let chave = chave.clone();
            if !self.abertos.remove(&chave) {
                self.abertos.insert(chave);
            }
        }
    }

    fn mover(&mut self, delta: i32) {
        if self.pintadas.is_empty() {
            return;
        }
        let pos = self.pintadas.iter().position(|l| Some(sel_de(l)) == self.sel);
        let novo = pos.map_or(0, |p| (p as i32 + delta).clamp(0, self.pintadas.len() as i32 - 1) as usize);
        self.sel = Some(sel_de(&self.pintadas[novo]));
        self.rol.mostrar(novo);
    }
}

fn mapa_tem(procs: &[Proc], pid: u32) -> bool {
    pid != 0 && procs.iter().any(|p| p.pid == pid)
}

fn icone(ui: &mut Ui, linha: Rect, x: f32, caminho: &str) {
    let lado = ui.px(16.0);
    let ir = Rect::new(x, linha.y + ((linha.h - lado) / 2.0).round(), lado, lado);
    if !ui.icone_de(caminho, ir) {
        ui.icone('\u{E737}', ir, 13.0, cor::TEXTO3);
    }
}

fn desenhar_linha(ui: &mut Ui, i: usize, linha: Rect, cel: &[Rect], l: &Linha) {
    match l {
        Linha::Grupo { titulo, caminho, n, aberto, .. } => {
            let seta = Rect::new(cel[0].x - ui.px(8.0), linha.y, ui.px(18.0), linha.h);
            ui.icone(if *aberto { '\u{E70D}' } else { '\u{E76C}' }, seta, 8.0, cor::TEXTO2);
            ui.hit(seta, Id::Abrir(i));
            icone(ui, linha, cel[0].x + ui.px(12.0), caminho);
            let tx = cel[0].x + ui.px(40.0);
            ui.texto(&format!("{titulo} ({n})"), Rect::new(tx, linha.y, (cel[0].x + cel[0].w - tx).max(0.0), linha.h), 13.0, cor::TEXTO, Align::Left);
        }
        Linha::Conexao { c, titulo, caminho, filha } => {
            let x = cel[0].x + ui.px(if *filha { 24.0 } else { 0.0 });
            icone(ui, linha, x, caminho);
            let tx = x + ui.px(28.0);
            ui.texto(titulo, Rect::new(tx, linha.y, (cel[0].x + cel[0].w - tx).max(0.0), linha.h), 13.0, cor::TEXTO, Align::Left);
            let pid = if cfg!(not(windows)) && c.pid == 0 { "—".to_string() } else { c.pid.to_string() };
            ui.texto(&pid, cel[1], 12.5, cor::TEXTO3, Align::Right);
            let proto = if c.udp { "UDP" } else { "TCP" };
            ui.texto(proto, cel[2], 13.0, cor::TEXTO, Align::Left);
            if c.v6() {
                let px = cel[2].x + ui.largura(proto, 13.0) + ui.px(8.0);
                ui.pilula(px, linha.y + linha.h / 2.0, "v6", cor::TEXTO2);
            }
            ui.mono(&c.local.to_string(), cel[3], 12.5, cor::TEXTO, Align::Left);
            ui.mono(&c.porta_local.to_string(), cel[4], 12.5, cor::TEXTO, Align::Right);
            if let Some((ip, p)) = c.remoto {
                ui.mono(&ip.to_string(), cel[5], 12.5, cor::TEXTO3, Align::Left);
                ui.mono(&p.to_string(), cel[6], 12.5, cor::TEXTO3, Align::Right);
            }
            let bolinha = match c.estado {
                2 => cor::DESTAQUE,
                5 => cor::REDE,
                _ => cor::TEXTO3,
            };
            ui.r.circle(cel[7].x + ui.px(3.0), linha.y + linha.h / 2.0, 3.5 * ui.r.scale, bolinha);
            let st = Rect::new(cel[7].x + ui.px(14.0), linha.y, (cel[7].w - ui.px(14.0)).max(0.0), linha.h);
            ui.texto(estado_nome(c.estado), st, 13.0, cor::TEXTO, Align::Left);
        }
    }
}

impl Pagina for Conexoes {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        self.vigia.desenhada();
        // com a atualização pausada não chega amostra: a carga sai daqui
        if !self.carregado || self.vigia.urgente() {
            self.amostra(d);
        }
        if let Some(l) = self.vigia.pronto() {
            (self.lista, self.carregado) = (l, true);
        }
        let linhas = self.linhas(&d.procs);
        let n = |f: fn(&&Conexao) -> bool| self.lista.iter().filter(f).count();
        let contagem = if self.carregado { format!("Escutando {} · Estabelecidas {} · UDP {}", n(|c| c.estado == 2), n(|c| c.estado == 5), n(|c| c.udp)) } else { "Carregando…".into() };
        let dentro = comum::cartao_com_rodape(ui, area, &contagem, "Clique duas vezes numa conexão para ir ao processo.", self.aviso.as_deref());
        // os endereços encolhem na janela estreita para o nome do processo caber
        let logico = dentro.w / ui.r.scale;
        let end = ((logico - 540.0 - 220.0) / 2.0).clamp(110.0, 222.0);
        let col = |titulo, largura, alinhar| Coluna { titulo, total: None, largura, alinhar };
        let colunas = [
            col("Processo", 0.0, Align::Left),
            col("PID", 68.0, Align::Right),
            col("Protocolo", 104.0, Align::Left),
            col("Endereço local", end, Align::Left),
            col("Porta local", 108.0, Align::Right),
            col("Endereço remoto", end + 16.0, Align::Left),
            col("Porta remota", 108.0, Align::Right),
            col("Estado", 136.0, Align::Left),
        ];
        let c = COLUNAS.iter().position(|c| *c == self.col).unwrap_or(0);
        let sel = &self.sel;
        ui.tabela(
            dentro,
            &colunas,
            (c, !self.inverte),
            linhas.len(),
            &mut self.rol,
            &|i| if sel.as_ref() == Some(&sel_de(&linhas[i])) { Estado::Marcada } else { Estado::Normal },
            &mut |ui, i, linha, cel| desenhar_linha(ui, i, linha, cel, &linhas[i]),
        );
        comum::seta_filtro(ui, dentro, &colunas, 2, self.protocolo != 0, Id::Botao(FILTRO_PROTOCOLO));
        comum::seta_filtro(ui, dentro, &colunas, 7, self.estado != 0, Id::Botao(FILTRO_ESTADO));
        self.pintadas = linhas;
    }

    fn clicar(&mut self, id: Id, _d: &Dados) -> Efeito {
        let menu = |nomes: &[&str], base: u32, atual: usize| Efeito::Menu(nomes.iter().enumerate().map(|(i, n)| ItemMenu { marcado: i == atual, ..ItemMenu::novo(base + i as u32, n) }).collect());
        match id {
            Id::Linha(i) => {
                self.sel = self.pintadas.get(i).map(sel_de);
                self.aviso = None;
            }
            Id::Abrir(i) => self.abrir_grupo(i),
            Id::Coluna(i) => {
                let c = COLUNAS[i.min(COLUNAS.len() - 1)];
                self.inverte = self.col == c && !self.inverte;
                self.col = c;
            }
            Id::Botao(AGRUPADO) => self.agrupado = true,
            Id::Botao(LISTA) => self.agrupado = false,
            Id::Botao(OCULTAR) => self.ocultar = !self.ocultar,
            Id::Botao(FILTRO_PROTOCOLO) => return menu(&PROTOCOLOS, PROTOCOLO, self.protocolo),
            Id::Botao(FILTRO_ESTADO) => return menu(&ESTADOS, ESTADO, self.estado),
            _ => {}
        }
        Efeito::Nada
    }

    fn duplo(&mut self, id: Id, d: &Dados) -> Efeito {
        let Id::Linha(i) = id else { return self.clicar(id, d) };
        match self.pintadas.get(i) {
            Some(Linha::Grupo { .. }) => self.abrir_grupo(i),
            Some(Linha::Conexao { c, .. }) if mapa_tem(&d.procs, c.pid) => return Efeito::SelecionarPid(c.pid),
            _ => {}
        }
        Efeito::Nada
    }

    fn menu(&mut self, id: Id, d: &Dados) -> Vec<ItemMenu> {
        let (Id::Linha(i) | Id::Abrir(i)) = id else { return Vec::new() };
        self.sel = self.pintadas.get(i).map(sel_de);
        let mut v = vec![ItemMenu { ativo: self.pid_selecionado(&d.procs).is_some(), ..ItemMenu::novo(IR, "Ir para o processo") }];
        // no Linux só o administrador derruba a conexão de um programa
        if let Some(c) = self.selecionada().filter(|_| cfg!(windows)) {
            v.push(ItemMenu { ativo: encerravel(&c), ..ItemMenu::novo(ENCERRAR, "Encerrar conexão") });
        }
        v
    }

    fn escolher(&mut self, item: u32, d: &Dados) -> Efeito {
        match item {
            IR => return self.pid_selecionado(&d.procs).map_or(Efeito::Nada, Efeito::SelecionarPid),
            ENCERRAR => return self.pedir_encerrar(),
            i if (PROTOCOLO..PROTOCOLO + PROTOCOLOS.len() as u32).contains(&i) => self.protocolo = (i - PROTOCOLO) as usize,
            i if (ESTADO..ESTADO + ESTADOS.len() as u32).contains(&i) => self.estado = (i - ESTADO) as usize,
            _ => return Efeito::Nada,
        }
        self.rol.pos = 0.0;
        Efeito::Nada
    }

    fn confirmado(&mut self, _codigo: u32, _d: &Dados) -> Efeito {
        let Some(c) = self.pendente.take() else { return Efeito::Nada };
        Efeito::Executar { codigo: 0, acao: Box::new(move || sis::encerrar(&c)) }
    }

    fn concluido(&mut self, _codigo: u32, erro: Option<String>) {
        self.aviso = erro;
        self.vigia.recarregar();
    }

    fn tecla(&mut self, vk: u16, _ctrl: bool, d: &Dados) -> Option<Efeito> {
        match vk {
            v if v == VK_DELETE.0 && self.busca.is_empty() => return Some(self.pedir_encerrar()),
            v if v == VK_DOWN.0 || v == VK_UP.0 => self.mover(if v == VK_DOWN.0 { 1 } else { -1 }),
            v if v == VK_RIGHT.0 || v == VK_LEFT.0 => {
                if let Some(Sel::Grupo(chave)) = &self.sel {
                    if v == VK_RIGHT.0 {
                        self.abertos.insert(chave.clone());
                    } else {
                        self.abertos.remove(chave);
                    }
                }
            }
            v if v == VK_RETURN.0 => {
                if let Some(Sel::Grupo(chave)) = self.sel.clone() {
                    if !self.abertos.remove(&chave) {
                        self.abertos.insert(chave);
                    }
                } else {
                    return Some(self.pid_selecionado(&d.procs).map_or(Efeito::Nada, Efeito::SelecionarPid));
                }
            }
            _ => return None,
        }
        Some(Efeito::Nada)
    }

    fn roda(&mut self, delta: f32, _x: f32, _y: f32) {
        self.rol.rolar(delta);
    }

    fn arrastar(&mut self, _id: Id, _x: f32, y: f32) {
        self.rol.arrastar(y);
    }

    fn dica_busca(&self) -> Option<&'static str> {
        Some("Porta, endereço ou processo, ex.: 8080")
    }

    fn busca(&mut self) -> Option<&mut String> {
        Some(&mut self.busca)
    }

    fn buscou(&mut self) {
        self.rol.pos = 0.0;
    }

    fn botoes(&self, _d: &Dados) -> Vec<BotaoBarra> {
        let b = |id, icone, marcado| BotaoBarra { id, icone, texto: "", marcado, ativo: true };
        vec![b(AGRUPADO, '\u{F0E2}', self.agrupado), b(LISTA, '\u{EA37}', !self.agrupado), b(OCULTAR, '\u{ED1A}', self.ocultar)]
    }

    fn amostra(&mut self, _d: &Dados) {
        if let Some(l) = self.vigia.passo(Duration::from_secs(2), sis::coletor) {
            self.lista = l;
            self.carregado = true;
        }
    }

    fn dados_falsos(&mut self) {
        let ip = |s: &str| s.parse::<std::net::IpAddr>().unwrap_or(std::net::Ipv4Addr::UNSPECIFIED.into());
        let c = |udp: bool, local: &str, porta_local: u16, remoto: Option<(&str, u16)>, estado: u32, pid: u32| Conexao { udp, local: ip(local), porta_local, remoto: remoto.map(|(a, p)| (ip(a), p)), estado, pid };
        // os PIDs são os dos processos falsos da janela
        self.lista = vec![
            c(false, "0.0.0.0", 135, None, 2, 1044),
            c(false, "::", 135, None, 2, 1044),
            c(false, "0.0.0.0", 445, None, 2, 4),
            c(false, "127.0.0.1", 5173, None, 2, 7204),
            c(true, "0.0.0.0", 5353, None, 0, 4120),
            c(true, "::", 5355, None, 0, 1860),
        ];
        let remotos = ["203.0.113.14", "198.51.100.92", "192.0.2.7", "203.0.113.42", "198.51.100.69"];
        for i in 0..18u16 {
            let pid = [7204, 4120, 9100][i as usize % 3];
            let porta = if i % 7 == 0 { 80 } else { 443 };
            self.lista.push(c(false, "192.168.1.23", 50000 + i * 37, Some((remotos[i as usize % 5], porta)), if i == 8 { 11 } else { 5 }, pid));
        }
        self.carregado = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn procs() -> Vec<Proc> {
        [(7204, "code.exe"), (4120, "firefox.exe"), (9100, "spotify.exe"), (1860, "msmpeng.exe")].into_iter().map(|(pid, exe)| Proc { pid, exe: exe.into(), titulo: exe.into(), ..Default::default() }).collect()
    }

    #[test]
    fn porta_filtros_e_grupos() {
        let mut p = Conexoes::default();
        p.dados_falsos();
        let procs = procs();
        p.busca = "135".into();
        assert_eq!(p.linhas(&procs).len(), 2);
        // porta exata: "13" não casa com 135
        p.busca = "13".into();
        assert!(p.linhas(&procs).is_empty());
        p.busca.clear();
        p.protocolo = 4;
        assert_eq!(p.linhas(&procs).len(), 1);
        p.protocolo = 0;
        p.estado = 1;
        assert_eq!(p.linhas(&procs).len(), 4);
        p.estado = 0;
        p.agrupado = true;
        let l = p.linhas(&procs);
        assert!(l.iter().any(|l| matches!(l, Linha::Grupo { n: 7, aberto: false, .. })), "{l:?}");
        // uma conexão só aparece direto
        assert!(l.iter().any(|l| matches!(l, Linha::Conexao { c, .. } if c.pid == 1860)));
        p.busca = "spotify".into();
        assert!(p.linhas(&procs).len() > 1, "a busca abre o grupo");
    }

    #[cfg(windows)]
    #[test]
    fn so_encerra_tcp_v4_depois_de_perguntar() {
        let mut p = Conexoes::default();
        p.dados_falsos();
        let d = Dados { procs: procs(), ..Default::default() };
        p.pintadas = p.linhas(&d.procs);
        for l in p.pintadas.clone() {
            let Linha::Conexao { c, .. } = &l else { continue };
            p.sel = Some(sel_de(&l));
            let perguntou = matches!(p.escolher(ENCERRAR, &d), Efeito::Confirmar { .. });
            assert_eq!(perguntou, !c.udp && !c.v6() && c.remoto.is_some() && c.estado != 11, "{c:?}");
        }
    }
}
