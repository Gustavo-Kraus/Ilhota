//! Modo live seguro: fala com o OBS (obs-websocket v5, ws://127.0.0.1:4455) só para saber
//! se você está ao vivo ou gravando. Enquanto estiver, `seguro()` é verdadeiro e quem monta
//! conteúdo pessoal (notificações, histórico do copiar, respostas) mostra só o app.
//!
//! WebSocket mínimo sobre `TcpStream`: a thread fica bloqueada na leitura (0% de CPU parada)
//! e, sem OBS, tenta de novo a cada 15 s (conectar em 127.0.0.1 custa quase nada).

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::platform::WM_APP;

pub const WM_OBS: u32 = WM_APP + 78;

const PORTA: u16 = 4455;
/// Maior mensagem aceita (os eventos de saída são minúsculos).
const MAX_QUADRO: u64 = 1 << 20;
/// Só o grupo de eventos "Outputs" (StreamStateChanged, RecordStateChanged).
const ASSINATURA_SAIDAS: u32 = 1 << 6;

static AO_VIVO: AtomicBool = AtomicBool::new(false);
static GRAVANDO: AtomicBool = AtomicBool::new(false);
/// Comando `discreto` do lançador.
static MANUAL: AtomicBool = AtomicBool::new(false);
static VIVO_DESDE: Mutex<Option<Instant>> = Mutex::new(None);

/// Único lugar que decide: o conteúdo pessoal pode aparecer agora?
pub fn seguro() -> bool {
    MANUAL.load(Relaxed) || AO_VIVO.load(Relaxed) || GRAVANDO.load(Relaxed)
}

/// Liga/desliga o modo seguro à mão; devolve o novo estado do botão manual.
pub fn alternar_manual() -> bool {
    !MANUAL.fetch_xor(true, Relaxed)
}

