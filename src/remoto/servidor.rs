//! A rede do anfitrião: escuta, pareia, conecta e avisa. Quem captura a tela chama `quadro` e `som`.

use super::cifra::{cabeca, Aperto, Chaves, Tipo};
use super::enlace::{Enlace, Msg};
use super::mensagens::*;
use super::video::Partidor;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Validade do código mostrado na tela.
pub const CODIGO_VALE: Duration = Duration::from_secs(120);
/// Apertos respondidos que ainda não provaram nada.
const PENDENTES: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub struct Pareado {
    pub nome: String,
    pub chave: Vec<u8>,
}

#[derive(Debug, PartialEq)]
pub enum Evento {
    /// Guarde em disco; a lista em memória já tem.
    Pareou(Pareado),
    /// Alguém pareado começou a ver: ligue a captura. Responda com `Controle::Video`.
    Comecou { nome: String, largura: u32, altura: u32, hz: u32, kbps: u32, hevc: bool },
    /// Entrada, taxa, quadro-chave, texto copiado.
    Item(Item),
    /// Solte as teclas e desligue a captura.
    Acabou,
}

struct Dentro {
    enlace: Arc<Enlace>,
    nome: String,
    chave: Vec<u8>,
    comecou: bool,
    /// Mandada embora por este lado: não vale mais nada, e `rodar` avisa que acabou.
    cair: bool,
}

pub struct Servidor {
    sock: Arc<UdpSocket>,
    chaves: Chaves,
    /// Nome deste PC, que o visitante vê ao parear.
    nome: String,
    pareados: Mutex<Vec<Pareado>>,
    codigo: Mutex<Option<(String, Instant)>>,
    dentro: Mutex<Option<Dentro>>,
    partidor: Mutex<Partidor>,
    som: Mutex<u32>,
    parar: AtomicBool,
}

impl Servidor {
    pub fn novo(sock: UdpSocket, chaves: Chaves, nome: String, pareados: Vec<Pareado>) -> std::io::Result<Arc<Servidor>> {
        sock.set_read_timeout(Some(Duration::from_millis(5)))?;
        Ok(Arc::new(Servidor {
            sock: Arc::new(sock),
            chaves,
            nome,
            pareados: Mutex::new(pareados),
            codigo: Mutex::new(None),
            dentro: Mutex::new(None),
            partidor: Mutex::new(Partidor::default()),
            som: Mutex::new(0),
            parar: AtomicBool::new(false),
        }))
    }

    /// Começa a aceitar pareamento e devolve o código para mostrar.
    pub fn abrir_pareamento(&self) -> Result<String, String> {
        let c = super::cifra::codigo_novo()?;
        *self.codigo.lock().unwrap() = Some((c.clone(), Instant::now()));
        Ok(c)
    }

    /// Tira um PC da lista; se for ele que está vendo, a sessão cai.
    pub fn esquecer(&self, chave: &[u8]) {
        self.pareados.lock().unwrap().retain(|p| p.chave != chave);
        self.derrubar(|d| d.chave == chave);
    }

    /// Encerra a sessão de quem está vendo; ele continua pareado.
    pub fn desconectar(&self) {
        self.derrubar(|_| true);
    }

    fn derrubar(&self, quem: impl Fn(&Dentro) -> bool) {
        if let Some(d) = self.dentro.lock().unwrap().as_mut().filter(|d| quem(d)) {
            d.enlace.item(&Item::Controle(Controle::Adeus));
            d.cair = true;
        }
    }

    pub fn parar(&self) {
        self.parar.store(true, Ordering::Relaxed);
    }

    fn enlace(&self) -> Option<Arc<Enlace>> {
        self.dentro.lock().unwrap().as_ref().filter(|d| d.comecou && !d.cair).map(|d| d.enlace.clone())
    }

    /// Manda um quadro comprimido (Annex B; VPS, SPS e PPS junto dos quadros-chave).
    pub fn quadro(&self, dados: &[u8], chave: bool) {
        let Some(e) = self.enlace() else { return };
        for p in self.partidor.lock().unwrap().quadro(dados, chave, e.agora() as u32) {
            e.enviar(p);
        }
    }

    /// 5 ms de som: 240 amostras estéreo, s16le (960 bytes).
    pub fn som(&self, pcm: &[u8]) {
        let Some(e) = self.enlace() else { return };
        let mut n = self.som.lock().unwrap();
        let mut p = vec![SOM];
        p.extend(n.to_le_bytes());
        p.extend(pcm);
        *n = n.wrapping_add(1);
        e.enviar(&p);
    }

    pub fn controle(&self, c: Controle) {
        if let Some(e) = self.enlace() {
            e.item(&Item::Controle(c));
        }
    }

    /// Laço da rede: ocupa a thread até `parar`.
    pub fn rodar(&self, mut ev: impl FnMut(Evento)) {
        let mut b = [0; 2048];
        let mut pareando: Option<Aperto> = None;
        let mut pendentes: Vec<Dentro> = Vec::new();
        let mut tique = Instant::now();
        while !self.parar.load(Ordering::Relaxed) {
            // tempo esgotado, ou o Windows contando que um pacote anterior não achou ninguém
            if let Ok((n, de)) = self.sock.recv_from(&mut b) {
                self.pacote(&b[..n], de, &mut pareando, &mut pendentes, &mut ev);
            }
            if tique.elapsed() >= Duration::from_millis(5) {
                tique = Instant::now();
                pendentes.retain(|p| p.enlace.vivo());
                let e = self.dentro.lock().unwrap().as_ref().map(|d| (d.enlace.clone(), d.cair));
                if let Some((e, cair)) = e {
                    e.tique();
                    if cair || !e.vivo() {
                        self.sair(&mut ev);
                    }
                }
            }
        }
        self.controle(Controle::Adeus);
        self.sair(&mut ev);
    }

