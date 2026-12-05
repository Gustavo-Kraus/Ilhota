//! Celular pelo protocolo do KDE Connect (app grátis no Android): notificações,
//! ligações e bateria do celular aparecem na ilha, e dá para responder
//! mensagens. Tudo pela rede local (Wi-Fi), sem cabo e sem servidor.
//!
//! Como funciona (protocolo 8):
//! - Descoberta: cada lado manda a identidade em JSON por UDP (porta 1716).
//! - Quem recebe o UDP abre TCP para o outro, manda a identidade e vira o
//!   servidor TLS; o outro vira cliente TLS. Os dois mostram um certificado
//!   próprio (autoassinado; o nome comum é o id do aparelho).
//! - Pareamento: `kdeconnect.pair {pair: true, timestamp}`; os dois mostram o
//!   mesmo código (SHA-256 das duas chaves públicas + timestamp) e o
//!   certificado do outro fica guardado: depois disso só ele é aceito.
//! - Pacotes: JSON, um por linha.
//!
//! Só Rust puro (rustls + RustCrypto): serve igual no Linux. O que é do
//! sistema (onde guardar a chave, como avisar a janela) vem de fora.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, CryptoProvider};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{DigitallySignedStruct, DistinguishedName, SignatureScheme};
use serde_json::{json, Value};

pub const UDP_PORT: u16 = 1716;
const TCP_PORTS: std::ops::RangeInclusive<u16> = 1716..=1764;
const PROTOCOL: u64 = 8;

const INCOMING: &[&str] = &["kdeconnect.ping", "kdeconnect.battery", "kdeconnect.notification", "kdeconnect.telephony"];
const OUTGOING: &[&str] = &["kdeconnect.ping", "kdeconnect.battery.request", "kdeconnect.notification.request", "kdeconnect.notification.reply", "kdeconnect.notification.action", "kdeconnect.telephony.request_mute", "kdeconnect.share.request"];

// ---------- o que a ilha vê ----------

#[derive(Clone, Debug, PartialEq)]
pub struct Notif {
    pub id: String,
    pub app: String,
    pub title: String,
    pub text: String,
    /// Dá para responder (mensagens).
    pub reply_id: Option<String>,
    pub clearable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pairing {
    /// O celular pediu (true) ou nós pedimos (false).
    pub incoming: bool,
    /// O mesmo código aparece no celular.
    pub code: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub connected: bool,
    pub paired: bool,
    /// (porcentagem, carregando)
    pub battery: Option<(i32, bool)>,
    pub pairing: Option<Pairing>,
    pub notifs: Vec<Notif>,
    /// Ligação tocando agora: nome ou número.
    pub ringing: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Notif { device: String, app: String, title: String, text: String },
    Ringing { who: String },
    Missed { who: String },
    PairRequest { device: String, code: String },
    Paired { device: String },
    Unpaired { device: String },
    Ping { device: String },
    LowBattery { device: String, pct: i32 },
}

#[derive(Default)]
pub struct State {
    pub devices: Vec<Device>,
    pub events: Vec<Event>,
    /// Nome com que este PC aparece no celular.
    pub my_name: String,
}

pub enum Cmd {
    Pair(String),
    Accept(String),
    Reject(String),
    Unpair(String),
    Reply { device: String, reply_id: String, text: String },
    Dismiss { device: String, id: String },
    Mute(String),
    /// Manda a identidade de novo pela rede (procura o celular).
    Announce,
    /// Manda um arquivo para o celular (vai para Downloads lá).
    Share { device: String, path: std::path::PathBuf },
}

/// Onde guardar o que precisa sobreviver (a chave fica protegida pelo sistema).
pub struct Storage {
    pub load: Box<dyn Fn(&str) -> Option<String> + Send + Sync>,
    pub save: Box<dyn Fn(&str, &str) + Send + Sync>,
    pub load_secret: Box<dyn Fn(&str) -> Option<String> + Send + Sync>,
    pub save_secret: Box<dyn Fn(&str, &str) + Send + Sync>,
}

pub struct Phone {
    pub state: Arc<Mutex<State>>,
    /// Porta TCP em que ficou escutando (1716..=1764).
    #[cfg_attr(not(test), allow(dead_code))]
    pub port: u16,
    tx: Sender<Cmd>,
    stop: Arc<AtomicBool>,
}

impl Phone {
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    /// Para outra parte do programa (o explorador) ver os aparelhos e mandar comandos.
    pub fn handle(&self) -> Handle {
        Handle { state: self.state.clone(), tx: self.tx.clone() }
    }
}

#[derive(Clone)]
pub struct Handle {
    pub state: Arc<Mutex<State>>,
    tx: Sender<Cmd>,
}

impl Handle {
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }

    /// Celulares pareados e conectados agora: (id, nome).
    pub fn ready(&self) -> Vec<(String, String)> {
        self.state.lock().map(|s| s.devices.iter().filter(|d| d.paired && d.connected).map(|d| (d.id.clone(), d.name.clone())).collect()).unwrap_or_default()
    }
}

impl Drop for Phone {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

// ---------- identidade e certificado ----------

struct Me {
    id: String,
    name: String,
    cert: CertificateDer<'static>,
    key: PrivateKeyDer<'static>,
    spki: Vec<u8>,
    tcp_port: u16,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    (s.len() % 2 == 0).then_some(())?;
    // get: arquivo estragado com acento não pode cortar no meio de uma letra (pânico)
    (0..s.len()).step_by(2).map(|i| s.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect()
}

/// TLV do DER.
fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    let n = content.len();
    if n < 0x80 {
        out.push(n as u8);
    } else if n < 0x100 {
        out.extend([0x81, n as u8]);
    } else {
        out.extend([0x82, (n >> 8) as u8, n as u8]);
    }
    out.extend_from_slice(content);
    out
}

fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
    tlv(0x30, &parts.concat())
}

/// Lê um TLV em `b[i..]`: (tag, início do conteúdo, fim).
fn read_tlv(b: &[u8], i: usize) -> Option<(u8, usize, usize)> {
    let tag = *b.get(i)?;
    let l0 = *b.get(i + 1)? as usize;
    let (len, start) = if l0 < 0x80 {
        (l0, i + 2)
    } else {
        let n = l0 & 0x7f;
        if n == 0 || n > 3 {
            return None;
        }
        let mut len = 0usize;
        for k in 0..n {
            len = (len << 8) | *b.get(i + 2 + k)? as usize;
        }
        (len, i + 2 + n)
    };
    let end = start.checked_add(len)?;
    (end <= b.len()).then_some((tag, start, end))
}