/// Texto do selo da ilha fechada: "AO VIVO 01:23:45" ou "GRAVANDO".
pub fn faixa() -> Option<String> {
    if AO_VIVO.load(Relaxed) {
        let s = VIVO_DESDE.lock().ok().and_then(|d| *d).map_or(0, |t| t.elapsed().as_secs());
        Some(format!("AO VIVO {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60))
    } else if GRAVANDO.load(Relaxed) {
        Some("GRAVANDO".into())
    } else {
        None
    }
}

/// "Mensagem do WhatsApp": o que sobra de um aviso no modo seguro.
pub fn so_app(app: &str) -> String {
    if app.trim().is_empty() {
        "Mensagem".into()
    } else {
        format!("Mensagem do {app}")
    }
}

/// (título, texto) de um aviso: no modo seguro, só o app.
pub fn mascara(ligado: bool, app: &str, titulo: String, texto: String) -> (String, String) {
    if ligado {
        (so_app(app), String::new())
    } else {
        (titulo, texto)
    }
}

/// `mascara` com o estado de agora.
pub fn aviso(app: &str, titulo: String, texto: String) -> (String, String) {
    mascara(seguro(), app, titulo, texto)
}

// ---------- autenticação v5 ----------

/// Base64 padrão, com preenchimento.
fn base64(data: &[u8]) -> String {
    const B: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { B[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

/// base64(sha256(base64(sha256(senha + salt)) + desafio))
pub fn autenticacao(senha: &str, salt: &str, desafio: &str) -> String {
    let segredo = base64(&Sha256::digest(format!("{senha}{salt}")));
    base64(&Sha256::digest(format!("{segredo}{desafio}")))
}

// ---------- WebSocket mínimo ----------

/// Quadro de cliente: sempre mascarado (obrigatório no protocolo).
pub fn codifica(op: u8, dados: &[u8], mascara: [u8; 4]) -> Vec<u8> {
    let mut f = vec![0x80 | op];
    match dados.len() {
        n if n < 126 => f.push(0x80 | n as u8),
        n if n <= 0xFFFF => {
            f.push(0x80 | 126);
            f.extend((n as u16).to_be_bytes());
        }
        n => {
            f.push(0x80 | 127);
            f.extend((n as u64).to_be_bytes());
        }
    }
    f.extend(mascara);
    f.extend(dados.iter().enumerate().map(|(i, b)| b ^ mascara[i % 4]));
    f
}

/// Lê um quadro: (fim, opcode, dados já desmascarados).
pub fn le_quadro(r: &mut impl Read) -> io::Result<(bool, u8, Vec<u8>)> {
    let mut h = [0u8; 2];
    r.read_exact(&mut h)?;
    let mut n = (h[1] & 0x7F) as u64;
    if n == 126 {
        let mut b = [0u8; 2];
        r.read_exact(&mut b)?;
        n = u16::from_be_bytes(b) as u64;
    } else if n == 127 {
        let mut b = [0u8; 8];
        r.read_exact(&mut b)?;
        n = u64::from_be_bytes(b);
    }
    if n > MAX_QUADRO {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "quadro grande demais"));
    }
    let mut m = [0u8; 4];
    let mascarado = h[1] & 0x80 != 0;
    if mascarado {
        r.read_exact(&mut m)?;
    }
    let mut d = vec![0u8; n as usize];
    r.read_exact(&mut d)?;
    if mascarado {
        d.iter_mut().enumerate().for_each(|(i, b)| *b ^= m[i % 4]);
    }
    Ok((h[0] & 0x80 != 0, h[0] & 0x0F, d))
}

fn mascara_aleatoria() -> [u8; 4] {
    static SEMENTE: AtomicU64 = AtomicU64::new(0);
    let mut x = SEMENTE.load(Relaxed);
    if x == 0 {
        x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    SEMENTE.store(x, Relaxed);
    ((x >> 16) as u32).to_le_bytes()
}

/// Próxima mensagem de texto completa (junta fragmentos, responde ping, trata close).
/// `None` = o OBS fechou a conexão.
fn le_mensagem<S: Read + Write>(s: &mut S) -> io::Result<Option<String>> {
    let mut acc: Vec<u8> = Vec::new();
    loop {
        let (fim, op, d) = le_quadro(s)?;
        match op {
            8 => {
                let _ = s.write_all(&codifica(8, &d, mascara_aleatoria()));
                return Ok(None);
            }
            9 => s.write_all(&codifica(10, &d, mascara_aleatoria()))?,
            0 | 1 | 2 => {
                acc.extend(d);
                if acc.len() as u64 > MAX_QUADRO {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "mensagem grande demais"));
                }
                if fim {
                    return Ok(Some(String::from_utf8_lossy(&acc).into_owned()));
                }
            }
            _ => {} // pong
        }
    }
}

fn envia(s: &mut impl Write, v: Value) -> io::Result<()> {
    s.write_all(&codifica(1, v.to_string().as_bytes(), mascara_aleatoria()))
}

/// Upgrade HTTP. shortcut: não confere Sec-WebSocket-Accept (precisaria de SHA-1); é a própria máquina.
fn aperto(s: &mut (impl Read + Write)) -> io::Result<()> {
    let chave = base64(&[mascara_aleatoria(), mascara_aleatoria(), mascara_aleatoria(), mascara_aleatoria()].concat());
    write!(
        s,
        "GET / HTTP/1.1\r\nHost: 127.0.0.1:{PORTA}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {chave}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: obswebsocket.json\r\n\r\n"
    )?;
    // um byte por vez: não engole o começo dos quadros que vêm logo depois
    let mut resp = Vec::new();
    let mut b = [0u8; 1];
    while !resp.ends_with(b"\r\n\r\n") {
        s.read_exact(&mut b)?;
        resp.push(b[0]);
        if resp.len() > 8192 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "resposta HTTP grande demais"));
        }
    }
    if resp.starts_with(b"HTTP/1.1 101") {
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::InvalidData, "o OBS recusou o WebSocket"))
    }
}

