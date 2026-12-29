//! O que vai dentro dos pacotes cifrados. Tudo que chega é conferido: `None` = descarta.

use serde::{Deserialize, Serialize};

pub const VERSAO: u32 = 1;

pub const VIDEO: u8 = 1;
pub const SOM: u8 = 2;
pub const CONFIAVEL: u8 = 3;
pub const FALTOU: u8 = 4;
pub const PING: u8 = 5;
pub const PONG: u8 = 6;

/// Item do canal confiável.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Controle(Controle),
    /// Movimento relativo, em pixels do anfitrião.
    Mouse(i16, i16),
    /// Posição absoluta, de 0 a 65535 em cada eixo (modo de trabalho).
    Ponto(u16, u16),
    /// Botão do evdev (0x110 = esquerdo) e se apertou.
    Botao(u16, bool),
    /// Roda em 1/120 de dente: (horizontal, vertical).
    Roda(i16, i16),
    /// Tecla do evdev, pela posição física: o layout é o do anfitrião.
    Tecla(u16, bool),
    /// Estado inteiro do controle `n`, no formato do XInput.
    Jogo { n: u8, botoes: u16, gatilhos: [u8; 2], eixos: [i16; 4] },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Controle {
    /// Visitante → anfitrião, o primeiro item da sessão.
    Comecar { versao: u32, largura: u32, altura: u32, hz: u32, kbps: u32, hevc: bool },
    /// Anfitrião → visitante: o que ele vai mandar (repete se a tela mudar).
    Video { hevc: bool, largura: u32, altura: u32, hz: u32 },
    QuadroChave,
    Taxa { kbps: u32 },
    Copiou { texto: String },
    Erro { texto: String },
    Adeus,
}

impl Item {
    pub fn bytes(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(16);
        match self {
            Item::Controle(c) => {
                o.push(0);
                o.extend(serde_json::to_vec(c).unwrap_or_default());
            }
            Item::Mouse(x, y) => {
                o.push(1);
                o.extend(x.to_le_bytes());
                o.extend(y.to_le_bytes());
            }
            Item::Ponto(x, y) => {
                o.push(2);
                o.extend(x.to_le_bytes());
                o.extend(y.to_le_bytes());
            }
            Item::Botao(b, d) => {
                o.push(3);
                o.extend(b.to_le_bytes());
                o.push(*d as u8);
            }
            Item::Roda(x, y) => {
                o.push(4);
                o.extend(x.to_le_bytes());
                o.extend(y.to_le_bytes());
            }
            Item::Tecla(t, d) => {
                o.push(5);
                o.extend(t.to_le_bytes());
                o.push(*d as u8);
            }
            Item::Jogo { n, botoes, gatilhos, eixos } => {
                o.extend([6, *n]);
                o.extend(botoes.to_le_bytes());
                o.extend(gatilhos);
                eixos.iter().for_each(|e| o.extend(e.to_le_bytes()));
            }
        }
        o
    }

    pub fn ler(b: &[u8]) -> Option<Item> {
        let (t, r) = b.split_first()?;
        let u = |i: usize| Some(u16::from_le_bytes(r.get(i..i + 2)?.try_into().ok()?));
        let i = |k: usize| u(k).map(|v| v as i16);
        Some(match t {
            0 => Item::Controle(serde_json::from_slice(r).ok()?),
            1 => Item::Mouse(i(0)?, i(2)?),
            2 => Item::Ponto(u(0)?, u(2)?),
            3 => Item::Botao(u(0)?, *r.get(2)? != 0),
            4 => Item::Roda(i(0)?, i(2)?),
            5 => Item::Tecla(u(0)?, *r.get(2)? != 0),
            6 => Item::Jogo { n: *r.first()?, botoes: u(1)?, gatilhos: [*r.get(3)?, *r.get(4)?], eixos: [i(5)?, i(7)?, i(9)?, i(11)?] },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn ida_e_volta_e_cortados() {
        let itens = [
            Item::Controle(Controle::Comecar { versao: VERSAO, largura: 1920, altura: 1080, hz: 60, kbps: 50_000, hevc: true }),
            Item::Controle(Controle::Adeus),
            Item::Mouse(-3, 500),
            Item::Ponto(65535, 1),
            Item::Botao(0x110, true),
            Item::Roda(0, -120),
            Item::Tecla(30, false),
            Item::Jogo { n: 1, botoes: 0x1000, gatilhos: [0, 255], eixos: [-32768, 32767, 0, 5] },
        ];
        for i in itens {
            let b = i.bytes();
            assert_eq!(Item::ler(&b), Some(i));
            assert_eq!(Item::ler(&b[..b.len() - 1]), None);
        }
        assert_eq!(Item::ler(b"\x09"), None);
    }
}