/// Chave pública (SubjectPublicKeyInfo, DER) de um certificado X.509.
pub fn cert_spki(cert: &[u8]) -> Option<Vec<u8>> {
    let (_, c0, _) = read_tlv(cert, 0)?; // Certificate
    let (_, t0, t1) = read_tlv(cert, c0)?; // tbsCertificate
    let mut i = t0;
    let mut idx = 0;
    while i < t1 {
        let (tag, _, end) = read_tlv(cert, i)?;
        if idx == 0 && tag == 0xA0 {
            i = end; // versão
            continue;
        }
        // serial, algoritmo, emissor, validade, sujeito, chave
        if idx == 5 {
            return Some(cert[i..end].to_vec());
        }
        idx += 1;
        i = end;
    }
    None
}

/// Certificado autoassinado ECDSA P-256 com CN = id (o que o KDE Connect espera).
fn make_cert(id: &str, secret: &p256::SecretKey) -> Result<Vec<u8>, String> {
    use p256::ecdsa::signature::Signer;
    use p256::pkcs8::EncodePublicKey;
    let oid = |o: &[u8]| tlv(0x06, o);
    let name = seq(&[
        tlv(0x31, &seq(&[oid(&[0x55, 0x04, 0x0A]), tlv(0x0C, b"KDE")])),
        tlv(0x31, &seq(&[oid(&[0x55, 0x04, 0x0B]), tlv(0x0C, b"Kde connect")])),
        tlv(0x31, &seq(&[oid(&[0x55, 0x04, 0x03]), tlv(0x0C, id.as_bytes())])),
    ]);
    let ecdsa_sha256 = seq(&[oid(&[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x04, 0x03, 0x02])]);
    let mut serial = crate::gcal::random_bytes(8);
    serial[0] &= 0x7f;
    serial[0] |= 0x01;
    let spki = secret.public_key().to_public_key_der().map_err(|e| e.to_string())?;
    let tbs = seq(&[
        tlv(0xA0, &tlv(0x02, &[2])), // v3
        tlv(0x02, &serial),
        ecdsa_sha256.clone(),
        name.clone(),
        seq(&[tlv(0x17, b"240101000000Z"), tlv(0x17, b"440101000000Z")]),
        name,
        spki.as_bytes().to_vec(),
    ]);
    let sk = p256::ecdsa::SigningKey::from(secret);
    let sig: p256::ecdsa::Signature = sk.sign(&tbs);
    let mut bits = vec![0u8];
    bits.extend_from_slice(sig.to_der().as_bytes());
    Ok(seq(&[tbs, ecdsa_sha256, tlv(0x03, &bits)]))
}

/// Carrega (ou cria na primeira vez) o id, a chave e o certificado deste PC.
fn load_me(st: &Storage, name: String) -> Result<Me, String> {
    use p256::pkcs8::{DecodePrivateKey, EncodePrivateKey};
    let id = match (st.load)("phone-id").filter(|v| v.len() >= 32) {
        Some(v) => v.trim().to_string(),
        None => {
            let id = hex(&crate::gcal::random_bytes(16));
            (st.save)("phone-id", &id);
            id
        }
    };
    let secret = (st.load_secret)("phone-key").and_then(|h| unhex(&h)).and_then(|d| p256::SecretKey::from_pkcs8_der(&d).ok());
    let (secret, fresh) = match secret {
        Some(s) => (s, false),
        None => loop {
            if let Ok(s) = p256::SecretKey::from_slice(&crate::gcal::random_bytes(32)) {
                break (s, true);
            }
        },
    };
    let pkcs8 = secret.to_pkcs8_der().map_err(|e| e.to_string())?.as_bytes().to_vec();
    let cert = match (st.load)("phone-cert").and_then(|h| unhex(&h)).filter(|_| !fresh) {
        Some(c) => c,
        None => {
            let c = make_cert(&id, &secret)?;
            (st.save_secret)("phone-key", &hex(&pkcs8));
            (st.save)("phone-cert", &hex(&c));
            c
        }
    };
    let spki = cert_spki(&cert).ok_or("certificado inválido")?;
    Ok(Me { id, name, cert: CertificateDer::from(cert), key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(pkcs8)), spki, tcp_port: 0 })
}

/// Código de 8 letras que aparece nos dois aparelhos ao parear.
pub fn pair_code(a: &[u8], b: &[u8], timestamp: i64) -> String {
    use sha2::{Digest, Sha256};
    let (x, y) = if a <= b { (a, b) } else { (b, a) };
    let mut h = Sha256::new();
    h.update(x);
    h.update(y);
    h.update(timestamp.to_string().as_bytes());
    hex(&h.finalize())[..8].to_uppercase()
}

/// Nome aceito pelo protocolo: até 32 letras, sem pontuação.
pub fn clean_device_name(n: &str) -> String {
    let s: String = n.chars().filter(|c| !"\"',;:.!?()[]<>".contains(*c)).take(32).collect();
    if s.trim().is_empty() {
        "Ilhota".into()
    } else {
        s.trim().to_string()
    }
}

fn identity(me: &Me, target: Option<(&str, u64)>) -> String {
    let mut body = json!({
        "deviceId": me.id, "deviceName": me.name, "deviceType": "desktop", "protocolVersion": PROTOCOL,
        "incomingCapabilities": INCOMING, "outgoingCapabilities": OUTGOING, "tcpPort": me.tcp_port,
    });
    if let Some((t, v)) = target {
        body["targetDeviceId"] = t.into();
        body["targetProtocolVersion"] = v.min(PROTOCOL).into();
    }
    packet("kdeconnect.identity", body)
}

fn packet(ty: &str, body: Value) -> String {
    let mut s = json!({ "id": 0, "type": ty, "body": body }).to_string();
    s.push('\n');
    s
}

// ---------- TLS ----------

/// Aceita qualquer certificado na conversa (confiança no primeiro uso); quem
/// decide se é o celular pareado é a comparação com o guardado.
#[derive(Debug)]
struct AnyCert(Arc<CryptoProvider>);