// ---------- eventos ----------

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Saida {
    Vivo,
    Gravando,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mudanca {
    pub saida: Saida,
    pub ativo: bool,
    /// Há quanto tempo está ativo (só nas respostas do estado inicial).
    pub ms: Option<u64>,
}

/// Evento (op 5) ou resposta (op 7) que muda o estado do vivo/gravando.
/// Só `STOPPED` conta como parado: "iniciando" e "parando" ainda protegem.
pub fn interpreta(v: &Value) -> Option<Mudanca> {
    let d = &v["d"];
    let (tipo, dados) = match v["op"].as_u64()? {
        5 => (d["eventType"].as_str()?, &d["eventData"]),
        7 if d["requestStatus"]["result"].as_bool() == Some(true) => (d["requestType"].as_str()?, &d["responseData"]),
        _ => return None,
    };
    let saida = match tipo {
        "StreamStateChanged" | "GetStreamStatus" => Saida::Vivo,
        "RecordStateChanged" | "GetRecordStatus" => Saida::Gravando,
        _ => return None,
    };
    let ativo = match dados["outputState"].as_str() {
        Some(e) => e != "OBS_WEBSOCKET_OUTPUT_STOPPED",
        None => dados["outputActive"].as_bool()?,
    };
    Some(Mudanca { saida, ativo, ms: dados["outputDuration"].as_u64() })
}

fn aplica(m: Mudanca) {
    match m.saida {
        Saida::Vivo => {
            AO_VIVO.store(m.ativo, Relaxed);
            if let Ok(mut d) = VIVO_DESDE.lock() {
                let agora = Instant::now();
                *d = match (m.ativo, m.ms) {
                    (false, _) => None,
                    (true, Some(ms)) => Some(agora.checked_sub(Duration::from_millis(ms)).unwrap_or(agora)),
                    (true, None) => d.or(Some(agora)),
                };
            }
        }
        Saida::Gravando => GRAVANDO.store(m.ativo, Relaxed),
    }
}

fn limpa() {
    AO_VIVO.store(false, Relaxed);
    GRAVANDO.store(false, Relaxed);
    if let Ok(mut d) = VIVO_DESDE.lock() {
        *d = None;
    }
}

fn avisa(hwnd: isize) {
    if hwnd != 0 {
        crate::platform::post(hwnd, WM_OBS, 0, 0);
    }
}

// ---------- conexão ----------

fn sessao(stream: &TcpStream, senha: &str, hwnd: isize, parar: &AtomicBool) -> io::Result<()> {
    let mut s = stream;
    aperto(&mut s)?;
    while let Some(txt) = le_mensagem(&mut s)? {
        let Ok(v) = serde_json::from_str::<Value>(&txt) else { continue };
        match v["op"].as_u64() {
            Some(0) => {
                let mut d = json!({ "rpcVersion": 1, "eventSubscriptions": ASSINATURA_SAIDAS });
                if let (Some(desafio), Some(salt)) = (v["d"]["authentication"]["challenge"].as_str(), v["d"]["authentication"]["salt"].as_str()) {
                    d["authentication"] = json!(autenticacao(senha, salt, desafio));
                }
                envia(&mut s, json!({ "op": 1, "d": d }))?;
            }
            Some(2) => {
                IDENTIFICADO.store(true, Relaxed);
                for tipo in ["GetStreamStatus", "GetRecordStatus"] {
                    envia(&mut s, json!({ "op": 6, "d": { "requestType": tipo, "requestId": tipo } }))?;
                }
            }
            _ => {
                if let (Some(m), false) = (interpreta(&v), parar.load(Relaxed)) {
                    aplica(m);
                    avisa(hwnd);
                }
            }
        }
    }
    Ok(())
}

/// A última conexão chegou a se identificar (senha certa). Sem isso, o OBS fecha em silêncio.
static IDENTIFICADO: AtomicBool = AtomicBool::new(false);
/// Já avisou que o OBS recusou a conexão (não repete a cada tentativa).
static RECUSADO: AtomicBool = AtomicBool::new(false);

pub struct Handle {
    parar: Arc<AtomicBool>,
    acorda: Sender<()>,
    sock: Arc<Mutex<Option<TcpStream>>>,
    hwnd: isize,
}

impl Handle {
    pub fn start(hwnd: isize, senha: &str) -> Handle {
        let (acorda, rx) = channel::<()>();
        let parar = Arc::new(AtomicBool::new(false));
        let sock: Arc<Mutex<Option<TcpStream>>> = Arc::new(Mutex::new(None));
        let (p, so, senha) = (parar.clone(), sock.clone(), senha.to_string());
        std::thread::spawn(move || {
            // fixo: se o OBS abrir durante a transmissão, o modo seguro liga logo
            let espera = Duration::from_secs(15);
            loop {
                match TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], PORTA)), Duration::from_secs(3)) {
                    Ok(s) => {
                        *so.lock().unwrap() = s.try_clone().ok();
                        if p.load(Relaxed) {
                            return;
                        }
                        let _ = s.set_nodelay(true);
                        let _ = sessao(&s, &senha, hwnd, &p);
                        *so.lock().unwrap() = None;
                        if p.load(Relaxed) {
                            return;
                        }
                        // fechou sem nunca se identificar: senha errada (ou vazia) com a autenticação ligada
                        if !IDENTIFICADO.swap(false, Relaxed) {
                            if !RECUSADO.swap(true, Relaxed) {
                                crate::log("obs: o OBS recusou a conexão (senha?)");
                            }
                        } else {
                            RECUSADO.store(false, Relaxed);
                        }
                        limpa();
                        avisa(hwnd);
                    }
                    Err(_) => {}
                }
                // dorme; só acorda antes se o módulo foi desligado
                if !matches!(rx.recv_timeout(espera), Err(RecvTimeoutError::Timeout)) {
                    return;
                }
            }
        });
        Handle { parar, acorda, sock, hwnd }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.parar.store(true, Relaxed);
        let _ = self.acorda.send(());
        if let Some(s) = self.sock.lock().ok().and_then(|mut s| s.take()) {
            let _ = s.shutdown(Shutdown::Both); // destrava a leitura da thread
        }
        limpa();
        avisa(self.hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autenticacao_v5_do_protocolo() {
        // exemplo da documentação do obs-websocket
        let a = autenticacao("supersecretpassword", "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=", "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=");
        assert_eq!(a, "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=");
    }

    #[test]
    fn base64_com_preenchimento() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
    }

    #[test]
    fn quadro_ida_e_volta() {
        for tam in [0usize, 5, 125, 126, 300, 70_000] {
            let dados: Vec<u8> = (0..tam).map(|i| (i * 7) as u8).collect();
            let f = codifica(1, &dados, [1, 2, 3, 4]);
            assert_eq!(f[1] & 0x80, 0x80, "cliente sempre mascara");
            let (fim, op, d) = le_quadro(&mut &f[..]).unwrap();
            assert!(fim && op == 1 && d == dados, "tamanho {tam}");
        }
        // quadro do servidor (sem máscara), 126 = tamanho em 2 bytes
        let mut srv = vec![0x81, 126, 0, 3];
        srv.extend(b"abc");
        assert_eq!(le_quadro(&mut &srv[..]).unwrap(), (true, 1, b"abc".to_vec()));
        // recusa tamanho absurdo sem alocar
        let mut enorme = vec![0x81, 127];
        enorme.extend(u64::MAX.to_be_bytes());
        assert!(le_quadro(&mut &enorme[..]).is_err());
    }

    /// Leitura de um lado, escrita no outro.
    struct Par(Vec<u8>, usize, Vec<u8>);
    impl Read for Par {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            let n = b.len().min(self.0.len() - self.1);
            b[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
            self.1 += n;
            Ok(n)
        }
    }
    impl Write for Par {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.2.extend(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn mensagem_fragmentada_com_ping_no_meio() {
        let mut ent = vec![0x01, 3];
        ent.extend(b"ab{"); // texto, sem FIN
        ent.extend([0x89, 2, 9, 9]); // ping
        ent.extend([0x80, 2]); // continuação, FIN
        ent.extend(b"}x");
        let mut p = Par(ent, 0, vec![]);
        assert_eq!(le_mensagem(&mut p).unwrap().as_deref(), Some("ab{}x"));
        // respondeu o pong (opcode 10, mascarado, mesmo conteúdo)
        assert_eq!(p.2[0], 0x8A);
        assert_eq!(p.2[1], 0x80 | 2);
        // close do servidor
        let mut p = Par(vec![0x88, 0], 0, vec![]);
        assert_eq!(le_mensagem(&mut p).unwrap(), None);
    }

    #[test]
    fn eventos_e_estado_inicial() {
        let ev = |t: &str, estado: &str, ativo: bool| json!({"op":5,"d":{"eventType":t,"eventData":{"outputActive":ativo,"outputState":estado}}});
        let m = interpreta(&ev("StreamStateChanged", "OBS_WEBSOCKET_OUTPUT_STARTED", true)).unwrap();
        assert_eq!((m.saida, m.ativo), (Saida::Vivo, true));
        // parando ainda protege; só STOPPED libera
        assert!(interpreta(&ev("StreamStateChanged", "OBS_WEBSOCKET_OUTPUT_STOPPING", true)).unwrap().ativo);
        assert!(!interpreta(&ev("RecordStateChanged", "OBS_WEBSOCKET_OUTPUT_STOPPED", false)).unwrap().ativo);
        assert_eq!(interpreta(&ev("RecordStateChanged", "OBS_WEBSOCKET_OUTPUT_PAUSED", true)).unwrap().saida, Saida::Gravando);
        assert!(interpreta(&ev("InputMuteStateChanged", "x", true)).is_none());
        let resp = json!({"op":7,"d":{"requestType":"GetStreamStatus","requestId":"x","requestStatus":{"result":true,"code":100},"responseData":{"outputActive":true,"outputDuration":83000}}});
        assert_eq!(interpreta(&resp), Some(Mudanca { saida: Saida::Vivo, ativo: true, ms: Some(83000) }));
        let falha = json!({"op":7,"d":{"requestType":"GetStreamStatus","requestStatus":{"result":false,"code":600}}});
        assert!(interpreta(&falha).is_none());
        assert!(interpreta(&json!({"op":2,"d":{}})).is_none());
    }

    #[test]
    fn mascaramento() {
        let (t, x) = mascara(true, "WhatsApp", "Mãe".into(), "senha do banco é 1234".into());
        assert_eq!((t.as_str(), x.as_str()), ("Mensagem do WhatsApp", ""));
        assert_eq!(so_app(""), "Mensagem");
        let (t, x) = mascara(false, "WhatsApp", "Mãe".into(), "oi".into());
        assert_eq!((t.as_str(), x.as_str()), ("Mãe", "oi"));
    }
}
