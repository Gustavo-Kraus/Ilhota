//! Andaime: janelas que ainda estão sendo portadas.
#![allow(unused_variables)]
pub mod explorer {
    use crate::render::Color;
    use std::path::Path;
    pub fn toggle(_: Color) {}
    pub fn set_defaults(_: bool, _: Color) {}
    pub fn set_phone(_: Option<crate::phone::Handle>) {}
    pub fn open_folder(p: &Path, _: Option<&Path>) { crate::platform::open(&p.to_string_lossy()); }
    pub mod shell { pub fn open(p: &std::path::Path) { crate::platform::open(&p.to_string_lossy()); } }
    pub mod fs { pub fn size_text(n: u64) -> String { format!("{:.1} MB", n as f64 / 1048576.0) } }
}
pub mod tarefas {
    pub mod janela { pub fn abrir(_: crate::render::Color) {} pub fn snapshot(_: &str) -> Result<(), String> { Ok(()) } }
    pub mod monitor { pub fn restaurar() {} }
}