impl ServerCertVerifier for AnyCert {
    fn verify_server_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], _: UnixTime) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

impl ClientCertVerifier for AnyCert {
    fn offer_client_auth(&self) -> bool {
        true
    }
    fn client_auth_mandatory(&self) -> bool {
        true
    }
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }
    fn verify_client_cert(&self, _: &CertificateDer<'_>, _: &[CertificateDer<'_>], _: UnixTime) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }
    fn verify_tls12_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(&self, m: &[u8], c: &CertificateDer<'_>, d: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(m, c, d, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

struct Tls {
    client: Arc<rustls::ClientConfig>,
    server: Arc<rustls::ServerConfig>,
}

fn tls_configs(me: &Me) -> Result<Tls, String> {
    let prov = Arc::new(rustls_rustcrypto::provider());
    let v = Arc::new(AnyCert(prov.clone()));
    let mut client = rustls::ClientConfig::builder_with_provider(prov.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(v.clone())
        .with_client_auth_cert(vec![me.cert.clone()], me.key.clone_key())
        .map_err(|e| e.to_string())?;
    client.enable_sni = false;
    let server = rustls::ServerConfig::builder_with_provider(prov)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_client_cert_verifier(v)
        .with_single_cert(vec![me.cert.clone()], me.key.clone_key())
        .map_err(|e| e.to_string())?;
    Ok(Tls { client: Arc::new(client), server: Arc::new(server) })
}

enum Stream {
    C(rustls::StreamOwned<rustls::ClientConnection, TcpStream>),
    S(rustls::StreamOwned<rustls::ServerConnection, TcpStream>),
}

impl Stream {
    fn peer_cert(&self) -> Option<Vec<u8>> {
        let certs = match self {
            Stream::C(s) => s.conn.peer_certificates(),
            Stream::S(s) => s.conn.peer_certificates(),
        };
        certs.and_then(|c| c.first()).map(|c| c.as_ref().to_vec())
    }
    fn handshake(&mut self) -> std::io::Result<()> {
        match self {
            Stream::C(s) => {
                while s.conn.is_handshaking() {
                    s.conn.complete_io(&mut s.sock)?;
                }
            }
            Stream::S(s) => {
                while s.conn.is_handshaking() {
                    s.conn.complete_io(&mut s.sock)?;
                }
            }
        }
        Ok(())
    }
    fn sock(&self) -> &TcpStream {
        match self {
            Stream::C(s) => &s.sock,
            Stream::S(s) => &s.sock,
        }
    }
}

impl Read for Stream {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Stream::C(s) => s.read(b),
            Stream::S(s) => s.read(b),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        match self {
            Stream::C(s) => s.write(b),
            Stream::S(s) => s.write(b),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Stream::C(s) => s.flush(),
            Stream::S(s) => s.flush(),
        }
    }
}

// ---------- serviço ----------

/// Comando para uma conexão aberta.
enum Conn {
    Send(String),
    Pair,
    Accept,
    Reject,
    Unpair,
}

struct Shared {
    /// Onde escutamos (0.0.0.0 de verdade; 127.0.0.1 nos testes).
    ip: [u8; 4],
    me: Me,
    tls: Tls,
    state: Arc<Mutex<State>>,
    store: Storage,
    notify: Box<dyn Fn() + Send + Sync>,
    conns: Mutex<HashMap<String, Sender<Conn>>>,
    stop: Arc<AtomicBool>,
}

impl Shared {
    fn paired(&self) -> HashMap<String, (String, Vec<u8>)> {
        let raw = (self.store.load)("phone-paired").unwrap_or_default();
        let j: Value = serde_json::from_str(&raw).unwrap_or(json!({}));
        j.as_object()
            .map(|o| o.iter().filter_map(|(k, v)| Some((k.clone(), (v["name"].as_str()?.to_string(), unhex(v["cert"].as_str()?)?)))).collect())
            .unwrap_or_default()
    }
    fn save_paired(&self, id: &str, entry: Option<(&str, &[u8])>) {
        let mut all = self.paired();
        match entry {
            Some((n, c)) => {
                all.insert(id.to_string(), (n.to_string(), c.to_vec()));
            }
            None => {
                all.remove(id);
            }
        }
        let j: serde_json::Map<String, Value> = all.into_iter().map(|(k, (n, c))| (k, json!({"name": n, "cert": hex(&c)}))).collect();
        (self.store.save)("phone-paired", &Value::Object(j).to_string());
    }
    fn update(&self, id: &str, f: impl FnOnce(&mut Device)) {
        let mut st = self.state.lock().unwrap();
        if let Some(d) = st.devices.iter_mut().find(|d| d.id == id) {
            f(d);
        }
        drop(st);
        (self.notify)();
    }
    fn event(&self, e: Event) {
        self.state.lock().unwrap().events.push(e);
        (self.notify)();
    }
}

/// Liga o serviço: escuta a rede e procura o celular. `notify` roda (em outra
/// thread) sempre que algo muda em `state`.
pub fn start(name: &str, store: Storage, notify: Box<dyn Fn() + Send + Sync>) -> Result<Phone, String> {
    start_on([0, 0, 0, 0], true, name, store, notify)
}

/// `lan = false`: só em 127.0.0.1 e sem UDP (testes).
fn start_on(ip: [u8; 4], lan: bool, name: &str, store: Storage, notify: Box<dyn Fn() + Send + Sync>) -> Result<Phone, String> {
    let mut me = load_me(&store, clean_device_name(name))?;
    // TCP primeiro: a porta vai na identidade
    let listener = TCP_PORTS.clone().find_map(|p| TcpListener::bind((IpAddr::from(ip), p)).ok()).ok_or("nenhuma porta livre entre 1716 e 1764")?;
    me.tcp_port = listener.local_addr().map(|a| a.port()).unwrap_or(1716);
    let port = me.tcp_port;
    let tls = tls_configs(&me)?;
    let state = Arc::new(Mutex::new(State { my_name: me.name.clone(), ..Default::default() }));
    let stop = Arc::new(AtomicBool::new(false));
    let sh = Arc::new(Shared { ip, me, tls, state: state.clone(), store, notify, conns: Mutex::new(HashMap::new()), stop: stop.clone() });
    // aparelhos já pareados aparecem mesmo fora de alcance
    {
        let mut st = state.lock().unwrap();
        for (id, (n, _)) in sh.paired() {
            st.devices.push(Device { id, name: n, connected: false, paired: true, battery: None, pairing: None, notifs: Vec::new(), ringing: None });
        }
    }
    let (tx, rx) = channel();
    {
        let sh = sh.clone();
        let _ = std::thread::Builder::new().name("celular-tcp".into()).spawn(move || accept_loop(sh, listener));
    }
    if lan {
        let sh = sh.clone();
        let _ = std::thread::Builder::new().name("celular-udp".into()).spawn(move || udp_loop(sh));
    }
    {
        let sh = sh.clone();
        let _ = std::thread::Builder::new().name("celular".into()).spawn(move || cmd_loop(sh, rx, lan));
    }
    Ok(Phone { state, port, tx, stop })
}

fn cmd_loop(sh: Arc<Shared>, rx: Receiver<Cmd>, lan: bool) {
    let mut last_announce = Instant::now() - Duration::from_secs(3600);
    loop {
        if sh.stop.load(Ordering::Relaxed) {
            return;
        }
        // anuncia logo, e de tempos em tempos (mais seguido se nada conectado)
        let none = sh.conns.lock().unwrap().is_empty();
        let every = if none { 30 } else { 300 };
        if lan && last_announce.elapsed().as_secs() >= every {
            announce(&sh);
            last_announce = Instant::now();
        }
        let c = match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(c) => c,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return,
        };
        let send = |id: &str, m: Conn| {
            if let Some(t) = sh.conns.lock().unwrap().get(id) {
                let _ = t.send(m);
            }
        };
        match c {
            Cmd::Announce => {
                announce(&sh);
                last_announce = Instant::now();
            }
            Cmd::Pair(id) => send(&id, Conn::Pair),
            Cmd::Accept(id) => send(&id, Conn::Accept),
            Cmd::Reject(id) => send(&id, Conn::Reject),
            Cmd::Unpair(id) => {
                if sh.conns.lock().unwrap().contains_key(&id) {
                    send(&id, Conn::Unpair);
                } else {
                    // fora de alcance: esquece daqui
                    sh.save_paired(&id, None);
                    sh.state.lock().unwrap().devices.retain(|d| d.id != id);
                    (sh.notify)();
                }
            }
            Cmd::Reply { device, reply_id, text } => send(&device, Conn::Send(packet("kdeconnect.notification.reply", json!({"requestReplyId": reply_id, "message": text})))),
            Cmd::Dismiss { device, id } => {
                send(&device, Conn::Send(packet("kdeconnect.notification.request", json!({"cancel": id}))));
                sh.update(&device, |d| d.notifs.retain(|n| n.id != id));
            }
            Cmd::Mute(id) => send(&id, Conn::Send(packet("kdeconnect.telephony.request_mute", json!({})))),
            Cmd::Share { device, path } => {
                let sh = sh.clone();
                let _ = std::thread::Builder::new().name("celular-envio".into()).spawn(move || {
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    match share_file(&sh, &device, &path) {
                        Ok(()) => crate::log(&format!("celular: enviado {name}")),
                        Err(e) => crate::log(&format!("celular: não deu para enviar {name}: {e}")),
                    }
                });
            }
        }
    }
}

