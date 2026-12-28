//! Tabelas TCP/UDP (IPv4 e IPv6) com o PID dono; encerrar uma conexão TCP IPv4.

use super::super::servicos::comum::mensagem;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use windows::Win32::NetworkManagement::IpHelper::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Conexao {
    pub udp: bool,
    pub local: IpAddr,
    pub porta_local: u16,
    /// Só TCP conectado.
    pub remoto: Option<(IpAddr, u16)>,
    /// `MIB_TCP_STATE` (2 escutando, 5 estabelecida); 0 no UDP.
    pub estado: u32,
    pub pid: u32,
}

impl Conexao {
    pub fn v6(&self) -> bool {
        self.local.is_ipv6()
    }
}

/// A porta vem em ordem de rede nos 16 bits de baixo.
fn porta(p: u32) -> u16 {
    u16::from_be(p as u16)
}

fn v4(a: u32) -> IpAddr {
    IpAddr::V4(Ipv4Addr::from(a.to_ne_bytes()))
}

fn v6(a: [u8; 16]) -> IpAddr {
    IpAddr::V6(Ipv6Addr::from(a))
}

/// Chama `ler` até o buffer caber e devolve as linhas da tabela (contagem u32 + linhas).
fn tabela<T: Copy>(ler: impl Fn(*mut core::ffi::c_void, &mut u32) -> u32) -> Vec<T> {
    let mut buf = vec![0u64; 4096];
    for _ in 0..6 {
        let mut tam = (buf.len() * 8) as u32;
        match ler(buf.as_mut_ptr().cast(), &mut tam) {
            0 => {
                let base = buf.as_ptr() as *const u8;
                // SAFETY: a API escreveu a contagem e `n` linhas; as linhas começam no alinhamento delas
                unsafe {
                    let n = *(base as *const u32) as usize;
                    let ini = std::mem::align_of::<T>().max(4);
                    let n = n.min((buf.len() * 8 - ini) / std::mem::size_of::<T>());
                    return std::slice::from_raw_parts(base.add(ini) as *const T, n).to_vec();
                }
            }
            // ERROR_INSUFFICIENT_BUFFER: a tabela cresce entre as chamadas
            122 => buf = vec![0u64; tam as usize / 8 + 1024],
            _ => break,
        }
    }
    Vec::new()
}

pub fn coletor() -> impl FnMut(bool) -> Vec<Conexao> {
    |_| listar()
}

pub fn listar() -> Vec<Conexao> {
    const AF4: u32 = 2;
    const AF6: u32 = 23;
    let tcp = |af: u32| move |p, t: &mut u32| unsafe { GetExtendedTcpTable(Some(p), t, false, af, TCP_TABLE_OWNER_PID_ALL, 0) };
    let udp = |af: u32| move |p, t: &mut u32| unsafe { GetExtendedUdpTable(Some(p), t, false, af, UDP_TABLE_OWNER_PID, 0) };
    // escutando não tem ponta remota
    let ponta = |estado: u32, ip: IpAddr, p: u32| (estado != 2).then(|| (ip, porta(p)));
    let mut out = Vec::new();
    for r in tabela::<MIB_TCPROW_OWNER_PID>(tcp(AF4)) {
        out.push(Conexao { udp: false, local: v4(r.dwLocalAddr), porta_local: porta(r.dwLocalPort), remoto: ponta(r.dwState, v4(r.dwRemoteAddr), r.dwRemotePort), estado: r.dwState, pid: r.dwOwningPid });
    }
    for r in tabela::<MIB_TCP6ROW_OWNER_PID>(tcp(AF6)) {
        out.push(Conexao { udp: false, local: v6(r.ucLocalAddr), porta_local: porta(r.dwLocalPort), remoto: ponta(r.dwState, v6(r.ucRemoteAddr), r.dwRemotePort), estado: r.dwState, pid: r.dwOwningPid });
    }
    for r in tabela::<MIB_UDPROW_OWNER_PID>(udp(AF4)) {
        out.push(Conexao { udp: true, local: v4(r.dwLocalAddr), porta_local: porta(r.dwLocalPort), remoto: None, estado: 0, pid: r.dwOwningPid });
    }
    for r in tabela::<MIB_UDP6ROW_OWNER_PID>(udp(AF6)) {
        out.push(Conexao { udp: true, local: v6(r.ucLocalAddr), porta_local: porta(r.dwLocalPort), remoto: None, estado: 0, pid: r.dwOwningPid });
    }
    out
}

/// Só TCP IPv4 com ponta remota dá para encerrar.
pub fn encerravel(c: &Conexao) -> bool {
    !c.udp && !c.v6() && c.remoto.is_some() && c.estado != 11
}

/// Fecha a conexão (só depois da confirmação); confere antes se ela ainda é a mesma.
pub fn encerrar(alvo: &Conexao) -> Option<String> {
    let (IpAddr::V4(l), Some((IpAddr::V4(r), pr))) = (alvo.local, alvo.remoto) else {
        return Some("só conexões TCP IPv4 podem ser encerradas".into());
    };
    let mesma = |c: &Conexao| (c.udp, c.local, c.porta_local, c.remoto, c.pid) == (false, alvo.local, alvo.porta_local, alvo.remoto, alvo.pid);
    if !listar().iter().any(mesma) {
        return Some("essa conexão já fechou".into());
    }
    let linha = MIB_TCPROW_LH {
        // 12 = MIB_TCP_STATE_DELETE_TCB
        Anonymous: MIB_TCPROW_LH_0 { dwState: 12 },
        dwLocalAddr: u32::from_ne_bytes(l.octets()),
        dwLocalPort: alvo.porta_local.to_be() as u32,
        dwRemoteAddr: u32::from_ne_bytes(r.octets()),
        dwRemotePort: pr.to_be() as u32,
    };
    match unsafe { SetTcpEntry(&linha) } {
        0 => None,
        e => Some(mensagem(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porta_e_endereco_em_ordem_de_rede() {
        assert_eq!(porta(u16::to_be(8080) as u32), 8080);
        assert_eq!(v4(u32::from_ne_bytes([192, 168, 1, 23])).to_string(), "192.168.1.23");
    }

    /// Só leitura, num soquete que o próprio teste abriu.
    #[test]
    fn acha_a_porta_que_o_teste_abriu() {
        let s = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let p = s.local_addr().unwrap().port();
        let c = listar().into_iter().find(|c| !c.udp && c.porta_local == p).expect("a porta está na tabela");
        assert_eq!((c.estado, c.pid, c.remoto), (2, std::process::id(), None));
    }
}
