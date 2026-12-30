//! Conexões TCP/UDP de /proc/net, com o processo dono pelos descritores em /proc/[pid]/fd.

use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::unix::fs::MetadataExt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Conexao {
    pub udp: bool,
    pub local: IpAddr,
    pub porta_local: u16,
    /// Só TCP conectado.
    pub remoto: Option<(IpAddr, u16)>,
    /// Os números do Windows (2 escutando, 5 estabelecida); 0 no UDP.
    pub estado: u32,
    /// 0 = de outro usuário, do sistema ou já sem dono.
    pub pid: u32,
}

impl Conexao {
    pub fn v6(&self) -> bool {
        self.local.is_ipv6()
    }
}

/// Derrubar a conexão de outro programa exige administrador (CAP_NET_ADMIN).
pub fn encerravel(_c: &Conexao) -> bool {
    false
}

pub fn encerrar(_c: &Conexao) -> Option<String> {
    None
}

/// "0100007F:1F90": o endereço vem em palavras de 32 bits na ordem da máquina.
fn ponta(s: &str) -> Option<(IpAddr, u16)> {
    let (ip, porta) = s.split_once(':')?;
    let porta = u16::from_str_radix(porta, 16).ok()?;
    let palavra = |i: usize| Some(u32::from_str_radix(ip.get(i * 8..i * 8 + 8)?, 16).ok()?.to_ne_bytes());
    let ip = if ip.len() == 8 {
        IpAddr::V4(Ipv4Addr::from(palavra(0)?))
    } else {
        let mut b = [0u8; 16];
        for i in 0..4 {
            b[i * 4..i * 4 + 4].copy_from_slice(&palavra(i)?);
        }
        // IPv4 numa porta IPv6 aparece como IPv4
        Ipv6Addr::from(b).to_canonical()
    };
    Some((ip, porta))
}

/// Estado do kernel → o do Windows, que a página já conhece.
fn estado(s: &str) -> u32 {
    match s {
        "01" => 5,
        "02" => 3,
        "03" | "0C" => 4,
        "04" => 6,
        "05" => 7,
        "06" => 11,
        "07" => 1,
        "08" => 8,
        "09" => 10,
        "0A" => 2,
        "0B" => 9,
        _ => 0,
    }
}

/// Uma linha de /proc/net/tcp ou udp → (conexão sem dono, inode).
fn interpretar(l: &str, udp: bool) -> Option<(Conexao, u64)> {
    let c: Vec<&str> = l.split_ascii_whitespace().collect();
    let (local, porta_local) = ponta(c.get(1)?)?;
    let e = if udp { 0 } else { estado(c.get(3)?) };
    let remoto = ponta(c.get(2)?).filter(|_| !udp && e != 2);
    Some((Conexao { udp, local, porta_local, remoto, estado: e, pid: 0 }, c.get(9)?.parse().ok()?))
}

/// Procura os donos de `faltam` nos processos do usuário (os dos outros não deixam ler).
fn donos(faltam: &HashSet<u64>, achados: &mut HashMap<u64, u32>) {
    let eu = unsafe { libc::geteuid() };
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        if eu != 0 && e.metadata().map_or(true, |m| m.uid() != eu) {
            continue;
        }
        for fd in std::fs::read_dir(e.path().join("fd")).into_iter().flatten().flatten() {
            let Ok(l) = std::fs::read_link(fd.path()) else { continue };
            let inode = l.to_str().and_then(|l| l.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok());
            if let Some(i) = inode.filter(|i| faltam.contains(i)) {
                // herdado por filhos: fica com o primeiro (o pai, de PID menor)
                achados.entry(i).or_insert(pid);
            }
        }
    }
}

/// Guarda de quem é cada soquete: só procura de novo quando aparece um que não conhece.
pub fn coletor() -> impl FnMut(bool) -> Vec<Conexao> {
    let mut dono: HashMap<u64, u32> = HashMap::new();
    let mut voltas = 0u32;
    move |tudo| {
        voltas += 1;
        // um soquete pode mudar de mãos: refaz de tempos em tempos
        if tudo || voltas % 15 == 0 {
            dono.clear();
        }
        let mut lista = Vec::new();
        for (arq, udp) in [("tcp", false), ("tcp6", false), ("udp", true), ("udp6", true)] {
            let t = std::fs::read_to_string(format!("/proc/net/{arq}")).unwrap_or_default();
            lista.extend(t.lines().skip(1).filter_map(|l| interpretar(l, udp)));
        }
        let agora: HashSet<u64> = lista.iter().map(|c| c.1).filter(|i| *i != 0).collect();
        dono.retain(|i, _| agora.contains(i));
        let faltam: HashSet<u64> = agora.into_iter().filter(|i| !dono.contains_key(i)).collect();
        if !faltam.is_empty() {
            donos(&faltam, &mut dono);
            // 0 = procurado e não achado: não procura outra vez
            for i in faltam {
                dono.entry(i).or_insert(0);
            }
        }
        lista.into_iter().map(|(c, i)| Conexao { pid: dono.get(&i).copied().unwrap_or(0), ..c }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_endian = "little")]
    #[test]
    fn linhas_do_proc_net() {
        let l = "   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 65052 1 0000 100 0 0 10 0";
        let (c, i) = interpretar(l, false).unwrap();
        assert_eq!((c.local.to_string().as_str(), c.porta_local, c.remoto, c.estado, i), ("127.0.0.1", 8080, None, 2, 65052));
        let l = "   1: 0000000000000000FFFF00001701A8C0:C350 0000000000000000FFFF00000E7100CB:01BB 01 0:0 0:0 0 1000 0 77 1";
        let (c, _) = interpretar(l, false).unwrap();
        assert_eq!((c.local.to_string().as_str(), c.v6(), c.estado), ("192.168.1.23", false, 5));
        assert_eq!(c.remoto.map(|r| (r.0.to_string(), r.1)), Some(("203.0.113.14".into(), 443)));
    }

    #[test]
    fn acha_o_dono_de_uma_porta_do_teste() {
        let s = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let porta = s.local_addr().unwrap().port();
        let l = coletor()(false);
        let c = l.iter().find(|c| c.porta_local == porta && c.estado == 2).expect("a porta do teste está na lista");
        assert_eq!(c.pid, std::process::id());
    }
}