/// Envio de arquivo (como o KDE Connect): abrimos uma porta, avisamos o
/// celular com o tamanho e a porta, ele conecta (nós somos o servidor TLS) e
/// recebe os bytes. Só o celular pareado (mesmo certificado) recebe.
fn share_file(sh: &Arc<Shared>, device: &str, path: &std::path::Path) -> Result<(), String> {
    let cert = sh.paired().remove(device).map(|(_, c)| c).ok_or("celular não pareado")?;
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let listener = (1739..=1764u16).find_map(|p| TcpListener::bind((IpAddr::from(sh.ip), p)).ok()).ok_or("nenhuma porta livre para o envio")?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "arquivo".into());
    let mut pkt = json!({ "id": 0, "type": "kdeconnect.share.request", "body": {"filename": name, "open": false}, "payloadSize": size, "payloadTransferInfo": {"port": port} }).to_string();
    pkt.push('\n');
    {
        let conns = sh.conns.lock().unwrap();
        let t = conns.get(device).ok_or("celular desconectado")?;
        t.send(Conn::Send(pkt)).map_err(|_| "celular desconectado".to_string())?;
    }
    // espera o celular conectar (até 30 s)
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let start = Instant::now();
    let sock = loop {
        match listener.accept() {
            Ok((s, _)) => break s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if start.elapsed() > Duration::from_secs(30) || sh.stop.load(Ordering::Relaxed) {
                    return Err("o celular não buscou o arquivo".into());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    sock.set_nonblocking(false).ok();
    sock.set_read_timeout(Some(Duration::from_secs(20))).ok();
    sock.set_write_timeout(Some(Duration::from_secs(20))).ok();
    let conn = rustls::ServerConnection::new(sh.tls.server.clone()).map_err(|e| e.to_string())?;
    let mut st = Stream::S(rustls::StreamOwned::new(conn, sock));
    st.handshake().map_err(|e| format!("TLS: {e}"))?;
    if st.peer_cert().as_deref() != Some(cert.as_slice()) {
        return Err("quem conectou não é o celular pareado".into());
    }
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        st.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    st.flush().map_err(|e| e.to_string())?;
    if let Stream::S(s) = &mut st {
        s.conn.send_close_notify();
        let _ = s.conn.complete_io(&mut s.sock);
    }
    Ok(())
}

/// Manda a identidade por UDP para a rede toda.
fn announce(sh: &Shared) {
    let Ok(s) = UdpSocket::bind(("0.0.0.0", 0)) else { return };
    let _ = s.set_broadcast(true);
    let pkt = identity(&sh.me, None);
    let _ = s.send_to(pkt.as_bytes(), ("255.255.255.255", UDP_PORT));
}

fn udp_loop(sh: Arc<Shared>) {
    let s = match UdpSocket::bind(("0.0.0.0", UDP_PORT)) {
        Ok(s) => s,
        Err(e) => {
            // outro programa (o próprio KDE Connect) já usa a porta: ainda dá
            // para achar o celular pelo nosso anúncio
            crate::log(&format!("celular: UDP {UDP_PORT} ocupada ({e}); só anunciando"));
            return;
        }
    };
    let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
    let mut buf = vec![0u8; 8192];
    while !sh.stop.load(Ordering::Relaxed) {
        let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
        let Ok(j) = serde_json::from_slice::<Value>(buf[..n].trim_ascii()) else { continue };
        if j["type"] != "kdeconnect.identity" {
            continue;
        }
        let b = &j["body"];
        let Some(id) = b["deviceId"].as_str() else { continue };
        if id == sh.me.id || sh.conns.lock().unwrap().contains_key(id) {
            continue;
        }
        let port = b["tcpPort"].as_u64().unwrap_or(1716) as u16;
        let ident = b.clone();
        let sh2 = sh.clone();
        let _ = std::thread::Builder::new().name("celular-con".into()).spawn(move || {
            if let Err(e) = connect_out(sh2, from.ip(), port, ident) {
                crate::log(&format!("celular: conexão de saída: {e}"));
            }
        });
    }
}

fn accept_loop(sh: Arc<Shared>, l: TcpListener) {
    let _ = l.set_nonblocking(true);
    while !sh.stop.load(Ordering::Relaxed) {
        match l.accept() {
            Ok((s, _)) => {
                // no Windows o socket aceito herda o modo não bloqueante
                let _ = s.set_nonblocking(false);
                let sh2 = sh.clone();
                let _ = std::thread::Builder::new().name("celular-con".into()).spawn(move || {
                    if let Err(e) = connect_in(sh2, s) {
                        crate::log(&format!("celular: conexão de entrada: {e}"));
                    }
                });
            }
            Err(_) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
}

/// Lê uma linha sem ler além dela (o que vem depois é o TLS).
fn read_plain_line(s: &mut TcpStream) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut b = [0u8; 1];
    while out.len() < 64 * 1024 {
        if s.read(&mut b)? == 0 {
            break;
        }
        if b[0] == b'\n' {
            break;
        }
        out.push(b[0]);
    }
    Ok(out)
}

/// Recebemos o UDP do celular: abrimos TCP, mandamos a identidade, somos o servidor TLS.
fn connect_out(sh: Arc<Shared>, ip: IpAddr, port: u16, ident: Value) -> Result<(), String> {
    let mut sock = TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(5)).map_err(|e| e.to_string())?;
    let peer_id = ident["deviceId"].as_str().unwrap_or("").to_string();
    let ver = ident["protocolVersion"].as_u64().unwrap_or(7);
    sock.write_all(identity(&sh.me, Some((&peer_id, ver))).as_bytes()).map_err(|e| e.to_string())?;
    let conn = rustls::ServerConnection::new(sh.tls.server.clone()).map_err(|e| e.to_string())?;
    session(sh, Stream::S(rustls::StreamOwned::new(conn, sock)), ident)
}

/// O celular abriu TCP para nós (respondendo ao nosso anúncio): ele manda a
/// identidade e nós somos o cliente TLS.
fn connect_in(sh: Arc<Shared>, mut sock: TcpStream) -> Result<(), String> {
    sock.set_read_timeout(Some(Duration::from_secs(10))).ok();
    let line = read_plain_line(&mut sock).map_err(|e| e.to_string())?;
    let j: Value = serde_json::from_slice(line.trim_ascii()).map_err(|_| "identidade inválida".to_string())?;
    if j["type"] != "kdeconnect.identity" {
        return Err("esperava identidade".into());
    }
    let ident = j["body"].clone();
    if ident["deviceId"].as_str() == Some(&sh.me.id) {
        return Ok(());
    }
    let conn = rustls::ClientConnection::new(sh.tls.client.clone(), ServerName::try_from("kdeconnect").map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    session(sh, Stream::C(rustls::StreamOwned::new(conn, sock)), ident)
}

fn session(sh: Arc<Shared>, mut st: Stream, mut ident: Value) -> Result<(), String> {
    st.sock().set_read_timeout(Some(Duration::from_secs(10))).ok();
    st.handshake().map_err(|e| format!("TLS: {e}"))?;
    let peer_cert = st.peer_cert().ok_or("celular sem certificado")?;
    let ver = ident["protocolVersion"].as_u64().unwrap_or(7);
    let mut buf: Vec<u8> = Vec::new();
    // protocolo 8: as identidades completas vão de novo, já protegidas
    if ver >= 8 {
        st.write_all(identity(&sh.me, None).as_bytes()).map_err(|e| e.to_string())?;
        let line = read_line(&mut st, &mut buf, Duration::from_secs(10)).ok_or("sem identidade depois do TLS")?;
        let j: Value = serde_json::from_slice(&line).map_err(|_| "identidade inválida".to_string())?;
        if j["body"]["deviceId"] != ident["deviceId"] {
            return Err("identidade trocou no meio".into());
        }
        ident = j["body"].clone();
    }
    let id = ident["deviceId"].as_str().unwrap_or("").to_string();
    let name = clean_device_name(ident["deviceName"].as_str().unwrap_or("Celular"));
    let known = sh.paired().get(&id).map(|(_, c)| c.clone());
    if let Some(c) = &known {
        if *c != peer_cert {
            crate::log(&format!("celular: {name} mudou de certificado; recusado (desfaça o pareamento para parear de novo)"));
            return Err("certificado diferente do pareado".into());
        }
    }
    let peer_spki = cert_spki(&peer_cert).unwrap_or_default();
    let (tx, rx) = channel::<Conn>();
    {
        let mut conns = sh.conns.lock().unwrap();
        if conns.contains_key(&id) {
            return Ok(()); // já conectado pelo outro caminho
        }
        conns.insert(id.clone(), tx);
    }
    let mut paired = known.is_some();
    {
        let mut s = sh.state.lock().unwrap();
        match s.devices.iter_mut().find(|d| d.id == id) {
            Some(d) => {
                d.connected = true;
                d.name = name.clone();
            }
            None => s.devices.push(Device { id: id.clone(), name: name.clone(), connected: true, paired, battery: None, pairing: None, notifs: Vec::new(), ringing: None }),
        }
    }
    (sh.notify)();
    crate::log(&format!("celular: conectado {name} (protocolo {ver}, {})", if paired { "pareado" } else { "não pareado" }));
    let hello = |st: &mut Stream| {
        let _ = st.write_all(packet("kdeconnect.battery.request", json!({"request": true})).as_bytes());
        let _ = st.write_all(packet("kdeconnect.notification.request", json!({"request": true})).as_bytes());
    };
    if paired {
        hello(&mut st);
    }
    st.sock().set_read_timeout(Some(Duration::from_millis(300))).ok();
    // pedido nosso esperando resposta: (timestamp, desde)
    let mut asked: Option<(i64, Instant)> = None;
    // pedido do celular esperando o usuário: timestamp
    let mut incoming: Option<i64> = None;
    let mut dead = false;
    let res = loop {
        if sh.stop.load(Ordering::Relaxed) {
            break Ok(());
        }
        while let Ok(c) = rx.try_recv() {
            let r = match c {
                Conn::Send(p) if paired => st.write_all(p.as_bytes()),
                Conn::Send(_) => Ok(()),
                Conn::Pair => {
                    let ts = crate::gcal::now_unix();
                    asked = Some((ts, Instant::now()));
                    let code = pair_code(&sh.me.spki, &peer_spki, ts);
                    sh.update(&id, |d| d.pairing = Some(Pairing { incoming: false, code }));
                    st.write_all(packet("kdeconnect.pair", json!({"pair": true, "timestamp": ts})).as_bytes())
                }
                Conn::Accept if incoming.is_some() => {
                    incoming = None;
                    paired = true;
                    sh.save_paired(&id, Some((&name, &peer_cert)));
                    sh.update(&id, |d| {
                        d.paired = true;
                        d.pairing = None;
                    });
                    sh.event(Event::Paired { device: name.clone() });
                    let r = st.write_all(packet("kdeconnect.pair", json!({"pair": true})).as_bytes());
                    hello(&mut st);
                    r
                }
                Conn::Reject | Conn::Accept => {
                    incoming = None;
                    asked = None;
                    sh.update(&id, |d| d.pairing = None);
                    st.write_all(packet("kdeconnect.pair", json!({"pair": false})).as_bytes())
                }
                Conn::Unpair => {
                    paired = false;
                    sh.save_paired(&id, None);
                    sh.update(&id, |d| {
                        d.paired = false;
                        d.notifs.clear();
                        d.battery = None;
                    });
                    sh.event(Event::Unpaired { device: name.clone() });
                    st.write_all(packet("kdeconnect.pair", json!({"pair": false})).as_bytes())
                }
            };
            if r.is_err() {
                dead = true;
                break;
            }
        }
        if dead {
            break Ok(());
        }
        if asked.is_some_and(|(_, t)| t.elapsed().as_secs() > 30) {
            asked = None;
            sh.update(&id, |d| d.pairing = None);
        }
        let line = match read_line(&mut st, &mut buf, Duration::ZERO) {
            Some(l) => l,
            None => {
                if buf.as_slice() == b"\xff" {
                    break Ok(()); // fechou
                }
                continue;
            }
        };
        let Ok(p) = serde_json::from_slice::<Value>(&line) else { continue };
        let ty = p["type"].as_str().unwrap_or("");
        let b = &p["body"];
        if ty == "kdeconnect.pair" {
            let want = b["pair"].as_bool().unwrap_or(false);
            if want && asked.is_some() {
                // aceitou o nosso pedido
                asked = None;
                paired = true;
                sh.save_paired(&id, Some((&name, &peer_cert)));
                sh.update(&id, |d| {
                    d.paired = true;
                    d.pairing = None;
                });
                sh.event(Event::Paired { device: name.clone() });
                hello(&mut st);
            } else if want && !paired {
                let ts = b["timestamp"].as_i64().unwrap_or(0);
                if ver >= 8 && (crate::gcal::now_unix() - ts).abs() > 30 * 60 {
                    continue; // relógio muito diferente: o protocolo manda ignorar
                }
                incoming = Some(ts);
                let code = pair_code(&sh.me.spki, &peer_spki, ts);
                sh.update(&id, |d| d.pairing = Some(Pairing { incoming: true, code: code.clone() }));
                sh.event(Event::PairRequest { device: name.clone(), code });
            } else if want && paired {
                // já pareado (o celular esqueceu): confirma
                let _ = st.write_all(packet("kdeconnect.pair", json!({"pair": true})).as_bytes());
            } else {
                // recusou ou desfez
                asked = None;
                incoming = None;
                if paired {
                    paired = false;
                    sh.save_paired(&id, None);
                    sh.event(Event::Unpaired { device: name.clone() });
                }
                sh.update(&id, |d| {
                    d.paired = false;
                    d.pairing = None;
                    d.notifs.clear();
                });
            }
            continue;
        }
        if !paired {
            continue; // o protocolo só aceita o resto depois de parear
        }
        handle(&sh, &id, &name, ty, b);
    };
    sh.conns.lock().unwrap().remove(&id);
    let keep = sh.paired().contains_key(&id);
    {
        let mut s = sh.state.lock().unwrap();
        if keep {
            if let Some(d) = s.devices.iter_mut().find(|d| d.id == id) {
                d.connected = false;
                d.pairing = None;
                d.ringing = None;
            }
        } else {
            s.devices.retain(|d| d.id != id);
        }
    }
    (sh.notify)();
    crate::log(&format!("celular: desconectado {name}"));
    res
}

/// Próxima linha completa (ou `None` se ainda não chegou). Conexão fechada
/// deixa `buf` = [0xff].
fn read_line(st: &mut Stream, buf: &mut Vec<u8>, wait: Duration) -> Option<Vec<u8>> {
    let t0 = Instant::now();
    loop {
        if let Some(p) = buf.iter().position(|c| *c == b'\n') {
            let line: Vec<u8> = buf.drain(..=p).collect();
            return Some(line.trim_ascii().to_vec());
        }
        let mut chunk = [0u8; 8192];
        match st.read(&mut chunk) {
            Ok(0) => {
                buf.clear();
                buf.push(0xff);
                return None;
            }
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > 4 * 1024 * 1024 {
                    buf.clear(); // pacote absurdo
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                if t0.elapsed() >= wait {
                    return None;
                }
            }
            Err(_) => {
                buf.clear();
                buf.push(0xff);
                return None;
            }
        }
    }
}

fn handle(sh: &Shared, id: &str, name: &str, ty: &str, b: &Value) {
    let s = |k: &str| b[k].as_str().unwrap_or("").to_string();
    match ty {
        "kdeconnect.battery" => {
            let pct = b["currentCharge"].as_i64().unwrap_or(-1) as i32;
            let ch = b["isCharging"].as_bool().unwrap_or(false);
            let low = b["thresholdEvent"].as_i64() == Some(1);
            sh.update(id, |d| d.battery = (pct >= 0).then_some((pct, ch)));
            if low {
                sh.event(Event::LowBattery { device: name.to_string(), pct });
            }
        }
        "kdeconnect.notification" => {
            let nid = s("id");
            if b["isCancel"].as_bool() == Some(true) {
                sh.update(id, |d| d.notifs.retain(|n| n.id != nid));
                return;
            }
            let n = Notif {
                id: nid.clone(),
                app: s("appName"),
                title: s("title"),
                text: s("text"),
                reply_id: b["requestReplyId"].as_str().filter(|r| !r.is_empty()).map(String::from),
                clearable: b["isClearable"].as_bool().unwrap_or(true),
            };
            let silent = b["silent"].as_bool().unwrap_or(false);
            let ev = Event::Notif { device: name.to_string(), app: n.app.clone(), title: n.title.clone(), text: n.text.clone() };
            sh.update(id, |d| {
                d.notifs.retain(|x| x.id != nid);
                d.notifs.insert(0, n);
                d.notifs.truncate(30);
            });
            if !silent {
                sh.event(ev);
            }
        }
        "kdeconnect.telephony" => {
            let who = [s("contactName"), s("phoneNumber")].into_iter().find(|v| !v.is_empty()).unwrap_or_else(|| "Número desconhecido".into());
            let cancel = b["isCancel"].as_bool() == Some(true);
            match s("event").as_str() {
                "ringing" if !cancel => {
                    sh.update(id, |d| d.ringing = Some(who.clone()));
                    sh.event(Event::Ringing { who });
                }
                "ringing" | "talking" => sh.update(id, |d| d.ringing = None),
                "missedCall" if !cancel => {
                    sh.update(id, |d| d.ringing = None);
                    sh.event(Event::Missed { who });
                }
                _ => {}
            }
        }
        "kdeconnect.ping" => sh.event(Event::Ping { device: name.to_string() }),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cert_roundtrip() {
        let sk = p256::SecretKey::from_slice(&[7u8; 32]).unwrap();
        let c = make_cert("0123456789abcdef0123456789abcdef", &sk).unwrap();
        let spki = cert_spki(&c).unwrap();
        use p256::pkcs8::EncodePublicKey;
        assert_eq!(spki, sk.public_key().to_public_key_der().unwrap().as_bytes());
        // o rustls aceita o certificado e a chave
        let me = Me {
            id: "x".into(),
            name: "PC".into(),
            cert: CertificateDer::from(c),
            key: {
                use p256::pkcs8::EncodePrivateKey;
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(sk.to_pkcs8_der().unwrap().as_bytes().to_vec()))
            },
            spki,
            tcp_port: 1716,
        };
        assert!(tls_configs(&me).is_ok());
    }

    #[test]
    fn code_is_symmetric() {
        let a = pair_code(b"aaa", b"bbb", 100);
        assert_eq!(a, pair_code(b"bbb", b"aaa", 100));
        assert_eq!(a.len(), 8);
        assert_ne!(a, pair_code(b"aaa", b"bbb", 101));
    }

    #[test]
    fn names() {
        assert_eq!(clean_device_name("PC-do-Gustavo (casa)"), "PC-do-Gustavo casa");
        assert_eq!(clean_device_name("..."), "Ilhota");
    }

    #[test]
    fn unhex_bad_text() {
        assert_eq!(unhex(&hex(&[0x0a, 0xff])), Some(vec![0x0a, 0xff]));
        // 4 bytes, mas o 2 cai no meio do "ã": antes entrava em pânico
        assert_eq!(unhex("aãb"), None);
        assert_eq!(unhex("abc"), None);
    }

    /// Duas pontas locais: uma como servidor TLS, outra como cliente.
    #[test]
    fn tls_handshake_loopback() {
        let mk = |seed: u8, id: &str| {
            use p256::pkcs8::EncodePrivateKey;
            let sk = p256::SecretKey::from_slice(&[seed; 32]).unwrap();
            let c = make_cert(id, &sk).unwrap();
            Me { id: id.into(), name: id.into(), spki: cert_spki(&c).unwrap(), cert: CertificateDer::from(c), key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(sk.to_pkcs8_der().unwrap().as_bytes().to_vec())), tcp_port: 0 }
        };
        let a = mk(3, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        let b = mk(5, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
        let ta = tls_configs(&a).unwrap();
        let tb = tls_configs(&b).unwrap();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let t = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut st = Stream::S(rustls::StreamOwned::new(rustls::ServerConnection::new(ta.server.clone()).unwrap(), s));
            st.handshake().unwrap();
            st.write_all(b"oi\n").unwrap();
            st.flush().unwrap();
            st.peer_cert().unwrap()
        });
        let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut st = Stream::C(rustls::StreamOwned::new(rustls::ClientConnection::new(tb.client.clone(), ServerName::try_from("kdeconnect").unwrap()).unwrap(), s));
        st.handshake().unwrap();
        let mut buf = Vec::new();
        let line = read_line(&mut st, &mut buf, Duration::from_secs(5)).unwrap();
        assert_eq!(line, b"oi");
        let server_saw = t.join().unwrap();
        assert_eq!(cert_spki(&server_saw).unwrap(), b.spki);
        assert_eq!(cert_spki(&st.peer_cert().unwrap()).unwrap(), a.spki);
    }

    /// Um "celular" de mentira conversa com o serviço de verdade em 127.0.0.1:
    /// identidade, TLS, pedido de pareamento com código, aceite, bateria e
    /// notificação.
    #[test]
    fn fake_phone_end_to_end() {
        use std::collections::HashMap;
        let mem: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
        let (m1, m2, m3, m4) = (mem.clone(), mem.clone(), mem.clone(), mem.clone());
        let store = Storage {
            load: Box::new(move |k| m1.lock().unwrap().get(k).cloned()),
            save: Box::new(move |k, v| {
                m2.lock().unwrap().insert(k.into(), v.into());
            }),
            load_secret: Box::new(move |k| m3.lock().unwrap().get(k).cloned()),
            save_secret: Box::new(move |k, v| {
                m4.lock().unwrap().insert(k.into(), v.into());
            }),
        };
        let svc = start_on([127, 0, 0, 1], false, "PC de teste", store, Box::new(|| {})).unwrap();
        let port = svc.port;
        assert!(port > 0);
        // o celular: certificado próprio, abre TCP, manda identidade, vira servidor TLS
        let sk = p256::SecretKey::from_slice(&[9u8; 32]).unwrap();
        let pid = "cccccccccccccccccccccccccccccccc";
        let cert = make_cert(pid, &sk).unwrap();
        use p256::pkcs8::EncodePrivateKey;
        let phone_me = Me { id: pid.into(), name: "Celular".into(), spki: cert_spki(&cert).unwrap(), cert: CertificateDer::from(cert.clone()), key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(sk.to_pkcs8_der().unwrap().as_bytes().to_vec())), tcp_port: 0 };
        let tls = tls_configs(&phone_me).unwrap();
        let mut sock = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let ident = json!({"deviceId": pid, "deviceName": "Pixel", "deviceType": "phone", "protocolVersion": 8, "incomingCapabilities": [], "outgoingCapabilities": [], "tcpPort": 1716});
        sock.write_all(packet("kdeconnect.identity", ident.clone()).as_bytes()).unwrap();
        let mut st = Stream::S(rustls::StreamOwned::new(rustls::ServerConnection::new(tls.server.clone()).unwrap(), sock));
        st.sock().set_read_timeout(Some(Duration::from_secs(5))).ok();
        st.handshake().unwrap();
        st.write_all(packet("kdeconnect.identity", ident).as_bytes()).unwrap();
        let mut buf = Vec::new();
        let their: Value = serde_json::from_slice(&read_line(&mut st, &mut buf, Duration::from_secs(5)).unwrap()).unwrap();
        assert_eq!(their["type"], "kdeconnect.identity");
        assert_eq!(their["body"]["deviceName"], "PC de teste");
        let pc_spki = cert_spki(&st.peer_cert().unwrap()).unwrap();
        // pede para parear
        let ts = crate::gcal::now_unix();
        st.write_all(packet("kdeconnect.pair", json!({"pair": true, "timestamp": ts})).as_bytes()).unwrap();
        let wait = |f: &dyn Fn(&State) -> bool| {
            for _ in 0..50 {
                if f(&svc.state.lock().unwrap()) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            false
        };
        assert!(wait(&|s| s.devices.iter().any(|d| d.pairing.as_ref().is_some_and(|p| p.incoming))));
        let code = svc.state.lock().unwrap().devices[0].pairing.clone().unwrap().code;
        assert_eq!(code, pair_code(&phone_me.spki, &pc_spki, ts), "o código tem que bater dos dois lados");
        svc.send(Cmd::Accept(pid.into()));
        // o PC responde pair:true e pede bateria e notificações
        let mut seen = Vec::new();
        for _ in 0..3 {
            let l = read_line(&mut st, &mut buf, Duration::from_secs(5)).unwrap();
            let v: Value = serde_json::from_slice(&l).unwrap();
            seen.push(v["type"].as_str().unwrap().to_string());
        }
        assert_eq!(seen, ["kdeconnect.pair", "kdeconnect.battery.request", "kdeconnect.notification.request"]);
        assert!(mem.lock().unwrap().get("phone-paired").is_some_and(|v| v.contains(pid)));
        st.write_all(packet("kdeconnect.battery", json!({"currentCharge": 64, "isCharging": true, "thresholdEvent": 0})).as_bytes()).unwrap();
        st.write_all(packet("kdeconnect.notification", json!({"id": "n1", "appName": "WhatsApp", "title": "Ana", "text": "oi!", "ticker": "Ana: oi!", "isClearable": true, "requestReplyId": "rr1"})).as_bytes()).unwrap();
        st.flush().unwrap();
        assert!(wait(&|s| s.devices.first().is_some_and(|d| d.paired && d.battery == Some((64, true)) && d.notifs.len() == 1)));
        let ev = svc.state.lock().unwrap().events.clone();
        assert!(ev.iter().any(|e| matches!(e, Event::Notif { title, .. } if title == "Ana")));
        // responder
        svc.send(Cmd::Reply { device: pid.into(), reply_id: "rr1".into(), text: "já vou".into() });
        let l = read_line(&mut st, &mut buf, Duration::from_secs(5)).unwrap();
        let v: Value = serde_json::from_slice(&l).unwrap();
        assert_eq!(v["type"], "kdeconnect.notification.reply");
        assert_eq!(v["body"]["message"], "já vou");
        // mandar um arquivo: o pedido chega com a porta, o celular busca os bytes
        let f = std::env::temp_dir().join(format!("ilhota-envio-{}.txt", std::process::id()));
        std::fs::write(&f, b"conteudo do arquivo").unwrap();
        svc.send(Cmd::Share { device: pid.into(), path: f.clone() });
        let l = read_line(&mut st, &mut buf, Duration::from_secs(5)).unwrap();
        let v: Value = serde_json::from_slice(&l).unwrap();
        assert_eq!(v["type"], "kdeconnect.share.request");
        assert_eq!(v["body"]["filename"], f.file_name().unwrap().to_string_lossy().as_ref());
        assert_eq!(v["payloadSize"], 19);
        let pport = v["payloadTransferInfo"]["port"].as_u64().unwrap() as u16;
        let ps = TcpStream::connect(("127.0.0.1", pport)).unwrap();
        let mut pst = Stream::C(rustls::StreamOwned::new(rustls::ClientConnection::new(tls.client.clone(), ServerName::try_from("kdeconnect").unwrap()).unwrap(), ps));
        pst.handshake().unwrap();
        let mut got = Vec::new();
        if let Stream::C(c) = &mut pst {
            let _ = c.read_to_end(&mut got);
        }
        assert_eq!(got, b"conteudo do arquivo");
        let _ = std::fs::remove_file(&f);
        drop(st);
        assert!(wait(&|s| s.devices.first().is_some_and(|d| !d.connected)));
    }
}
