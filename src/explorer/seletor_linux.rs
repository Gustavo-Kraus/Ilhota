//! O modo de escolha (no lugar do Abrir/Salvar de outros programas) só existe no Windows (`seletor.rs`).
//! Aqui `pick` é sempre `None`; isto só deixa o desenho e o teclado comuns compilarem.

use super::Explorer;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tipo {
    Abrir,
    Salvar,
    Pasta,
}

#[derive(Clone, Copy)]
pub(super) struct Pick {
    pub tipo: Tipo,
}

impl Explorer {
    pub(super) fn pick_botao(_: Tipo) -> &'static str {
        ""
    }
    pub(super) fn pick_seguir(&mut self) {}
    pub(super) fn pick_confirmar(&mut self) {}
    pub(super) fn pick_cancelar(&mut self) {}
    pub(super) fn pick_enviar(&mut self, _: Pick, _: &str) {}
}
