//! Mouse e teclado da página de desenho, sem Win32.

use super::quadro::{Ponto, Quadro};
use super::quadro_desenho::{AcaoQuadro, VistaQuadro};
use crate::render::Rect;

#[derive(Clone, Copy, Default)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Efeito {
    Nada,
    Redesenhar,
    Editou,
    EditarTexto(u64),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Cursor {
    Seta,
    Cruz,
    Mao,
    MaoFechada,
    Mover,
    Ns,
    Lo,
    NeSo,
    NoSe,
}

/// O gesto em andamento (arrasto, pan, laço).
#[derive(Default)]
pub struct Gesto {}

impl Gesto {
    #[allow(clippy::too_many_arguments)]
    pub fn apertar(&mut self, _q: &mut Quadro, _v: &mut VistaQuadro, _a: AcaoQuadro, _px: Ponto, _area: Rect, _s: f32, _m: Mods, _duplo: bool) -> Efeito {
        Efeito::Nada
    }

    pub fn mexer(&mut self, _q: &mut Quadro, _v: &mut VistaQuadro, _px: Ponto, _area: Rect, _s: f32, _m: Mods) -> Efeito {
        Efeito::Nada
    }

    pub fn soltar(&mut self, _q: &mut Quadro, _v: &mut VistaQuadro, _px: Ponto, _area: Rect, _s: f32, _m: Mods) -> Efeito {
        Efeito::Nada
    }

    /// `solta`: WM_KEYUP.
    pub fn tecla(&mut self, _q: &mut Quadro, _v: &mut VistaQuadro, _vk: u16, _m: Mods, _solta: bool) -> Efeito {
        Efeito::Nada
    }

    /// `passos` positivo = para cima.
    #[allow(clippy::too_many_arguments)]
    pub fn roda(&mut self, _q: &mut Quadro, _v: &mut VistaQuadro, _px: Ponto, _passos: f32, _area: Rect, _s: f32, _m: Mods) -> Efeito {
        Efeito::Nada
    }

    /// Perdeu o foco ou a captura: fecha o gesto.
    pub fn cancelar(&mut self, _q: &mut Quadro, _v: &mut VistaQuadro) {}

    pub fn cursor(&self, _v: &VistaQuadro, _sob: Option<AcaoQuadro>) -> Cursor {
        Cursor::Seta
    }
}
