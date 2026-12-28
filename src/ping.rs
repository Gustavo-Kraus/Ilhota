//! Ping do jogo na faixa: acha o servidor (conexão TCP pública do processo do jogo) e mede com ICMP.
//! Nada é injetado no jogo: só lê a tabela de conexões do sistema e manda eco ao IP do servidor.

use std::net::Ipv4Addr;

/// Quantas medidas entram na média/jitter/perda.
const JANELA: usize = 10;

/// Ping já resumido: média (ms), jitter (ms) e perda (%).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Medida {
    pub ms: u32,
    pub jitter: u32,
    pub perda: u32,
}

impl Medida {
    /// "38 ms", "38 ms ±4", "38 ms ±4 · 10% perda".
    pub fn texto(&self) -> String {
        let mut t = format!("{} ms", self.ms);
        if self.jitter > 0 {
            t.push_str(&format!(" ±{}", self.jitter));
        }
        if self.perda > 0 {
            t.push_str(&format!(" · {}% perda", self.perda));
        }
        t
    }
}

fn publico(ip: &Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified() || ip.is_broadcast() || ip.is_multicast() || (o[0] == 100 && (64..128).contains(&o[1])))
}

/// O servidor: o IP público de `atual` se ainda está conectado (estável); senão o que tem mais conexões.
/// shortcut: a heurística pega o IP com mais conexões, e CDN ou chat de voz podem enganar; a escolha
/// fica fixa enquanto a conexão existir. Upgrade: filtrar pela porta de jogo ou pelo tráfego.
pub fn escolher(ips: &[Ipv4Addr], atual: Option<Ipv4Addr>) -> Option<Ipv4Addr> {
    let pub_: Vec<Ipv4Addr> = ips.iter().copied().filter(publico).collect();
    if let Some(a) = atual.filter(|a| pub_.contains(a)) {
        return Some(a);
    }
    pub_.iter().copied().max_by_key(|ip| (pub_.iter().filter(|o| *o == ip).count(), std::cmp::Reverse(*ip)))
}

/// Média, jitter (média das diferenças entre respostas seguidas) e perda; `None` se ninguém respondeu.
pub fn estatistica(amostras: &[Option<u32>]) -> Option<Medida> {
    let ok: Vec<u32> = amostras.iter().flatten().copied().collect();
    if ok.is_empty() {
        return None;
    }
    let media = ok.iter().sum::<u32>() as f32 / ok.len() as f32;
    let jitter = if ok.len() > 1 { ok.windows(2).map(|w| w[0].abs_diff(w[1])).sum::<u32>() as f32 / (ok.len() - 1) as f32 } else { 0.0 };
    let perda = (amostras.len() - ok.len()) as f32 * 100.0 / amostras.len() as f32;
    Some(Medida { ms: media.round() as u32, jitter: jitter.round() as u32, perda: perda.round() as u32 })
}

