//! Vídeo em partes. Quadros saem em ordem; parte perdida é pedida de novo e, se não chegar a
//! tempo, tudo até o próximo quadro-chave é jogado fora: atraso não se acumula.

use super::cifra::CONTEUDO;
use super::mensagens::{FALTOU, VIDEO};
use std::collections::{BTreeMap, VecDeque};

/// tipo + quadro + parte + partes + chave + captura.
const CABECA: usize = 14;
const PARTE: usize = CONTEUDO - CABECA;
/// Mais que isto (uns 4 MB) não é quadro nosso.
const PARTES_MAX: usize = 4096;
/// Quadros à frente do esperado que vale guardar.
const ADIANTE: u32 = 32;
/// Quadros que o anfitrião guarda para reenviar.
const GUARDADOS: usize = 32;

// ---------- anfitrião ----------

#[derive(Default)]
pub struct Partidor {
    proximo: u32,
    guardados: VecDeque<(u32, Vec<Vec<u8>>)>,
}

impl Partidor {
    /// Corta um quadro comprimido; cada item é o conteúdo de um pacote.
    pub fn quadro(&mut self, dados: &[u8], chave: bool, captura_us: u32) -> &[Vec<u8>] {
        let partes = dados.len().div_ceil(PARTE).clamp(1, PARTES_MAX);
        let v = (0..partes)
            .map(|i| {
                let mut o = Vec::with_capacity(CONTEUDO);
                o.push(VIDEO);
                o.extend(self.proximo.to_le_bytes());
                o.extend((i as u16).to_le_bytes());
                o.extend((partes as u16).to_le_bytes());
                o.push(chave as u8);
                o.extend(captura_us.to_le_bytes());
                o.extend(&dados[(i * PARTE).min(dados.len())..((i + 1) * PARTE).min(dados.len())]);
                o
            })
            .collect();
        if self.guardados.len() == GUARDADOS {
            self.guardados.pop_front();
        }
        self.guardados.push_back((self.proximo, v));
        self.proximo = self.proximo.wrapping_add(1);
        &self.guardados.back().unwrap().1
    }

    /// Partes pedidas numa mensagem `FALTOU` que ainda estão guardadas.
    pub fn reenviar(&self, pedido: &[u8]) -> Vec<&[u8]> {
        let Some(q) = pedido.get(1..5).map(|b| u32::from_le_bytes(b.try_into().unwrap())) else { return Vec::new() };
        let Some((_, partes)) = self.guardados.iter().find(|g| g.0 == q) else { return Vec::new() };
        pedido[5..].chunks_exact(2).filter_map(|b| partes.get(u16::from_le_bytes([b[0], b[1]]) as usize)).map(Vec::as_slice).collect()
    }
}

// ---------- visitante ----------

#[derive(Debug, PartialEq)]
pub struct Quadro {
    pub dados: Vec<u8>,
    pub chave: bool,
    pub captura_us: u32,
    /// Chegada da primeira parte (µs, relógio deste lado).
    pub desde: u64,
}

struct Montando {
    partes: Vec<Option<Vec<u8>>>,
    faltam: usize,
    chave: bool,
    captura_us: u32,
    /// Chegada da primeira parte e do último pedido.
    desde: u64,
    pedido: u64,
}

#[derive(Default)]
pub struct Montador {
    /// Próximo quadro a entregar; `None` = esperando um quadro-chave.
    esperado: Option<u32>,
    quadros: BTreeMap<u32, Montando>,
    /// Quadros abandonados, para medir a perda.
    pub perdidos: u32,
}

impl Montador {
    /// Uma parte chegou, no instante `agora` (µs).
    pub fn parte(&mut self, p: &[u8], agora: u64) -> Option<()> {
        let u16_ = |a: usize| Some(u16::from_le_bytes(p.get(a..a + 2)?.try_into().ok()?) as usize);
        let u32_ = |a: usize| Some(u32::from_le_bytes(p.get(a..a + 4)?.try_into().ok()?));
        let (q, i, n, chave, captura_us) = (u32_(1)?, u16_(5)?, u16_(7)?, *p.get(9)? != 0, u32_(10)?);
        if n == 0 || n > PARTES_MAX || i >= n {
            return None;
        }
        match self.esperado {
            // já entregue ou abandonado
            Some(e) if q < e => return None,
            // muito à frente: o que faltava não vem mais
            Some(e) if q - e > ADIANTE => self.desistir(),
            None if !chave => return None,
            _ => {}
        }
        if self.esperado.is_none() && !chave {
            return None;
        }
        let m = self.quadros.entry(q).or_insert_with(|| Montando { partes: vec![None; n], faltam: n, chave, captura_us, desde: agora, pedido: agora });
        if m.partes.len() != n || m.partes[i].is_some() {
            return None;
        }
        m.partes[i] = Some(p[CABECA..].to_vec());
        m.faltam -= 1;
        Some(())
    }

