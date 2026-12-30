//! Monitor na área de trabalho: uma camada (layer-shell) por cima das janelas, arrastável,
//! com CPU, memória, GPU e rede. Continua com o gerenciador fechado e tem a própria
//! thread de amostra, encerrada junto com ela.

use super::ajustes::{self, Ajustes};
use super::base::*;
use super::coleta::Leve;
pub use super::leitura::*;
use crate::linux::janelas::{self, Anchor, Botao, Cursor, Cx, Evento, Janela, KeyboardInteractivity, Layer, Opcoes, Tipo};
use crate::platform::WM_APP;
use crate::render::{Rect, Renderer};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CHAVE: &str = "tarefas-monitor";
const WM_LEITURA: u32 = WM_APP + 1;
/// As opções mudaram.
const WM_AJUSTES: u32 = WM_APP + 2;
/// Sem posição salva: distância da direita e do topo.
const PADRAO: (i32, i32) = (24, 24);

struct Monitor {
    ui: Ui,
    leitura: Leitura,
    saida: Arc<Mutex<Option<Amostra>>>,
    opacidade: u8,
    travado: bool,
    /// Distância da direita e do topo da tela, em pixels lógicos: o canto é a âncora.
    pos: (i32, i32),
    /// Onde o mouse segurou.
    preso: Option<(f32, f32)>,
    _parar: Sender<()>,
}

/// Ao abrir a Ilhota: liga o monitor se estava ligado.
pub fn restaurar() {
    aplicar(&ajustes::ler(&ajustes::pasta()));
}

pub fn fechar() {
    janelas::fechar(CHAVE);
}

/// Liga, desliga ou atualiza o monitor conforme as opções.
pub fn aplicar(a: &Ajustes) {
    if !a.monitor {
        return fechar();
    }
    if janelas::aberta(CHAVE) {
        return janelas::avisar(CHAVE, WM_AJUSTES, 0, 0);
    }
    let pos = a.monitor_pos.unwrap_or(PADRAO);
    let camada = Tipo::Camada { camada: Layer::Top, ancora: Anchor::TOP | Anchor::RIGHT, reserva: 0, margem: (pos.1, pos.0, 0, 0), teclado: KeyboardInteractivity::None };
    let (w, h) = (LARGURA as u32, ALTURA as u32);
    let o = Opcoes { chave: CHAVE.into(), titulo: "Monitor · Ilhota".into(), largura: w, altura: h, min: (w, h), tipo: camada, fonte: String::new() };
    let (opacidade, travado) = (a.monitor_opacidade, a.monitor_travado);
    janelas::abrir(o, move |_| {
        let (tx, rx) = channel();
        let saida = Arc::new(Mutex::new(None));
        amostrar(saida.clone(), rx);
        let r = Renderer::new(1, 1, 1.0, "").expect("um pixel sempre cabe");
        Box::new(Monitor { ui: Ui::new(r), leitura: Leitura::default(), saida, opacidade, travado, pos, preso: None, _parar: tx })
    });
}

/// Uma amostra por segundo até o `Sender` ser solto.
fn amostrar(saida: Arc<Mutex<Option<Amostra>>>, parar: Receiver<()>) {
    let _ = std::thread::Builder::new().name("tarefas-monitor".into()).spawn(move || {
        let mut l = Leve::novo();
        loop {
            let a = l.amostra();
            *saida.lock().unwrap() = Some(a);
            janelas::avisar(CHAVE, WM_LEITURA, 0, 0);
            if parar.recv_timeout(Duration::from_secs(1)) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        }
    });
}

impl Janela for Monitor {
    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx) {
        std::mem::swap(&mut self.ui.r, r);
        desenhar(&mut self.ui, Rect::new(0.0, 0.0, cx.w, cx.h), &self.leitura);
        self.ui.hits.clear();
        std::mem::swap(&mut self.ui.r, r);
        r.opacidade(self.opacidade as f32 / 100.0);
    }

    fn evento(&mut self, e: Evento, cx: &mut Cx) {
        match e {
            Evento::Aviso(WM_LEITURA, ..) => {
                let a = self.saida.lock().unwrap().take();
                if let Some(a) = a {
                    self.leitura.guardar(a);
                    cx.redesenhar();
                }
            }
            Evento::Aviso(WM_AJUSTES, ..) => {
                let a = ajustes::ler(&ajustes::pasta());
                (self.opacidade, self.travado) = (a.monitor_opacidade, a.monitor_travado);
                let pos = a.monitor_pos.unwrap_or(PADRAO);
                if pos != self.pos {
                    self.pos = pos;
                    cx.margem(pos.1, pos.0, 0, 0);
                }
                cx.redesenhar();
            }
            Evento::Apertar { x, y, botao: Botao::Esq, .. } if !self.travado => {
                self.preso = Some((x, y));
                cx.cursor(Cursor::Grabbing);
            }
            // a camada anda junto: o mouse volta para onde segurou
            Evento::Mover { x, y } => {
                let Some((px, py)) = self.preso else { return };
                let (dx, dy) = (((x - px) / cx.s).round() as i32, ((y - py) / cx.s).round() as i32);
                if (dx, dy) != (0, 0) {
                    self.pos = ((self.pos.0 - dx).max(0), (self.pos.1 + dy).max(0));
                    cx.margem(self.pos.1, self.pos.0, 0, 0);
                    cx.redesenhar();
                }
            }
            Evento::Soltar { botao: Botao::Esq, .. } => {
                if self.preso.take().is_some() {
                    let pos = self.pos;
                    ajustes::mudar(&ajustes::pasta(), |a| a.monitor_pos = Some(pos));
                    cx.cursor(Cursor::Default);
                }
            }
            _ => {}
        }
    }
}
