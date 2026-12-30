//! Vigia da pasta aberta: relê a lista quando ela muda no disco.

use super::*;
use windows::Win32::Storage::FileSystem::{FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE};
use windows::Win32::Foundation::{DuplicateHandle, DUPLICATE_SAME_ACCESS};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcess, WaitForMultipleObjects, INFINITE};

impl Explorer {
    /// Observa a pasta atual: criar/apagar/renomear arquivos atualiza a lista sozinha.
    pub(super) fn watch(&mut self) {
        if self.watch_stop != 0 {
            solta_vigia(self.watch_stop);
            self.watch_stop = 0;
        }
        // celular: não há pasta no disco para vigiar (não atualiza sozinho; F5 relê)
        let Some(dir) = self.path.clone().filter(|p| !fs::is_shell(p)) else { return };
        let Ok(stop) = (unsafe { CreateEventW(None, true, false, None) }) else { return };
        // a thread usa a sua cópia do handle: fechar o da janela não tira o evento dela
        let mut copia = HANDLE::default();
        let copiou = unsafe { DuplicateHandle(GetCurrentProcess(), stop, GetCurrentProcess(), &mut copia, 0, false, DUPLICATE_SAME_ACCESS).is_ok() };
        if !copiou {
            unsafe {
                let _ = CloseHandle(stop);
            }
            return;
        }
        self.watch_gen += 1;
        let gen = self.watch_gen;
        self.watch_stop = stop.0 as isize;
        let (hwnd, copia_raw) = (self.hwnd.0 as isize, copia.0 as isize);
        let _ = std::thread::Builder::new().name("explorer-watch".into()).spawn(move || unsafe {
            let stop = HANDLE(copia_raw as _);
            let flags = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES;
            if let Ok(ch) = FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, flags) {
                loop {
                    let r = WaitForMultipleObjects(&[ch, stop], false, INFINITE);
                    if r.0 != 0 {
                        break; // parou (trocou de pasta / fechou)
                    }
                    let _ = PostMessageW(HWND(hwnd as _), WM_DIRCHANGED, WPARAM(gen as usize), LPARAM(0));
                    if FindNextChangeNotification(ch).is_err() {
                        break;
                    }
                }
                let _ = FindCloseChangeNotification(ch);
            }
            // fecha só a cópia desta thread; o evento some de vez quando a janela também fechar o seu
            let _ = CloseHandle(stop);
        });
    }
}

/// Para um vigia: sinaliza o evento e fecha o handle da janela (a thread tem a sua cópia).
pub(super) fn solta_vigia(stop: isize) {
    unsafe {
        let h = HANDLE(stop as _);
        let _ = SetEvent(h);
        let _ = CloseHandle(h);
    }
}