#[cfg(windows)]
pub use win::Ping;
#[cfg(target_os = "linux")]
pub use linux::Ping;
#[cfg(target_os = "linux")]
#[path = "linux/ping.rs"]
mod linux;

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::Duration;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::NetworkManagement::IpHelper::{GetExtendedTcpTable, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY, TCP_TABLE_OWNER_PID_ALL};

    /// Thread de medição: vive enquanto este valor existir (some junto com o modo jogo).
    pub struct Ping {
        atual: Arc<Mutex<Option<Medida>>>,
        _parar: mpsc::Sender<()>, // ao cair, a thread acorda e sai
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
        let Ok(h) = (unsafe { IcmpCreateFile() }) else { return };
        let (mut alvo, mut amostras) = (None, Vec::<Option<u32>>::new());
        let mut n = 0u32;
        // a cada 2 s (acorda na hora se o modo jogo acabar); o servidor é reavaliado a cada 10 s
        while matches!(rx.recv_timeout(Duration::from_secs(if n == 0 { 0 } else { 2 })), Err(mpsc::RecvTimeoutError::Timeout)) {
            if n % 5 == 0 {
                let novo = escolher(&conexoes(pid), alvo);
                if novo != alvo {
                    alvo = novo;
                    amostras.clear();
                }
            }
            n = n.wrapping_add(1);
            let m = alvo.and_then(|ip| {
                amostras.push(eco(h, ip));
                if amostras.len() > JANELA {
                    amostras.remove(0);
                }
                estatistica(&amostras)
            });
            if let Ok(mut g) = saida.lock() {
                *g = m;
            }
        }
        unsafe {
            let _ = IcmpCloseHandle(h);
        }
    }

    fn eco(h: HANDLE, ip: Ipv4Addr) -> Option<u32> {
        let dados = [0x61u8; 32];
        let mut resp = [0u8; std::mem::size_of::<ICMP_ECHO_REPLY>() + 32 + 8 + 64];
        let n = unsafe { IcmpSendEcho(h, u32::from_ne_bytes(ip.octets()), dados.as_ptr() as _, dados.len() as u16, None, resp.as_mut_ptr() as _, resp.len() as u32, 1000) };
        if n == 0 {
            return None;
        }
        let r = unsafe { std::ptr::read_unaligned(resp.as_ptr() as *const ICMP_ECHO_REPLY) };
        (r.Status == 0).then_some(r.RoundTripTime)
    }

    /// IPs remotos das conexões TCP ESTABLISHED (IPv4) do processo.
    pub(super) fn conexoes(pid: u32) -> Vec<Ipv4Addr> {
        let mut buf: Vec<u32> = Vec::new();
        let mut size = 0u32;
        for _ in 0..4 {
            let p = if buf.is_empty() { None } else { Some(buf.as_mut_ptr() as _) };
            match unsafe { GetExtendedTcpTable(p, &mut size, false, 2, TCP_TABLE_OWNER_PID_ALL, 0) } {
                0 => {
                    // linha: estado, ip local, porta local, ip remoto, porta remota, pid
                    return buf[1..].chunks_exact(6).take(buf[0] as usize).filter(|r| r[0] == 5 && r[5] == pid).map(|r| Ipv4Addr::from(r[3].to_ne_bytes())).collect();
                }
                122 => buf = vec![0u32; (size as usize).div_ceil(4) + 16], // buffer pequeno (ou a tabela cresceu)
                _ => break,
            }
            size = (buf.len() * 4) as u32;
        }
        Vec::new()
    }

    #[cfg(test)]
    mod ao_vivo {
        use super::*;

        #[test]
        #[ignore]
        fn ping_localhost() {
            let h = unsafe { IcmpCreateFile() }.unwrap();
            let ms = eco(h, Ipv4Addr::LOCALHOST);
            unsafe {
                let _ = IcmpCloseHandle(h);
            }
            println!("127.0.0.1: {ms:?} ms");
            assert!(ms.is_some_and(|m| m < 50));
            // a thread inteira: o próprio processo não tem conexão pública -> sem campo
            let p = Ping::start(std::process::id());
            std::thread::sleep(Duration::from_millis(300));
            assert!(p.medida().is_none());
            println!("conexões deste processo: {:?}", conexoes(std::process::id()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> Ipv4Addr {
        s.parse().unwrap()
    }

    #[test]
    fn escolhe_so_publico() {
        let v = [ip("127.0.0.1"), ip("192.168.0.5"), ip("10.1.1.1"), ip("172.16.3.3"), ip("169.254.1.1")];
        assert_eq!(escolher(&v, None), None);
        let v = [ip("192.168.0.5"), ip("8.8.8.8"), ip("1.1.1.1"), ip("1.1.1.1")];
        assert_eq!(escolher(&v, None), Some(ip("1.1.1.1"))); // o mais frequente
    }

    #[test]
    fn mantem_o_servidor_atual() {
        let v = [ip("1.1.1.1"), ip("1.1.1.1"), ip("8.8.8.8")];
        assert_eq!(escolher(&v, Some(ip("8.8.8.8"))), Some(ip("8.8.8.8")));
        assert_eq!(escolher(&v, Some(ip("9.9.9.9"))), Some(ip("1.1.1.1"))); // caiu: escolhe de novo
    }

    #[test]
    fn media_jitter_perda() {
        assert_eq!(estatistica(&[]), None);
        assert_eq!(estatistica(&[None, None]), None);
        assert_eq!(estatistica(&[Some(40)]), Some(Medida { ms: 40, jitter: 0, perda: 0 }));
        // média 40; diferenças 10 e 10 -> jitter 10; 1 perda em 4 -> 25%
        assert_eq!(estatistica(&[Some(30), None, Some(40), Some(50)]), Some(Medida { ms: 40, jitter: 10, perda: 25 }));
    }

    #[test]
    fn texto_da_faixa() {
        assert_eq!(Medida { ms: 38, jitter: 0, perda: 0 }.texto(), "38 ms");
        assert_eq!(Medida { ms: 38, jitter: 4, perda: 0 }.texto(), "38 ms ±4");
        assert_eq!(Medida { ms: 38, jitter: 4, perda: 10 }.texto(), "38 ms ±4 · 10% perda");
    }
}
