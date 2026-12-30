//! Prateleira: arquivos soltos na ilha ficam guardados (só o caminho) até você
//! arrastá-los para outro lugar.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use crate::platform::WM_APP;

/// wp = 1 entrou arrastando por cima, 0 saiu, 2 soltou (pegue com `take_dropped`).
pub const WM_SHELF: u32 = WM_APP + 62;

/// Arrastando da própria prateleira: a ilha não aceita de volta.
pub static DRAGGING_OUT: AtomicBool = AtomicBool::new(false);
/// Prateleira ligada no config.
pub static ENABLED: AtomicBool = AtomicBool::new(true);
static DROPPED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

pub fn take_dropped() -> Vec<PathBuf> {
    std::mem::take(&mut *DROPPED.lock().unwrap())
}

fn file() -> PathBuf {
    crate::config::dir().join("prateleira.txt")
}

pub fn load() -> Vec<PathBuf> {
    std::fs::read_to_string(file())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.exists())
        .collect()
}

pub fn save(items: &[PathBuf]) {
    let text: String = items.iter().map(|p| format!("{}\n", p.display())).collect();
    // tmp + rename: um corte no meio não deixa a prateleira truncada
    let (tmp, p) = (file().with_extension("txt.tmp"), file());
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

/// Junta sem repetir, na ordem em que chegaram.
pub fn merge(items: &mut Vec<PathBuf>, new: Vec<PathBuf>) {
    for p in new {
        if !items.contains(&p) {
            items.push(p);
        }
    }
}

/// Arrastaram arquivos por cima da ilha: 1 entrou, 0 saiu; soltar entrega os caminhos.
#[cfg(target_os = "linux")]
pub fn soltos(files: Vec<PathBuf>) {
    let ok = !files.is_empty();
    DROPPED.lock().unwrap().extend(files);
    crate::platform::post(0, WM_SHELF, if ok { 2 } else { 0 }, 0);
}

#[cfg(windows)]
pub use ole::*;
#[cfg(windows)]
mod ole {
    use super::*;
    use windows::core::{implement, Result};
    use windows::Win32::Foundation::{HWND, LPARAM, POINTL, WPARAM};
    use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    use windows::Win32::System::Ole::*;
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

    fn hdrop_format() -> FORMATETC {
        FORMATETC { cfFormat: 15 /* CF_HDROP */, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 }
    }

    pub(crate) fn has_files(data: &IDataObject) -> bool {
        unsafe { data.QueryGetData(&hdrop_format()).is_ok() }
    }

    pub(crate) fn files_of(data: &IDataObject) -> Vec<PathBuf> {
        let mut out = Vec::new();
        unsafe {
            let Ok(mut med) = data.GetData(&hdrop_format()) else { return out };
            let drop = HDROP(med.u.hGlobal.0);
            let n = DragQueryFileW(drop, u32::MAX, None);
            for i in 0..n {
                let len = DragQueryFileW(drop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(drop, i, Some(&mut buf));
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
            }
            ReleaseStgMedium(&mut med);
        }
        out
    }

    #[implement(IDropTarget)]
    pub struct Target {
        hwnd: isize,
        /// O que está sobre a ilha tem arquivos (ajusta o cursor no DragOver).
        files: AtomicBool,
    }

    impl Target {
        pub fn new(hwnd: HWND) -> IDropTarget {
            Target { hwnd: hwnd.0 as isize, files: AtomicBool::new(false) }.into()
        }
    }

    impl Target_Impl {
        fn post(&self, wp: usize) {
            unsafe {
                let _ = PostMessageW(HWND(self.hwnd as _), WM_SHELF, WPARAM(wp), LPARAM(0));
            }
        }
    }

    impl IDropTarget_Impl for Target_Impl {
        fn DragEnter(&self, data: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
            let files = data.is_some_and(has_files);
            self.files.store(files, Ordering::Relaxed);
            let ok = ENABLED.load(Ordering::Relaxed) && !DRAGGING_OUT.load(Ordering::Relaxed) && files;
            unsafe { *effect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
            if ok {
                self.post(1);
            }
            Ok(())
        }

        fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
            // só guardamos o caminho: para quem arrasta, é uma cópia (nunca apaga o original)
            let ok = ENABLED.load(Ordering::Relaxed) && !DRAGGING_OUT.load(Ordering::Relaxed) && self.files.load(Ordering::Relaxed);
            unsafe { *effect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
            Ok(())
        }

        fn DragLeave(&self) -> Result<()> {
            self.post(0);
            Ok(())
        }

        fn Drop(&self, data: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
            let files = match data {
                Some(d) if ENABLED.load(Ordering::Relaxed) && !DRAGGING_OUT.load(Ordering::Relaxed) => files_of(d),
                _ => Vec::new(),
            };
            unsafe { *effect = if files.is_empty() { DROPEFFECT_NONE } else { DROPEFFECT_COPY } };
            if files.is_empty() {
                self.post(0);
            } else {
                DROPPED.lock().unwrap().extend(files);
                self.post(2);
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::merge;
    use std::path::PathBuf;

    #[test]
    fn no_repeats() {
        let mut v = vec![PathBuf::from("a")];
        merge(&mut v, vec![PathBuf::from("b"), PathBuf::from("a"), PathBuf::from("c")]);
        assert_eq!(v, vec![PathBuf::from("a"), PathBuf::from("b"), PathBuf::from("c")]);
    }
}
