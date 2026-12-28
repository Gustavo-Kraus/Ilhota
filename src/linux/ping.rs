//! Ping do servidor do jogo com socket ICMP sem root. Filho de `ping.rs`.

use super::*;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// A medição vive enquanto este valor existir.
pub struct Ping {
    atual: Arc<Mutex<Option<Medida>>>,
    _parar: mpsc::Sender<()>,
}

impl Ping {
    pub fn start(pid: u32) -> Ping {
        let atual = Arc::new(Mutex::new(None));
        let (tx, rx) = mpsc::channel::<()>();
        let a = atual.clone();
        std::thread::spawn(move || laco(pid, a, rx));
        Ping { atual, _parar: tx }
    }
    pub fn medida(&self) -> Option<Medida> {
        self.atual.lock().ok().and_then(|g| *g)
    }
}

fn laco(pid: u32, saida: Arc<Mutex<Option<Medida>>>, rx: mpsc::Receiver<()>) {
    let (mut alvo, mut amostras, mut n) = (None, Vec::<Option<u32>>::new(), 0u32);
    // a cada 2 s; o servidor é reavaliado a cada 10 s
    while matches!(rx.recv_timeout(Duration::from_secs(if n == 0 { 0 } else { 2 })), Err(mpsc::RecvTimeoutError::Timeout)) {
        if n % 5 == 0 {
            let novo = escolher(&crate::launcher_sys::conectado_a(pid), alvo);
            if novo != alvo {
                alvo = novo;
                amostras.clear();
            }
        }
        n = n.wrapping_add(1);
        let m = alvo.and_then(|ip| {
            amostras.push(eco(ip));
            if amostras.len() > JANELA {
                amostras.remove(0);
            }
            estatistica(&amostras)
        });
        *saida.lock().unwrap() = m;
    }
}

fn eco(ip: Ipv4Addr) -> Option<u32> {
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, libc::IPPROTO_ICMP);
        if fd < 0 {
            return None; // o sistema não deixa (net.ipv4.ping_group_range)
        }
        let fd = OwnedFd::from_raw_fd(fd);
        let t = libc::timeval { tv_sec: 1, tv_usec: 0 };
        libc::setsockopt(fd.as_raw_fd(), libc::SOL_SOCKET, libc::SO_RCVTIMEO, (&raw const t).cast(), size_of::<libc::timeval>() as u32);
        let mut para: libc::sockaddr_in = std::mem::zeroed();
        para.sin_family = libc::AF_INET as u16;
        para.sin_addr.s_addr = u32::from_ne_bytes(ip.octets());
        let mut p = [0x61u8; 40];
        p[..8].fill(0);
        p[0] = 8; // eco; o kernel põe o identificador e a soma
        let t0 = Instant::now();
        if libc::sendto(fd.as_raw_fd(), p.as_ptr().cast(), p.len(), 0, (&raw const para).cast(), size_of::<libc::sockaddr_in>() as u32) < 0 {
            return None;
        }
        let mut r = [0u8; 128];
        let n = libc::recv(fd.as_raw_fd(), r.as_mut_ptr().cast(), r.len(), 0);
        (n >= 8 && r[0] == 0).then(|| t0.elapsed().as_millis() as u32)
    }
}

#[cfg(test)]
#[test]
#[ignore]
fn vivo() {
    println!("127.0.0.1: {:?} ms", eco(Ipv4Addr::LOCALHOST));
}