    fn sair(&self, ev: &mut impl FnMut(Evento)) {
        if self.dentro.lock().unwrap().take().is_some_and(|d| d.comecou) {
            ev(Evento::Acabou);
        }
    }

    /// Tudo que não confere é ignorado em silêncio.
    fn pacote(&self, p: &[u8], de: SocketAddr, pareando: &mut Option<Aperto>, pendentes: &mut Vec<Dentro>, ev: &mut impl FnMut(Evento)) -> Option<()> {
        let (tipo, id) = cabeca(p)?;
        match tipo {
            Tipo::Dados => {
                let atual = self.dentro.lock().unwrap().as_ref().filter(|d| d.enlace.id() == id).map(|d| (d.enlace.clone(), d.cair));
                let m = match atual {
                    Some((_, true)) => return None,
                    Some((e, _)) => e.receber(p, de)?,
                    None => {
                        // primeiro pacote de uma sessão nova: agora sim ela vale
                        let i = pendentes.iter().position(|d| d.enlace.id() == id)?;
                        let m = pendentes[i].enlace.receber(p, de)?;
                        let d = pendentes.swap_remove(i);
                        // removido entre o aperto e este pacote
                        if !self.pareados.lock().unwrap().iter().any(|x| x.chave == d.chave) {
                            return None;
                        }
                        self.sair(ev);
                        *self.dentro.lock().unwrap() = Some(d);
                        m
                    }
                };
                self.mensagem(m, ev);
            }
            Tipo::Conectar1 => {
                let mut a = Aperto::atender(&self.chaves, id).ok()?;
                a.ler(p).ok()?;
                let chave = a.outro()?;
                let nome = self.pareados.lock().unwrap().iter().find(|x| x.chave == chave)?.nome.clone();
                let r = a.escrever(Tipo::Conectar2, b"").ok()?;
                if pendentes.len() == PENDENTES {
                    pendentes.remove(0);
                }
                pendentes.push(Dentro { enlace: Arc::new(Enlace::novo(self.sock.clone(), de, a.sessao().ok()?)), nome, chave, comecou: false, cair: false });
                let _ = self.sock.send_to(&r, de);
            }
            Tipo::Parear1 => {
                let c = self.codigo.lock().unwrap().as_ref().filter(|c| c.1.elapsed() < CODIGO_VALE)?.0.clone();
                let mut a = Aperto::parear(&self.chaves, &c, false, id).ok()?;
                a.ler(p).ok()?;
                let r = a.escrever(Tipo::Parear2, self.nome.as_bytes()).ok()?;
                *pareando = Some(a);
                let _ = self.sock.send_to(&r, de);
            }
            Tipo::Parear3 => {
                let mut a = pareando.take_if(|a| a.sessao == id)?;
                let nome = a.ler(p).ok()?;
                *self.codigo.lock().unwrap() = None;
                let x = Pareado { nome: nome_limpo(&nome), chave: a.outro()? };
                let mut l = self.pareados.lock().unwrap();
                l.retain(|y| y.chave != x.chave);
                l.push(x.clone());
                drop(l);
                ev(Evento::Pareou(x));
            }
            Tipo::Conectar2 | Tipo::Parear2 => {}
        }
        Some(())
    }

    fn mensagem(&self, m: Msg, ev: &mut impl FnMut(Evento)) {
        match m {
            Msg::Faltou(p) => {
                if let Some(e) = self.enlace() {
                    self.partidor.lock().unwrap().reenviar(&p).into_iter().for_each(|x| e.enviar(x));
                }
            }
            Msg::Itens(v) => {
                for i in v {
                    let mut g = self.dentro.lock().unwrap();
                    let Some(d) = g.as_mut() else { return };
                    match i {
                        Item::Controle(Controle::Comecar { versao, largura, altura, hz, kbps, hevc }) => {
                            if versao != VERSAO {
                                d.enlace.item(&Item::Controle(Controle::Erro { texto: "As duas Ilhotas estão em versões diferentes. Atualize as duas.".into() }));
                                continue;
                            }
                            d.comecou = true;
                            let nome = d.nome.clone();
                            drop(g);
                            ev(Evento::Comecou { nome, largura, altura, hz, kbps, hevc });
                        }
                        Item::Controle(Controle::Adeus) => {
                            drop(g);
                            self.sair(ev);
                        }
                        // nada antes do começo combinado
                        i if d.comecou => {
                            drop(g);
                            ev(Evento::Item(i));
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

/// Nome vindo da rede, para mostrar na tela.
pub fn nome_limpo(b: &[u8]) -> String {
    let n: String = String::from_utf8_lossy(b).chars().filter(|c| !c.is_control()).take(40).collect();
    if n.trim().is_empty() { "PC sem nome".into() } else { n }
}
