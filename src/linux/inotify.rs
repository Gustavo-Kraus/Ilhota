//! Vigia de arquivos (inotify) sem dependência: bloqueia até algo mudar.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Chama `f` a cada mudança em `caminhos` (as rajadas chegam juntas). `f` devolve falso para parar.
pub fn vigiar(nome: &str, caminhos: &[&Path], eventos: u32, mut f: impl FnMut() -> bool + Send + 'static) -> bool {
    unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC);
        if fd < 0 {
            return false;
        }
        let mut algum = false;
        for c in caminhos {
            let Ok(c) = std::ffi::CString::new(c.as_os_str().as_bytes()) else { continue };
            algum |= libc::inotify_add_watch(fd, c.as_ptr(), eventos) >= 0;
        }
        if !algum {
            libc::close(fd);
            return false;
        }
        std::thread::Builder::new()
            .name(nome.into())
            .spawn(move || {
                let mut b = [0u8; 4096];
                loop {
                    let n = libc::read(fd, b.as_mut_ptr().cast(), b.len());
                    if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    if n <= 0 || !f() {
                        break;
                    }
                }
                libc::close(fd);
            })
            .is_ok()
    }
}
