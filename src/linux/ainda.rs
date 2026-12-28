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
pub mod dock_win {
    use crate::linux::w32::HWND;
    use std::sync::Mutex;
    pub const WM_DOCK: u32 = crate::platform::WM_APP + 80;
    pub const BROWSERS: &[&str] = &["firefox", "chrome"];
    pub static WHEEL_APP: Mutex<String> = Mutex::new(String::new());
    #[derive(Default)]
    pub struct Status { pub badges: Vec<(String, u32)>, pub progress: Vec<(Vec<String>, Option<f32>)>, pub cam: Vec<String>, pub mic: Vec<String> }
    pub struct Agenda { pub title: String, pub when: String, pub link: String }
    pub fn configure(_: HWND, _: &crate::config::Config) {}
    pub fn shutdown() {}
    pub fn set_status(_: Status) {}
    pub fn set_media(_: &str, _: &str, _: Option<std::sync::Arc<Vec<u8>>>, _: u64, _: bool) {}
    pub fn set_timer<T>(_: Option<T>) {}
    pub fn clock_text(_: u32, _: u32, _: u32, _: u32, _: u32, _: Option<u32>) -> String { "18:42".into() }
    pub fn set_agenda(_: Vec<Agenda>) {}
    pub fn nudge(_: &str) {}
    pub fn nudge_download(_: &str) {}
    pub fn bring(_: &str) -> bool { false }
    pub fn open_nth(_: usize) {}
    pub fn folder_key(p: &std::path::Path) -> String { p.display().to_string() }
}
pub mod tarefas {
    pub mod janela { pub fn abrir(_: crate::render::Color) {} pub fn snapshot(_: &str) -> Result<(), String> { Ok(()) } }
    pub mod monitor { pub fn restaurar() {} }
}
pub mod paginas {
    pub mod janela { pub fn abrir(_: crate::render::Color) {} pub fn salvar_tudo() {} }
    pub mod desenho { pub fn snapshot(_: &str) -> Result<(), String> { Ok(()) } }
    pub mod quadro_desenho { pub fn snapshot(_: &str) -> Result<(), String> { Ok(()) } }
}
