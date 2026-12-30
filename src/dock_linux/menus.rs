//! O menu do botão direito. É uma camada por cima da tela toda (menos a faixa da dock),
//! para um clique fora fechar; perguntas perigosas aparecem nela mesma.

use super::{recado, Do, Recado};
use crate::linux::janelas::{self, Anchor, Cx, Evento, Janela, KeyboardInteractivity, Layer, Opcoes, Tipo};
use crate::linux::menu::{Confirma, Item, Menu, Resposta};
use crate::render::{Color, Renderer};

pub const CHAVE: &str = "dock-menu";

/// Linhas do menu com o que cada uma faz.
#[derive(Default)]
pub struct Linhas {
    itens: Vec<Item>,
    faz: Vec<Do>,
}

impl Linhas {
    pub fn por(&mut self, texto: &str, icone: Option<char>, d: Do) -> &mut Item {
        self.faz.push(d);
        let mut i = Item::novo(self.faz.len() as u32, texto);
        i.icone = icone;
        self.itens.push(i);
        self.itens.last_mut().unwrap()
    }
    /// Texto apagado (título, "Recentes").
    pub fn rotulo(&mut self, texto: &str) {
        self.itens.push(Item::novo(0, texto).desligado(true));
    }
    pub fn linha(&mut self) {
        if self.itens.last().is_some_and(|i| !i.separador) {
            self.itens.push(Item::separador());
        }
    }
}

struct JMenu {
    itens: Vec<Item>,
    centro: f32,
    menu: Option<Menu>,
    pergunta: Option<(Confirma, Do)>,
    faz: Vec<Do>,
    accent: Color,
}

/// `centro` e `base` em pixels lógicos: em cima de que ponto da dock, e a altura da faixa dela.
pub fn abrir(l: Linhas, centro: f32, base: f32, accent: Color, fonte: &str) {
    let tipo = Tipo::Camada { camada: Layer::Overlay, ancora: Anchor::all(), reserva: 0, margem: (0, 0, base.round() as i32, 0), teclado: KeyboardInteractivity::Exclusive };
    let o = Opcoes { chave: CHAVE.into(), titulo: "Menu da dock".into(), largura: 0, altura: 0, min: (1, 1), tipo, fonte: fonte.into() };
    janelas::abrir(o, move |_| Box::new(JMenu { itens: l.itens, centro, menu: None, pergunta: None, faz: l.faz, accent }));
}

impl Janela for JMenu {
    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx) {
        if let Some((c, _)) = &mut self.pergunta {
            return c.desenhar(r, self.accent);
        }
        // só agora o tamanho da tela é conhecido; embaixo de tudo, o próprio menu sobe até caber
        let (x, y) = ((self.centro - 100.0).max(0.0) * cx.s, cx.h);
        self.menu.get_or_insert_with(|| Menu::abrir(x, y, self.itens.clone())).desenhar(r, self.accent);
    }

    fn evento(&mut self, e: Evento, cx: &mut Cx) {
        let m = self;
        if matches!(e, Evento::Tamanho) {
            m.menu = None;
            return cx.redesenhar();
        }
        if let Some((c, _)) = &mut m.pergunta {
            match c.evento(&e, cx) {
                Some(true) => {
                    if let Some((_, d)) = m.pergunta.take() {
                        recado(Recado::Faz(d));
                    }
                    cx.fechar();
                }
                Some(false) => cx.fechar(),
                None => {}
            }
            return;
        }
        let Some(x) = &mut m.menu else { return };
        match x.evento(&e, cx) {
            Resposta::Nada => {}
            Resposta::Fechou => cx.fechar(),
            Resposta::Escolheu(id) => match m.faz.get((id as usize).wrapping_sub(1)).cloned() {
                Some(d) => match d.pergunta() {
                    Some((titulo, texto, botao)) => {
                        m.pergunta = Some((Confirma::nova(0, &titulo, &texto, botao, true), d));
                        cx.redesenhar();
                    }
                    None => {
                        recado(Recado::Faz(d));
                        cx.fechar();
                    }
                },
                None => cx.fechar(),
            },
        }
    }

    fn fechando(&mut self, _: &mut Cx) -> bool {
        recado(Recado::MenuFechou);
        true
    }
}
