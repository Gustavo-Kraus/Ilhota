//! Vigia da pasta aberta (inotify) e das unidades (mountinfo e /dev/disk): parada, a
//! thread dorme no `poll` e não gasta nada.

use super::*;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;

/// Rajadas (uma cópia, um download) viram um aviso a cada tanto.
const PAUSA_MS: i32 = 400;

impl Explorer {
    pub(super) fn watch(&mut self) {
        if self.watch_stop != 0 {
            solta_vigia(self.watch_stop);
        }
        self.watch_gen += 1;
        self.watch_stop = 0;
        let (dir, gen, avisa) = (self.path.clone(), self.watch_gen as usize, self.avisador());
        // um eventfd; quem fecha é a thread, e ela só acaba depois do sinal: o número nunca
        // é reaproveitado enquanto a janela ainda o tem
        let fim = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC) };
        if fim < 0 {
            return;
        }
        match std::thread::Builder::new().name("explorer-vigia".into()).stack_size(128 * 1024).spawn(move || vigiar(dir, fim, |m| avisa(m, gen))) {
            Ok(_) => self.watch_stop = fim as isize,
            Err(_) => drop(unsafe { libc::close(fim) }),
        }
    }
}

pub(super) fn solta_vigia(stop: isize) {
    let um = 1u64;
    unsafe {
        libc::write(stop as i32, (&raw const um).cast(), 8);
    }
}

fn vigiar(dir: Option<PathBuf>, fim: i32, avisa: impl Fn(u32)) {
    unsafe {
        let ino = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        let por = |p: &Path, m: u32| std::ffi::CString::new(p.as_os_str().as_bytes()).map_or(-1, |c| libc::inotify_add_watch(ino, c.as_ptr(), m));
        if let Some(d) = &dir {
            por(d, libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE | libc::IN_ATTRIB | libc::IN_DELETE_SELF | libc::IN_MOVE_SELF);
        }
        // disco ligado ou desligado (a pasta some quando não há nenhum)
        let discos = por(Path::new("/dev/disk/by-uuid"), libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_TO);
        let montados = std::fs::File::open("/proc/self/mountinfo").ok();
        let mut p = [
            libc::pollfd { fd: fim, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: ino, events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: montados.as_ref().map_or(-1, |f| f.as_raw_fd()), events: libc::POLLPRI, revents: 0 },
        ];
        loop {
            if libc::poll(p.as_mut_ptr(), 3, -1) < 0 {
                continue; // interrompido por um sinal
            }
            let (pasta, unidades) = (p[1].revents != 0, p[2].revents != 0);
            // junta a rajada antes de avisar
            if p[0].revents != 0 || libc::poll(p.as_mut_ptr(), 1, PAUSA_MS) > 0 {
                break;
            }
            let (mut da_pasta, mut do_disco) = (false, unidades);
            if pasta {
                let mut b = [0u64; 1024]; // alinhado para o cabeçalho do evento
                loop {
                    let n = libc::read(ino, b.as_mut_ptr().cast(), 8192);
                    if n <= 0 {
                        break;
                    }
                    let mut i = 0;
                    while i < n as usize {
                        let e = b.as_ptr().cast::<u8>().add(i).cast::<libc::inotify_event>().read_unaligned();
                        if e.wd == discos { do_disco = true } else { da_pasta = true }
                        i += size_of::<libc::inotify_event>() + e.len as usize;
                    }
                }
            }
            if da_pasta {
                avisa(WM_DIRCHANGED);
            }
            if do_disco {
                avisa(WM_UNIDADES);
            }
        }
        libc::close(ino);
        libc::close(fim);
    }
}

#[cfg(test)]
mod testes {
    use super::super::operacoes::testes::Temp;
    use super::*;

    #[test]
    fn avisa_quando_a_pasta_muda_e_para() {
        let t = Temp::nova("vigia", false);
        let fim = unsafe { libc::eventfd(0, 0) };
        let (tx, rx) = std::sync::mpsc::channel();
        let d = t.0.clone();
        let th = std::thread::spawn(move || vigiar(Some(d), fim, |m| tx.send(m).unwrap()));
        std::thread::sleep(std::time::Duration::from_millis(200));
        for i in 0..50 {
            t.com(&format!("f{i}"), "x");
        }
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(3)), Ok(WM_DIRCHANGED));
        solta_vigia(fim as isize);
        th.join().unwrap();
        assert!(rx.try_iter().count() <= 2, "a rajada devia virar poucos avisos");
    }
}