    /// Próximo quadro completo, em ordem. Um quadro-chave completo passa na frente dos presos.
    pub fn pronto(&mut self) -> Option<Quadro> {
        let q = match self.esperado {
            Some(e) if self.quadros.get(&e).is_some_and(|m| m.faltam == 0) => e,
            _ => *self.quadros.iter().find(|(_, m)| m.chave && m.faltam == 0)?.0,
        };
        let m = self.quadros.remove(&q)?;
        if let Some(e) = self.esperado {
            self.perdidos += q - e;
        }
        self.quadros = self.quadros.split_off(&q);
        self.esperado = Some(q.wrapping_add(1));
        Some(Quadro { dados: m.partes.into_iter().flatten().flatten().collect(), chave: m.chave, captura_us: m.captura_us, desde: m.desde })
    }

    fn desistir(&mut self) {
        self.perdidos += 1;
        self.esperado = None;
        self.quadros.retain(|_, m| m.chave);
    }

    /// Pedidos de reenvio (conteúdo de pacotes). `rtt` em µs. Chamar a cada poucos ms.
    pub fn faltas(&mut self, agora: u64, rtt: u64) -> Vec<Vec<u8>> {
        // dois pedidos sem resposta: não vem a tempo
        let limite = rtt * 2 + 15_000;
        let Some(ultimo) = self.quadros.keys().next_back().copied() else { return Vec::new() };
        let preso = self.quadros.iter().any(|(q, m)| m.faltam > 0 && !m.chave && *q <= ultimo && agora.saturating_sub(m.desde) > limite);
        // quadro que sumiu inteiro: só se percebe pelo seguinte
        let sumiu = self.esperado.is_some_and(|e| self.quadros.first_key_value().is_some_and(|(q, m)| *q > e && agora.saturating_sub(m.desde) > limite));
        if preso || sumiu {
            self.desistir();
        }
        let mut o = Vec::new();
        for (q, m) in &mut self.quadros {
            // o quadro mais novo ainda pode estar chegando
            let folga = if *q == ultimo { 3_000 } else { 0 };
            let espera = if m.pedido == m.desde { folga } else { rtt + 2_000 };
            if m.faltam == 0 || agora.saturating_sub(m.pedido) < espera {
                continue;
            }
            m.pedido = agora.max(m.desde + 1);
            let mut p = vec![FALTOU];
            p.extend(q.to_le_bytes());
            let nums = m.partes.iter().enumerate().filter(|(_, x)| x.is_none()).map(|(i, _)| i as u16);
            nums.take((CONTEUDO - 5) / 2).for_each(|i| p.extend(i.to_le_bytes()));
            o.push(p);
        }
        o
    }

