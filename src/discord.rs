//! Discord: quem está na call com você, quem está falando, e os botões de
//! mutar/ensurdecer. Conversa com o app do Discord aberto no PC pelo RPC local
//! (pipe `discord-ipc-N`), sem passar pela internet — só a troca do código de
//! autorização pelo token vai para discord.com, uma vez.
//!
//! O Discord só libera a voz por RPC para apps que você criou: precisa de um
//! app em discord.com/developers (Client ID + Client Secret, e o redirect
//! `http://127.0.0.1` em OAuth2).

use serde_json::Value;

use crate::platform::WM_APP;

pub const WM_DISCORD: u32 = WM_APP + 74;

/// Onde criar o app.
pub const PORTAL: &str = "https://discord.com/developers/applications";
/// Redirect que o app precisa ter cadastrado em OAuth2.
pub const REDIRECT: &str = "http://127.0.0.1";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub speaking: bool,
    /// Mutado (por ele mesmo ou pelo servidor).
    pub muted: bool,
    pub deaf: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// Falta o Client ID / Secret.
    #[default]
    Setup,
    /// O app do Discord não está aberto.
    NoDiscord,
    /// Conectado ao app, falta autorizar a Ilhota.
    NeedAuth,
    /// Esperando você aprovar a janelinha no Discord.
    Authorizing,
    Ready,
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub phase: Phase,
    /// Meu id e nome.
    pub me: String,
    pub user: String,
    pub channel_id: Option<String>,
    /// Nome da call (vazio = chamada privada).
    pub channel: String,
    pub guild: String,
    pub members: Vec<Member>,
    pub mute: bool,
    pub deaf: bool,
    pub error: Option<String>,
}

impl State {
    pub fn in_call(&self) -> bool {
        self.phase == Phase::Ready && self.channel_id.is_some()
    }

    pub fn speaking(&self) -> usize {
        self.members.iter().filter(|m| m.speaking).count()
    }
}

/// Um membro a partir de um `voice_state` do Discord (lista da call ou evento).
pub fn member_of(v: &Value) -> Option<Member> {
    let user = v.get("user")?;
    let id = user.get("id")?.as_str()?.to_string();
    let s = |o: Option<&Value>| o.and_then(|x| x.as_str()).filter(|x| !x.trim().is_empty()).map(|x| x.to_string());
    let name = s(v.get("nick")).or_else(|| s(user.get("global_name"))).or_else(|| s(user.get("username"))).unwrap_or_else(|| "?".into());
    let vs = v.get("voice_state");
    let flag = |k: &str| vs.and_then(|x| x.get(k)).and_then(|x| x.as_bool()).unwrap_or(false);
    let muted = flag("mute") || flag("self_mute") || flag("suppress") || v.get("mute").and_then(|x| x.as_bool()).unwrap_or(false);
    let deaf = flag("deaf") || flag("self_deaf");
    Some(Member { id, name, speaking: false, muted, deaf })
}

/// Coloca/atualiza o membro mantendo quem está falando.
pub fn upsert(list: &mut Vec<Member>, mut m: Member) {
    match list.iter_mut().find(|x| x.id == m.id) {
        Some(old) => {
            m.speaking = old.speaking;
            *old = m;
        }
        None => list.push(m),
    }
}

