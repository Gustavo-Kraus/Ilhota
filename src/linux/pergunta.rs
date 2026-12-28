//! Janelinha que pergunta uma coisa e devolve a resposta (senha do SSH, chave do servidor).

use super::janelas::{self, vk, Botao, Cx, Evento, Janela, Opcoes, Tipo};
use crate::render::{Align, Color, Rect, Renderer};
use std::sync::mpsc::Sender;

const COR: Color = crate::ui::COR_DESTAQUE_PADRAO;

struct Pergunta {
    titulo: String,
    texto: String,
    /// `None` = só sim ou não; `Some(true)` = campo com bolinhas.
    campo: Option<bool>,
    valor: String,
    caret: usize,
    sim: &'static str,
    hits: [Rect; 2],
    hover: Option<usize>,
    volta: Sender<Option<String>>,
}

impl Pergunta {
    fn responder(&mut self, sim: bool, cx: &mut Cx) {
        let _ = self.volta.send(sim.then(|| std::mem::take(&mut self.valor)));
        cx.fechar();
    }
}

impl Janela for Pergunta {
    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx) {
        let (s, w, h) = (cx.s, cx.w, cx.h);
        r.fill([0.137, 0.141, 0.16, 1.0]);
        r.text(&self.titulo, Rect::new(24.0 * s, 18.0 * s, w - 48.0 * s, 24.0 * s), 15.0 * s, [0.94, 0.94, 0.96, 1.0], Align::Left, true);
        r.text_wrap_left(&self.texto, Rect::new(24.0 * s, 50.0 * s, w - 48.0 * s, 66.0 * s), 13.0 * s, [0.78, 0.79, 0.83, 1.0], false);
        if let Some(mascara) = self.campo {
            let c = Rect::new(24.0 * s, h - 104.0 * s, w - 48.0 * s, 36.0 * s);
            r.round_rect(c.inflate(1.5 * s), 9.5 * s, COR);
            r.round_rect(c, 8.0 * s, [0.1, 0.103, 0.118, 1.0]);
            let v: String = if mascara { "•".repeat(self.valor.chars().count()) } else { self.valor.clone() };
            let antes: String = v.chars().take(self.caret).collect();
            let x = r.text_width(&antes, 14.0 * s, false);
            let livre = c.w - 24.0 * s;
            let rola = (x - livre).max(0.0);
            r.push_clip(c);
            r.text_raw(&v, c.x + 12.0 * s - rola, c.y, c.h, 14.0 * s, [0.94, 0.94, 0.96, 1.0], false);
            r.round_rect(Rect::new((c.x + 12.0 * s - rola + x).round(), c.y + 9.0 * s, (1.5 * s).round(), c.h - 18.0 * s), 0.0, COR);
            r.pop_clip();
        }
        let sim = Rect::new(w - 24.0 * s - 120.0 * s, h - 50.0 * s, 120.0 * s, 32.0 * s);
        let nao = Rect::new(sim.x - 104.0 * s, sim.y, 96.0 * s, 32.0 * s);
        r.round_rect(nao, 8.0 * s, [1.0, 1.0, 1.0, if self.hover == Some(1) { 0.13 } else { 0.08 }]);
        r.text("Cancelar", nao, 13.0 * s, [0.94, 0.94, 0.96, 1.0], Align::Center, false);
        r.round_rect(sim, 8.0 * s, COR);
        if self.hover == Some(0) {
            r.round_rect(sim, 8.0 * s, [1.0, 1.0, 1.0, 0.1]);
        }
        r.text(self.sim, sim, 13.0 * s, [1.0; 4], Align::Center, true);
        self.hits = [sim, nao];
    }

    fn evento(&mut self, e: Evento, cx: &mut Cx) {
        match e {
            Evento::Mover { x, y } => {
                let h = self.hits.iter().position(|r| r.contains(x, y));
                if h != self.hover {
                    self.hover = h;
                    cx.redesenhar();
                }
            }
            Evento::Apertar { x, y, botao: Botao::Esq, .. } => match self.hits.iter().position(|r| r.contains(x, y)) {
                Some(i) => self.responder(i == 0, cx),
                None => cx.mover(),
            },
            Evento::Tecla { vk: v, repetida, .. } => {
                match v {
                    // sim/não exige o clique ou o Enter de propósito: repetição não vale
                    vk::RETURN if !repetida => self.responder(true, cx),
                    vk::ESCAPE => self.responder(false, cx),
                    vk::LEFT => self.caret = self.caret.saturating_sub(1),
                    vk::RIGHT => self.caret = (self.caret + 1).min(self.valor.chars().count()),
                    vk::HOME => self.caret = 0,
                    vk::END => self.caret = self.valor.chars().count(),
                    _ => return,
                }
                cx.redesenhar();
            }
            Evento::Letra(c) if self.campo.is_some() => {
                crate::edit_char(&mut self.valor, &mut self.caret, c as u32);
                cx.redesenhar();
            }
            _ => {}
        }
    }
}

/// Mostra a pergunta e espera. `campo`: `None` sim/não, `Some(mascarar)` pede um texto.
/// Cancelar ou fechar devolve `None`.
pub fn perguntar(titulo: &str, texto: &str, campo: Option<bool>, sim: &'static str) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let o = Opcoes { chave: "pergunta".into(), titulo: titulo.into(), largura: 460, altura: if campo.is_some() { 224 } else { 180 }, min: (460, 180), tipo: Tipo::SemBorda, fonte: String::new() };
    let (titulo, texto) = (titulo.to_string(), texto.trim().to_string());
    janelas::abrir(o, move |_| Box::new(Pergunta { titulo, texto, campo, valor: String::new(), caret: 0, sim, hits: Default::default(), hover: None, volta: tx }));
    // janela fechada pelo sistema solta o `tx` sem mandar nada: conta como cancelar
    rx.recv().ok().flatten()
}