    /// Está parado até vir um quadro-chave: peça um (`Controle::QuadroChave`).
    pub fn precisa_chave(&self) -> bool {
        self.esperado.is_none()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn dados(n: usize, s: u8) -> Vec<u8> {
        (0..n).map(|i| (i as u8).wrapping_mul(31) ^ s).collect()
    }

    #[test]
    fn parte_perdida_volta_pelo_reenvio() {
        let (mut a, mut v) = (Partidor::default(), Montador::default());
        assert!(v.precisa_chave());
        for p in a.quadro(&dados(5000, 1), true, 9) {
            assert!(p.len() <= CONTEUDO);
            v.parte(p, 0);
        }
        assert_eq!(v.pronto(), Some(Quadro { dados: dados(5000, 1), chave: true, captura_us: 9, desde: 0 }));
        for (i, p) in a.quadro(&dados(9000, 2), false, 10).iter().enumerate().rev() {
            if i != 1 && i != 4 {
                v.parte(p, 1000);
            }
        }
        assert!(v.pronto().is_none() && v.faltas(1000, 2000).is_empty(), "ainda pode estar chegando");
        let ped = v.faltas(5000, 2000);
        assert_eq!(ped.len(), 1);
        assert!(v.faltas(5100, 2000).is_empty(), "não repete antes da volta");
        let r = a.reenviar(&ped[0]);
        assert_eq!(r.len(), 2);
        r.iter().for_each(|p| { v.parte(p, 7000); });
        assert_eq!(v.pronto().unwrap().dados, dados(9000, 2));
        assert_eq!(v.perdidos, 0);
        assert!(a.reenviar(b"\x04").is_empty() && a.reenviar(b"\x04\xff\0\0\0\0\0").is_empty());
    }

    #[test]
    fn sem_reenvio_desiste_e_recomeca_no_quadro_chave() {
        let (mut a, mut v) = (Partidor::default(), Montador::default());
        a.quadro(b"k", true, 0).iter().for_each(|p| { v.parte(p, 0); });
        v.pronto().unwrap();
        a.quadro(b"sumiu inteiro", false, 0);
        a.quadro(b"depois", false, 0).iter().for_each(|p| { v.parte(p, 100); });
        assert!(v.pronto().is_none() && !v.precisa_chave());
        v.faltas(60_000, 2000);
        assert!(v.precisa_chave());
        a.quadro(b"sem chave", false, 0).iter().for_each(|p| { v.parte(p, 61_000); });
        assert!(v.pronto().is_none());
        a.quadro(b"nova", true, 0).iter().for_each(|p| { v.parte(p, 62_000); });
        assert_eq!(v.pronto().unwrap().dados, b"nova");
        a.quadro(b"segue", false, 0).iter().for_each(|p| { v.parte(p, 63_000); });
        assert_eq!(v.pronto().unwrap().dados, b"segue");
    }

    #[test]
    fn parte_estranha_nao_derruba() {
        let mut v = Montador::default();
        for p in [&b""[..], b"\x01\0\0\0\0\0\0\0\0\x01\0\0\0\0", b"\x01\0\0\0\0\x05\0\x02\0\x01\0\0\0\0", b"\x01\0\0\0\0\0\0\xff\xff\x01\0\0\0\0"] {
            assert!(v.parte(p, 0).is_none());
        }
    }

    /// Pela rede de verdade (UDP local), cifrado e com 5% de perda: chega tudo, ou recomeça limpo.
    #[test]
    fn cifrado_por_udp_com_perda() {
        use std::net::UdpSocket;
        let (mut sv, mut sa) = super::super::cifra::testes::par();
        let (uv, ua) = (UdpSocket::bind("127.0.0.1:0").unwrap(), UdpSocket::bind("127.0.0.1:0").unwrap());
        uv.connect(ua.local_addr().unwrap()).unwrap();
        ua.connect(uv.local_addr().unwrap()).unwrap();
        uv.set_nonblocking(true).unwrap();
        let (mut a, mut v) = (Partidor::default(), Montador::default());
        let (mut buf, mut claro, mut pac, mut x, mut certos) = ([0; 2048], vec![], vec![], 1u32, 0);
        let mut manda = |p: &[u8], ua: &UdpSocket| {
            sa.fechar(p, &mut pac).unwrap();
            x = x.wrapping_mul(1103515245).wrapping_add(12345);
            if (x >> 16) % 20 != 0 {
                ua.send(&pac).unwrap();
            }
        };
        for q in 0..300u64 {
            let agora = q * 16_667;
            let d = dados(30_000, q as u8);
            for p in a.quadro(&d, q == 0 || v.precisa_chave(), q as u32) {
                manda(p, &ua);
            }
            for volta in 0..4 {
                while let Ok(n) = uv.recv(&mut buf) {
                    sv.abrir(&buf[..n], &mut claro).unwrap();
                    v.parte(&claro, agora);
                }
                while let Some(f) = v.pronto() {
                    assert_eq!(f.dados, dados(30_000, f.captura_us as u8));
                    certos += 1;
                }
                for ped in v.faltas(agora + 4000 * (volta + 1), 1000) {
                    a.reenviar(&ped).into_iter().for_each(|p| manda(p, &ua));
                }
            }
        }
        assert!(certos >= 290, "{certos} de 300");
    }
}
