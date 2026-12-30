//! Uma sessão aberta sobre UDP, igual nos dois lados: cifra, canal confiável, tempo de ida e volta.

use super::cifra::Sessao;
use super::confiavel::Canal;
use super::mensagens::*;
use std::net::{SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Sem notícia por este tempo, a sessão acabou.
const SUMIU: Duration = Duration::from_secs(5);
const PINGA: Duration = Duration::from_millis(250);

pub struct Enlace {
    pub sock: Arc<UdpSocket>,
    inicio: Instant,
    e: Mutex<Estado>,
}

struct Estado {
    destino: SocketAddr,
    sessao: Sessao,
    canal: Canal,
    /// Ida e volta suavizada, em µs.
    rtt: u64,
    visto: Instant,
    pingou: Instant,
    /// Último envio do canal.
    mandou: Instant,
    cifrado: Vec<u8>,
    claro: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum Msg {
    Video(Vec<u8>),
    Som(Vec<u8>),
    Itens(Vec<Item>),
    Faltou(Vec<u8>),
    /// Já tratada aqui (ping, pong).
    Nada,
}

impl Estado {
    fn mandar(&mut self, sock: &UdpSocket, conteudo: &[u8]) {
        // rede fora do ar por um instante é perda como outra qualquer
        if self.sessao.fechar(conteudo, &mut self.cifrado).is_ok() {
            let _ = sock.send_to(&self.cifrado, self.destino);
        }
    }

    fn canal(&mut self, sock: &UdpSocket) {
        let mut o = std::mem::take(&mut self.claro);
        self.canal.escrever(CONFIAVEL, &mut o);
        self.mandar(sock, &o);
        self.claro = o;
        self.mandou = Instant::now();
    }
}

impl Enlace {
    pub fn novo(sock: Arc<UdpSocket>, destino: SocketAddr, sessao: Sessao) -> Enlace {
        let a = Instant::now();
        Enlace { sock, inicio: a, e: Mutex::new(Estado { destino, sessao, canal: Canal::default(), rtt: 20_000, visto: a, pingou: a - PINGA, mandou: a, cifrado: Vec::new(), claro: Vec::new() }) }
    }

    /// µs desde o começo da sessão (relógio deste lado).
    pub fn agora(&self) -> u64 {
        self.inicio.elapsed().as_micros() as u64
    }

    pub fn id(&self) -> u32 {
        self.e.lock().unwrap().sessao.id
    }

    pub fn rtt(&self) -> u64 {
        self.e.lock().unwrap().rtt
    }

    pub fn vivo(&self) -> bool {
        self.e.lock().unwrap().visto.elapsed() < SUMIU
    }

    pub fn enviar(&self, conteudo: &[u8]) {
        self.e.lock().unwrap().mandar(&self.sock, conteudo);
    }

    /// Entrada ou controle: sai já, junto do que ainda não foi confirmado. Falso = o outro lado sumiu.
    pub fn item(&self, i: &Item) -> bool {
        let mut e = self.e.lock().unwrap();
        let ok = e.canal.por(i.bytes());
        e.canal(&self.sock);
        ok
    }

    /// `None` = pacote falso, repetido ou malformado.
    pub fn receber(&self, pacote: &[u8], de: SocketAddr) -> Option<Msg> {
        let mut e = self.e.lock().unwrap();
        let mut claro = std::mem::take(&mut e.claro);
        let r = e.sessao.abrir(pacote, &mut claro);
        if r.is_err() {
            e.claro = claro;
            return None;
        }
        // só depois da cifra: quem troca de rede (Wi-Fi, 4G) continua na mesma sessão
        e.destino = de;
        e.visto = Instant::now();
        let m = match *claro.first()? {
            VIDEO => Msg::Video(std::mem::take(&mut claro)),
            SOM => Msg::Som(std::mem::take(&mut claro)),
            FALTOU => Msg::Faltou(std::mem::take(&mut claro)),
            CONFIAVEL => Msg::Itens(e.canal.ler(&claro)?.iter().filter_map(|b| Item::ler(b)).collect()),
            PING => {
                claro[0] = PONG;
                e.mandar(&self.sock, &claro);
                Msg::Nada
            }
            PONG => {
                let t = u64::from_le_bytes(claro.get(1..9)?.try_into().ok()?);
                let r = self.agora().saturating_sub(t);
                e.rtt = (e.rtt * 7 + r) / 8;
                Msg::Nada
            }
            _ => return None,
        };
        e.claro = claro;
        Some(m)
    }

    /// Confirmações, reenvios e ping. Chamar a cada ~5 ms.
    pub fn tique(&self) {
        let mut e = self.e.lock().unwrap();
        let espera = Duration::from_micros(e.rtt * 3 / 2 + 5_000);
        if e.canal.deve_confirmar() || (e.canal.tem_o_que_mandar() && e.mandou.elapsed() > espera) {
            e.canal(&self.sock);
        }
        if e.pingou.elapsed() >= PINGA {
            e.pingou = Instant::now();
            let mut p = vec![PING];
            p.extend(self.agora().to_le_bytes());
            e.mandar(&self.sock, &p);
        }
    }
}
