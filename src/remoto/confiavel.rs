//! Canal confiável sobre UDP para entrada e controle, em ordem. O que ainda não foi confirmado
//! vai junto em cada pacote: uma tecla perdida chega no seguinte, sem esperar uma ida e volta.

use super::cifra::CONTEUDO;
use std::collections::VecDeque;

/// tipo + confirmado + primeiro.
const CABECA: usize = 9;
/// Maior item (controle em JSON).
pub const ITEM: usize = 1000;
/// Sem confirmação de tantos itens, o outro lado sumiu.
const FILA: usize = 4096;

#[derive(Default)]
pub struct Canal {
    /// Número do primeiro item da fila.
    base: u32,
    fila: VecDeque<Vec<u8>>,
    /// Próximo número que esperamos do outro lado.
    recebido: u32,
    /// Chegou algo e o outro ainda não sabe.
    confirmar: bool,
}

impl Canal {
    /// Falso: item grande demais, ou o outro lado parou de confirmar.
    pub fn por(&mut self, item: Vec<u8>) -> bool {
        let ok = item.len() <= ITEM && self.fila.len() < FILA;
        if ok {
            self.fila.push_back(item);
        }
        ok
    }

    pub fn tem_o_que_mandar(&self) -> bool {
        self.confirmar || !self.fila.is_empty()
    }

    pub fn deve_confirmar(&self) -> bool {
        self.confirmar
    }

    /// Conteúdo do próximo pacote (`tipo` = byte da mensagem).
    pub fn escrever(&mut self, tipo: u8, o: &mut Vec<u8>) {
        o.clear();
        o.push(tipo);
        o.extend(self.recebido.to_le_bytes());
        o.extend(self.base.to_le_bytes());
        for i in &self.fila {
            if o.len() + 2 + i.len() > CONTEUDO {
                break;
            }
            o.extend((i.len() as u16).to_le_bytes());
            o.extend(i);
        }
        self.confirmar = false;
    }

    /// Itens novos, em ordem. `None` = pacote malformado.
    pub fn ler(&mut self, p: &[u8]) -> Option<Vec<Vec<u8>>> {
        let n = |a: usize| Some(u32::from_le_bytes(p.get(a..a + 4)?.try_into().ok()?));
        let (confirmado, mut num) = (n(1)?, n(5)?);
        let feitos = confirmado.wrapping_sub(self.base) as usize;
        if feitos <= self.fila.len() {
            self.fila.drain(..feitos);
            self.base = confirmado;
        }
        let mut novos = Vec::new();
        let mut r = &p[CABECA..];
        while !r.is_empty() {
            let t = u16::from_le_bytes(r.get(..2)?.try_into().ok()?) as usize;
            let item = r.get(2..2 + t)?;
            if num == self.recebido {
                novos.push(item.to_vec());
                self.recebido = self.recebido.wrapping_add(1);
            }
            num = num.wrapping_add(1);
            self.confirmar = true;
            r = &r[2 + t..];
        }
        Some(novos)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn chega_tudo_em_ordem_mesmo_perdendo_metade() {
        let (mut a, mut b) = (Canal { base: u32::MAX - 20, ..Default::default() }, Canal { recebido: u32::MAX - 20, ..Default::default() });
        let (mut p, mut chegou, mut x) = (Vec::new(), Vec::new(), 7u32);
        let mut perde = || {
            x = x.wrapping_mul(1103515245).wrapping_add(12345);
            x >> 16 & 1 == 0
        };
        for i in 0..500u32 {
            assert!(a.por(i.to_le_bytes().to_vec()));
            a.escrever(3, &mut p);
            if !perde() {
                chegou.extend(b.ler(&p).unwrap());
            }
            b.escrever(3, &mut p);
            if !perde() {
                a.ler(&p).unwrap();
            }
        }
        while a.tem_o_que_mandar() {
            a.escrever(3, &mut p);
            chegou.extend(b.ler(&p).unwrap());
            b.escrever(3, &mut p);
            a.ler(&p).unwrap();
        }
        assert_eq!(chegou, (0..500u32).map(|i| i.to_le_bytes().to_vec()).collect::<Vec<_>>());
    }

    #[test]
    fn malformado_nao_derruba() {
        let mut c = Canal::default();
        for p in [&b""[..], b"\x03", b"\x03\0\0\0\0\0\0\0\0\x05\0a", b"\x03\xff\xff\xff\xff\0\0\0\0\x01"] {
            assert!(c.ler(p).is_none());
        }
        assert!(!c.por(vec![0; ITEM + 1]));
    }
}