/// Aplica um evento (DISPATCH) no estado. Devolve true se mudou algo.
pub fn apply(st: &mut State, evt: &str, data: &Value) -> bool {
    match evt {
        "VOICE_SETTINGS_UPDATE" => {
            let mute = data.get("mute").and_then(|v| v.as_bool()).unwrap_or(st.mute);
            let deaf = data.get("deaf").and_then(|v| v.as_bool()).unwrap_or(st.deaf);
            let changed = (mute, deaf) != (st.mute, st.deaf);
            st.mute = mute;
            st.deaf = deaf;
            changed
        }
        "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE" => match member_of(data) {
            Some(m) => {
                upsert(&mut st.members, m);
                true
            }
            None => false,
        },
        "VOICE_STATE_DELETE" => {
            let Some(id) = data.pointer("/user/id").and_then(|v| v.as_str()) else { return false };
            let n = st.members.len();
            st.members.retain(|m| m.id != id);
            n != st.members.len()
        }
        "SPEAKING_START" | "SPEAKING_STOP" => {
            let on = evt == "SPEAKING_START";
            let Some(id) = data.get("user_id").and_then(|v| v.as_str()) else { return false };
            match st.members.iter_mut().find(|m| m.id == id) {
                Some(m) if m.speaking != on => {
                    m.speaking = on;
                    true
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// Resposta do GET_SELECTED_VOICE_CHANNEL: (id, nome, servidor, membros).
pub fn channel_of(data: &Value) -> Option<(String, String, Option<String>, Vec<Member>)> {
    let id = data.get("id")?.as_str()?.to_string();
    let name = data.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let guild = data.get("guild_id").and_then(|v| v.as_str()).map(|s| s.to_string());
    let members = data.get("voice_states").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(member_of).collect()).unwrap_or_default();
    Some((id, name, guild, members))
}

/// Iniciais para o círculo do membro ("Ana Clara" → "AC", "gus" → "G").
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split(|c: char| c.is_whitespace() || c == '_' || c == '.' || c == '-').filter(|w| w.chars().next().is_some_and(|c| c.is_alphabetic())).collect();
    let mut out: String = words.iter().take(2).filter_map(|w| w.chars().next()).flat_map(|c| c.to_uppercase()).collect();
    if out.is_empty() {
        out = name.chars().find(|c| !c.is_whitespace()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
    }
    out
}

/// Cor fixa de cada pessoa (a partir do id).
pub fn hue(id: &str) -> [f32; 4] {
    const COLS: [[f32; 4]; 6] = [[0.35, 0.40, 0.95, 1.0], [0.24, 0.73, 0.55, 1.0], [0.93, 0.55, 0.25, 1.0], [0.86, 0.35, 0.55, 1.0], [0.55, 0.42, 0.90, 1.0], [0.22, 0.64, 0.86, 1.0]];
    let h = id.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    COLS[(h % COLS.len() as u32) as usize]
}

pub use ligacao::*;

mod ligacao {
    use super::*;
    use std::collections::HashMap;
    use std::io::{Read, Write};
    #[cfg(windows)]
    use std::os::windows::io::AsRawHandle;
    use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use serde_json::json;

    const TOKEN_URL: &str = "https://discord.com/api/oauth2/token";
    const TOKEN_FILE: &str = "discord.token";
    const SCOPES: [&str; 4] = ["rpc", "rpc.voice.read", "rpc.voice.write", "identify"];

    pub enum Cmd {
        /// Clique em "Conectar": pede autorização no Discord.
        Connect,
        /// Esquece o token (desconectar a conta).
        Forget,
        ToggleMute,
        ToggleDeaf,
        /// Config mudou: (client id, secret).
        Config(String, String),
    }

    pub struct Handle {
        tx: Sender<Cmd>,
        pub state: Arc<Mutex<State>>,
    }

    impl Handle {
        pub fn start(hwnd: isize, id: &str, secret: &str) -> Handle {
            let (tx, rx) = channel();
            let state = Arc::new(Mutex::new(State::default()));
            let st = state.clone();
            let (id, secret) = (id.trim().to_string(), secret.trim().to_string());
            std::thread::spawn(move || {
                let mut w = Worker { hwnd, st, id, secret, pipe: None, nonce: 0, pending: HashMap::new(), sub: None, retry_at: Instant::now(), refreshed: false };
                loop {
                    let wait = if w.pipe.is_some() { 120 } else { 1000 };
                    match rx.recv_timeout(Duration::from_millis(wait)) {
                        Ok(c) => w.command(c),
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                    w.pump();
                }
            });
            Handle { tx, state }
        }

        pub fn send(&self, c: Cmd) {
            let _ = self.tx.send(c);
        }

        pub fn snapshot(&self) -> State {
            self.state.lock().map(|s| s.clone()).unwrap_or_default()
        }
    }

    /// Pipe com nome no Windows, socket Unix no Linux.
    struct Pipe {
        #[cfg(windows)]
        f: std::fs::File,
        #[cfg(not(windows))]
        f: std::os::unix::net::UnixStream,
    }

    impl Pipe {
        #[cfg(windows)]
        fn open() -> Option<Pipe> {
            (0..10).find_map(|i| std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{i}")).ok()).map(|f| Pipe { f })
        }

        #[cfg(not(windows))]
        fn open() -> Option<Pipe> {
            let dir = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
            // direto, Flatpak e Snap
            let f = ["", "app/com.discordapp.Discord", "snap.discord"].iter().flat_map(|s| { let dir = &dir; (0..10).map(move |i| dir.join(s).join(format!("discord-ipc-{i}"))) }).find_map(|p| std::os::unix::net::UnixStream::connect(p).ok())?;
            f.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
            Some(Pipe { f })
        }

        fn send(&mut self, op: u32, v: &Value) -> std::io::Result<()> {
            let body = v.to_string();
            let mut buf = Vec::with_capacity(8 + body.len());
            buf.extend_from_slice(&op.to_le_bytes());
            buf.extend_from_slice(&(body.len() as u32).to_le_bytes());
            buf.extend_from_slice(body.as_bytes());
            self.f.write_all(&buf)
        }

        /// Bytes esperando (sem bloquear); os primeiros 8 vêm em `head`, sem consumir.
        #[cfg(windows)]
        fn espia(&self, head: &mut [u8; 8]) -> std::io::Result<usize> {
            let mut n = 0u32;
            unsafe { windows::Win32::System::Pipes::PeekNamedPipe(windows::Win32::Foundation::HANDLE(self.f.as_raw_handle() as _), Some(head.as_mut_ptr().cast()), 8, None, Some(&mut n), None) }.map_err(|e| std::io::Error::other(e.to_string()))?;
            Ok(n as usize)
        }

        #[cfg(not(windows))]
        fn espia(&self, head: &mut [u8; 8]) -> std::io::Result<usize> {
            use std::os::fd::AsRawFd;
            let fd = self.f.as_raw_fd();
            let mut n: libc::c_int = 0;
            unsafe {
                let r = libc::recv(fd, head.as_mut_ptr().cast(), 8, libc::MSG_PEEK | libc::MSG_DONTWAIT);
                if r == 0 {
                    return Err(std::io::ErrorKind::UnexpectedEof.into()); // o Discord fechou
                }
                if r < 0 {
                    let e = std::io::Error::last_os_error();
                    return if e.kind() == std::io::ErrorKind::WouldBlock { Ok(0) } else { Err(e) };
                }
                if libc::ioctl(fd, libc::FIONREAD, &mut n) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(n as usize)
        }

        /// Próximo quadro, se já chegou.
        fn recv(&mut self) -> std::io::Result<Option<(u32, Value)>> {
            // espia o cabeçalho sem consumir: o quadro só é lido inteiro, senão a thread trava
            let mut head = [0u8; 8];
            let tem = self.espia(&mut head)?;
            if tem < 8 {
                return Ok(None);
            }
            let op = u32::from_le_bytes(head[..4].try_into().unwrap());
            let len = u32::from_le_bytes(head[4..].try_into().unwrap()) as usize;
            if len > 4 << 20 {
                return Err(std::io::Error::other("quadro grande demais"));
            }
            if tem < 8 + len {
                return Ok(None);
            }
            self.f.read_exact(&mut head)?;
            let mut body = vec![0u8; len];
            self.f.read_exact(&mut body)?;
            Ok(Some((op, serde_json::from_slice(&body).unwrap_or(Value::Null))))
        }
    }

    #[derive(Clone)]
    enum Req {
        Authorize,
        Authenticate,
        Selected,
        Settings,
        Guild,
        /// SET_VOICE_SETTINGS (mudo/ensurdecer): se o Discord recusar, relê o estado
        Toggle,
        Other,
    }

    #[derive(serde::Serialize, serde::Deserialize)]
    struct Token {
        access: String,
        refresh: String,
    }

    struct Worker {
        hwnd: isize,
        st: Arc<Mutex<State>>,
        id: String,
        secret: String,
        pipe: Option<Pipe>,
        nonce: u64,
        pending: HashMap<String, Req>,
        /// Call cujos eventos estamos assinando.
        sub: Option<String>,
        retry_at: Instant,
        /// Já tentou renovar o token nesta conexão.
        refreshed: bool,
    }

    impl Worker {
        fn changed(&self) {
            if self.hwnd != 0 {
                crate::platform::post(self.hwnd, WM_DISCORD, 0, 0);
            }
        }

        fn set(&self, f: impl FnOnce(&mut State)) {
            if let Ok(mut s) = self.st.lock() {
                f(&mut s);
            }
            self.changed();
        }

        fn get<T>(&self, f: impl FnOnce(&State) -> T) -> T {
            f(&self.st.lock().unwrap())
        }

        fn command(&mut self, c: Cmd) {
            match c {
                Cmd::Config(id, secret) => {
                    let (id, secret) = (id.trim().to_string(), secret.trim().to_string());
                    if id != self.id || secret != self.secret {
                        if id != self.id {
                            forget_token();
                        }
                        self.id = id;
                        self.secret = secret;
                        self.drop_pipe();
                        self.retry_at = Instant::now();
                        self.set(|s| *s = State::default());
                    }
                }
                Cmd::Connect => {
                    if self.pipe.is_some() {
                        self.authorize();
                    } else {
                        self.retry_at = Instant::now();
                    }
                }
                Cmd::Forget => {
                    forget_token();
                    self.drop_pipe();
                    self.retry_at = Instant::now();
                    self.set(|s| *s = State::default());
                }
                Cmd::ToggleMute | Cmd::ToggleDeaf => {
                    if self.get(|s| s.phase) != Phase::Ready {
                        return;
                    }
                    let (k, v) = if matches!(c, Cmd::ToggleMute) { ("mute", !self.get(|s| s.mute)) } else { ("deaf", !self.get(|s| s.deaf)) };
                    self.request("SET_VOICE_SETTINGS", json!({ k: v }), Req::Toggle);
                    // otimista: o evento do Discord confirma logo depois
                    self.set(|s| if k == "mute" { s.mute = v } else { s.deaf = v });
                }
            }
        }

        fn drop_pipe(&mut self) {
            self.pipe = None;
            self.pending.clear();
            self.sub = None;
        }

        /// Conecta se precisar e processa tudo o que chegou.
        fn pump(&mut self) {
            if self.id.is_empty() || self.secret.is_empty() {
                if self.pipe.is_some() || self.get(|s| s.phase) != Phase::Setup {
                    self.drop_pipe();
                    self.set(|s| *s = State::default());
                }
                return;
            }
            if self.pipe.is_none() {
                if Instant::now() < self.retry_at {
                    return;
                }
                match Pipe::open() {
                    Some(mut p) => {
                        self.refreshed = false;
                        if p.send(0, &json!({"v": 1, "client_id": self.id})).is_ok() {
                            self.pipe = Some(p);
                        } else {
                            self.retry_at = Instant::now() + Duration::from_secs(15);
                        }
                    }
                    None => {
                        self.retry_at = Instant::now() + Duration::from_secs(15);
                        if self.get(|s| s.phase) != Phase::NoDiscord {
                            self.set(|s| {
                                *s = State { phase: Phase::NoDiscord, error: s.error.clone(), ..State::default() };
                            });
                        }
                    }
                }
                return;
            }
            loop {
                let got = match self.pipe.as_mut() {
                    Some(p) => p.recv(),
                    None => return,
                };
                match got {
                    Ok(Some((op, v))) => self.frame(op, v),
                    Ok(None) => return,
                    Err(_) => {
                        // Discord fechou
                        self.drop_pipe();
                        self.retry_at = Instant::now() + Duration::from_secs(3);
                        self.set(|s| *s = State { phase: Phase::NoDiscord, ..State::default() });
                        return;
                    }
                }
            }
        }

        fn send_raw(&mut self, op: u32, v: Value) {
            if let Some(p) = self.pipe.as_mut() {
                if p.send(op, &v).is_err() {
                    self.drop_pipe();
                    self.retry_at = Instant::now() + Duration::from_secs(3);
                }
            }
        }

        fn request(&mut self, cmd: &str, args: Value, req: Req) {
            self.nonce += 1;
            let nonce = format!("ilhota-{}", self.nonce);
            self.pending.insert(nonce.clone(), req);
            self.send_raw(1, json!({"cmd": cmd, "args": args, "nonce": nonce}));
        }

        fn subscribe(&mut self, evt: &str, args: Value, on: bool) {
            self.nonce += 1;
            let nonce = format!("ilhota-{}", self.nonce);
            self.pending.insert(nonce.clone(), Req::Other);
            self.send_raw(1, json!({"cmd": if on { "SUBSCRIBE" } else { "UNSUBSCRIBE" }, "evt": evt, "args": args, "nonce": nonce}));
        }

        fn frame(&mut self, op: u32, v: Value) {
            match op {
                2 => {
                    // o Discord recusou a conexão (Client ID errado, por exemplo)
                    let msg = v.get("message").and_then(|m| m.as_str()).unwrap_or("Conexão recusada").to_string();
                    self.drop_pipe();
                    self.retry_at = Instant::now() + Duration::from_secs(60);
                    self.set(|s| *s = State { phase: Phase::NoDiscord, error: Some(format!("Discord: {msg}")), ..State::default() });
                }
                3 => self.send_raw(4, v),
                1 => {
                    let cmd = v.get("cmd").and_then(|c| c.as_str()).unwrap_or("").to_string();
                    let evt = v.get("evt").and_then(|c| c.as_str()).unwrap_or("").to_string();
                    let data = v.get("data").cloned().unwrap_or(Value::Null);
                    if cmd == "DISPATCH" {
                        self.dispatch(&evt, &data);
                        return;
                    }
                    let nonce = v.get("nonce").and_then(|n| n.as_str()).unwrap_or("");
                    let req = self.pending.remove(nonce).unwrap_or(Req::Other);
                    if evt == "ERROR" {
                        self.failed(req, &data);
                    } else {
                        self.answered(req, &data);
                    }
                }
                _ => {}
            }
        }

        fn dispatch(&mut self, evt: &str, data: &Value) {
            match evt {
                "READY" => {
                    let me = data.pointer("/user/id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    let name = data.pointer("/user/global_name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).or_else(|| data.pointer("/user/username").and_then(|v| v.as_str())).unwrap_or("").to_string();
                    self.set(|s| {
                        s.me = me;
                        s.user = name;
                        s.error = None;
                        s.phase = Phase::NeedAuth;
                    });
                    if let Some(t) = load_token() {
                        self.request("AUTHENTICATE", json!({"access_token": t.access}), Req::Authenticate);
                    }
                }
                "VOICE_CHANNEL_SELECT" => self.request("GET_SELECTED_VOICE_CHANNEL", json!({}), Req::Selected),
                _ => {
                    let mut changed = false;
                    if let Ok(mut s) = self.st.lock() {
                        changed = apply(&mut s, evt, data);
                    }
                    if changed {
                        self.changed();
                    }
                }
            }
        }

        fn authorize(&mut self) {
            self.set(|s| {
                s.phase = Phase::Authorizing;
                s.error = None;
            });
            self.request("AUTHORIZE", json!({"client_id": self.id, "scopes": SCOPES}), Req::Authorize);
        }

        fn ready(&mut self) {
            self.set(|s| {
                s.phase = Phase::Ready;
                s.error = None;
            });
            self.subscribe("VOICE_CHANNEL_SELECT", json!({}), true);
            self.subscribe("VOICE_SETTINGS_UPDATE", json!({}), true);
            self.request("GET_SELECTED_VOICE_CHANNEL", json!({}), Req::Selected);
            self.request("GET_VOICE_SETTINGS", json!({}), Req::Settings);
        }

        fn answered(&mut self, req: Req, data: &Value) {
            match req {
                Req::Authorize => {
                    let code = data.get("code").and_then(|c| c.as_str()).unwrap_or("").to_string();
                    match exchange(&self.id, &self.secret, &[("grant_type", "authorization_code"), ("code", &code)]) {
                        Ok(t) => {
                            save_token(&t);
                            self.request("AUTHENTICATE", json!({"access_token": t.access}), Req::Authenticate);
                        }
                        Err(e) => self.set(|s| {
                            s.phase = Phase::NeedAuth;
                            s.error = Some(e);
                        }),
                    }
                }
                Req::Authenticate => self.ready(),
                Req::Selected => self.selected(data),
                Req::Settings => {
                    if let Ok(mut s) = self.st.lock() {
                        apply(&mut s, "VOICE_SETTINGS_UPDATE", data);
                    }
                    self.changed();
                }
                Req::Guild => {
                    let name = data.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    self.set(|s| s.guild = name);
                }
                Req::Other | Req::Toggle => {}
            }
        }

        fn failed(&mut self, req: Req, data: &Value) {
            let msg = data.get("message").and_then(|v| v.as_str()).unwrap_or("erro").to_string();
            match req {
                Req::Authorize => self.set(|s| {
                    s.phase = Phase::NeedAuth;
                    s.error = Some(if msg.to_lowercase().contains("cancel") || msg.to_lowercase().contains("denied") { "Autorização cancelada no Discord".into() } else { format!("Discord: {msg}") });
                }),
                Req::Authenticate => {
                    // token vencido: renova uma vez; senão, pede para conectar de novo
                    let renovado = (!self.refreshed).then(load_token).flatten().map(|t| exchange(&self.id, &self.secret, &[("grant_type", "refresh_token"), ("refresh_token", &t.refresh)]));
                    self.refreshed = true;
                    match renovado {
                        Some(Ok(t)) => {
                            save_token(&t);
                            self.request("AUTHENTICATE", json!({"access_token": t.access}), Req::Authenticate);
                        }
                        // falha de rede não é token inválido: guarda o login e mostra o erro
                        Some(Err(e)) if e.starts_with("Sem conexão") => self.set(|s| {
                            s.phase = Phase::NeedAuth;
                            s.error = Some(e);
                        }),
                        _ => {
                            forget_token();
                            self.set(|s| s.phase = Phase::NeedAuth);
                        }
                    }
                }
                // o Discord recusou: relê o estado real (a ilha tinha trocado antes)
                Req::Toggle => self.request("GET_VOICE_SETTINGS", json!({}), Req::Settings),
                _ => {}
            }
        }

        fn selected(&mut self, data: &Value) {
            let ch = channel_of(data);
            let new_id = ch.as_ref().map(|c| c.0.clone());
            if self.sub != new_id {
                let evts = ["VOICE_STATE_CREATE", "VOICE_STATE_UPDATE", "VOICE_STATE_DELETE", "SPEAKING_START", "SPEAKING_STOP"];
                if let Some(old) = self.sub.take() {
                    for e in evts {
                        self.subscribe(e, json!({"channel_id": old}), false);
                    }
                }
                if let Some(id) = &new_id {
                    for e in evts {
                        self.subscribe(e, json!({"channel_id": id}), true);
                    }
                }
                self.sub = new_id.clone();
            }
            let guild = ch.as_ref().and_then(|c| c.2.clone());
            self.set(|s| match ch {
                Some((id, name, guild, members)) => {
                    if s.channel_id.as_deref() != Some(&id) {
                        s.guild = String::new();
                    }
                    if guild.is_none() {
                        s.guild = String::new();
                    }
                    s.channel_id = Some(id);
                    s.channel = name;
                    let old = std::mem::take(&mut s.members);
                    s.members = members
                        .into_iter()
                        .map(|mut m| {
                            m.speaking = old.iter().any(|o| o.id == m.id && o.speaking);
                            m
                        })
                        .collect();
                }
                None => {
                    s.channel_id = None;
                    s.channel.clear();
                    s.guild.clear();
                    s.members.clear();
                }
            });
            if let Some(g) = guild {
                self.request("GET_GUILD", json!({"guild_id": g, "timeout": 5}), Req::Guild);
            }
        }
    }

    /// Troca o código (ou o refresh) pelo token em discord.com.
    fn exchange(id: &str, secret: &str, grant: &[(&str, &str)]) -> Result<Token, String> {
        let mut fields: Vec<(&str, &str)> = vec![("client_id", id), ("client_secret", secret)];
        fields.extend_from_slice(grant);
        let with_redirect = grant.iter().any(|(k, v)| *k == "grant_type" && *v == "authorization_code");
        let mut tries: Vec<Vec<(&str, &str)>> = Vec::new();
        if with_redirect {
            let mut f = fields.clone();
            f.push(("redirect_uri", REDIRECT));
            tries.push(f);
        }
        tries.push(fields);
        let mut last = String::new();
        for f in tries {
            let r = crate::http::post_form(TOKEN_URL, &f).map_err(|e| format!("Sem conexão com o Discord ({e})"))?;
            let j = r.json().unwrap_or(Value::Null);
            if let (Some(a), Some(rf)) = (j.get("access_token").and_then(|v| v.as_str()), j.get("refresh_token").and_then(|v| v.as_str())) {
                return Ok(Token { access: a.to_string(), refresh: rf.to_string() });
            }
            let err = j.get("error_description").or_else(|| j.get("error")).and_then(|v| v.as_str()).unwrap_or("").to_string();
            last = if err.contains("client") && r.status == 401 { "Client Secret inválido (veja no portal do Discord)".into() } else if err.is_empty() { format!("Erro {} do Discord", r.status) } else { format!("Discord: {err}") };
        }
        Err(last)
    }

    fn load_token() -> Option<Token> {
        serde_json::from_str(&crate::gcal::load_secret(TOKEN_FILE)?).ok()
    }

    fn save_token(t: &Token) {
        if let Ok(s) = serde_json::to_string(t) {
            crate::gcal::save_secret(TOKEN_FILE, &s);
        }
    }

    fn forget_token() {
        let _ = std::fs::remove_file(crate::config::dir().join(TOKEN_FILE));
    }

    /// `--discord`: mostra o que a Ilhota vê (para testar sem abrir a ilha).
    pub fn debug(id: &str, secret: &str) {
        let h = Handle::start(0, id, secret);
        let mut last = String::new();
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(250));
            let s = h.snapshot();
            let line = format!("{:?} · eu: {} · call: {:?} {} {} · mute {} deaf {} · {:?}{}", s.phase, s.user, s.channel_id, s.channel, s.guild, s.mute, s.deaf, s.members.iter().map(|m| (&m.name, m.speaking, m.muted)).collect::<Vec<_>>(), s.error.map(|e| format!(" · {e}")).unwrap_or_default());
            if line != last {
                println!("{line}");
                last = line;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn voice_events() {
        let data = json!({"id": "c1", "name": "Geral", "guild_id": "g1", "voice_states": [
            {"nick": "Gus", "mute": false, "voice_state": {"mute": false, "deaf": false, "self_mute": true, "self_deaf": false}, "user": {"id": "1", "username": "gus", "global_name": "Gustavo"}},
            {"nick": null, "voice_state": {"self_mute": false, "self_deaf": true}, "user": {"id": "2", "username": "ana_c", "global_name": ""}}
        ]});
        let (id, name, guild, members) = channel_of(&data).unwrap();
        assert_eq!((id.as_str(), name.as_str(), guild.as_deref()), ("c1", "Geral", Some("g1")));
        assert_eq!(members[0].name, "Gus");
        assert!(members[0].muted && !members[0].deaf);
        assert_eq!(members[1].name, "ana_c");
        assert!(members[1].deaf);
        let mut st = State { phase: Phase::Ready, channel_id: Some(id), members, ..Default::default() };
        assert!(st.in_call());
        assert!(apply(&mut st, "SPEAKING_START", &json!({"user_id": "2"})));
        assert!(!apply(&mut st, "SPEAKING_START", &json!({"user_id": "2"})));
        assert_eq!(st.speaking(), 1);
        // atualização não apaga quem está falando
        assert!(apply(&mut st, "VOICE_STATE_UPDATE", &json!({"voice_state": {"self_deaf": false}, "user": {"id": "2", "username": "ana_c"}})));
        assert!(st.members[1].speaking && !st.members[1].deaf);
        assert!(apply(&mut st, "VOICE_STATE_CREATE", &json!({"user": {"id": "3", "username": "bia"}})));
        assert_eq!(st.members.len(), 3);
        assert!(apply(&mut st, "VOICE_STATE_DELETE", &json!({"user": {"id": "1"}})));
        assert_eq!(st.members.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["2", "3"]);
        assert!(apply(&mut st, "VOICE_SETTINGS_UPDATE", &json!({"mute": true, "deaf": false})));
        assert!(st.mute && !st.deaf);
        assert!(channel_of(&Value::Null).is_none());
    }

    #[test]
    fn faces() {
        assert_eq!(initials("Ana Clara"), "AC");
        assert_eq!(initials("gus"), "G");
        assert_eq!(initials("ana_c"), "AC");
        assert_eq!(initials("Rafa_07"), "R");
        assert_eq!(initials("  ✨ "), "✨");
        assert_eq!(hue("123"), hue("123"));
    }
}
