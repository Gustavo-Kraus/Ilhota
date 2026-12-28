//! O que a ilha (`win_app.rs`) importa do Windows, no Linux: os nomes de `w32.rs` no lugar
//! onde ela espera, e as funções que lá falam com o sistema.

pub use super::w32::*;
use super::{clip, ilha};

#[allow(non_snake_case)]
pub mod Win32 {
    pub mod Foundation {
        pub use crate::linux::w32::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    }
    pub mod UI {
        pub mod Input {
            pub mod KeyboardAndMouse {
                pub use crate::linux::w32::*;
            }
        }
    }
    pub mod System {
        pub mod Diagnostics {
            pub mod Debug {
                pub use crate::linux::w32::MessageBeep;
            }
        }
    }
}

pub fn show_windows(_: HWND, _: HWND) {
    ilha::pintar();
}

pub fn set_clipboard(t: &str) -> bool {
    clip::copiar(t)
}

pub fn clipboard_text() -> Option<String> {
    clip::texto()
}

pub fn clipboard_private() -> bool {
    clip::secreto()
}

/// Segundos sem mexer no mouse/teclado.
pub fn idle_secs() -> u32 {
    clip::parado_ha().as_secs() as u32
}

/// Nome do executável, sem caminho. Jogos do Proton: o `.exe` de verdade, e não o Wine.
pub fn foreground_exe(pid: u32) -> Option<String> {
    let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
    let n = exe.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().trim_end_matches(" (deleted)").to_lowercase());
    match n {
        Some(n) if !n.starts_with("wine") => Some(n),
        _ => Some(std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?.trim().to_lowercase().trim_end_matches(".exe").to_string()),
    }
}
