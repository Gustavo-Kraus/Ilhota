//! Google Agenda: login OAuth no navegador (loopback + PKCE), token guardado
//! cifrado para a conta do Windows (DPAPI), próximos eventos a cada 10 min.
//!
//! O usuário cria o próprio "ID do cliente OAuth" (app para computador) no
//! Google Cloud e coloca `google_client_id` / `google_client_secret` no config.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows::core::w;
#[cfg(windows)]
use windows::Win32::Security::Cryptography::*;
use crate::platform::WM_APP;

use crate::http;

pub const WM_CAL: u32 = WM_APP + 32;
/// Ver e editar eventos (criar evento / Meet). Quem conectou antes só com leitura
/// precisa conectar de novo uma vez.
const SCOPE: &str = "https://www.googleapis.com/auth/calendar.events";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Event {
    pub id: String,
    pub title: String,
    /// "15:00" ou "dia todo".
    pub time: String,
    /// "" (hoje), "amanhã" ou "qui, 4 dez".
    pub day: String,
    /// Início em segundos Unix (0 para eventos de dia todo).
    pub start: i64,
    /// Fim em segundos Unix (0 para eventos de dia todo).
    pub end: i64,
    /// Já tem link do Google Meet.
    pub meet: bool,
    /// Endereço para entrar na reunião (Meet, Teams, Zoom...). Vazio = sem link.
    pub link: String,
}

/// Link para entrar: Meet do Google, a videochamada da conferência ou um link de
/// Teams/Zoom/Webex no local ou na descrição.
pub fn meeting_link(e: &serde_json::Value) -> String {
    if let Some(l) = e.get("hangoutLink").and_then(|v| v.as_str()) {
        return l.to_string();
    }
    if let Some(eps) = e.pointer("/conferenceData/entryPoints").and_then(|v| v.as_array()) {
        if let Some(u) = eps.iter().find(|p| p.get("entryPointType").and_then(|v| v.as_str()) == Some("video")).and_then(|p| p.get("uri")).and_then(|v| v.as_str()) {
            return u.to_string();
        }
    }
    // domínios: o link de convite é de terceiros, então só o host conta (não o texto da URL)
    const HOSTS: &[&str] = &["teams.microsoft.com", "teams.live.com", "zoom.us", "webex.com", "meet.google.com", "whereby.com", "meet.jit.si"];
    for k in ["location", "description"] {
        let Some(t) = e.get(k).and_then(|v| v.as_str()) else { continue };
        for (i, _) in t.match_indices("https://") {
            let url: String = t[i..].chars().take_while(|c| !c.is_whitespace() && !matches!(c, '"' | '<' | '>' | ')' | ']')).collect();
            let host = url["https://".len()..].split(['/', '?', '#', ':']).next().unwrap_or("").to_lowercase();
            if HOSTS.iter().any(|h| host == *h || host.ends_with(&format!(".{h}"))) {
                return url;
            }
        }
    }
    String::new()
}

#[derive(Clone, Debug, Default)]
pub struct CalState {
    pub configured: bool,
    pub connected: bool,
    pub connecting: bool,
    pub events: Vec<Event>,
    pub error: Option<String>,
    /// Resultado do último "criar evento": Ok((título, link do Meet)) ou Err(motivo).
    /// Ok((título, link do Meet, id do evento)).
    pub created: Option<Result<(String, Option<String>, String), String>>,
    /// Resultado do último editar/apagar: Ok((título, id, apagado)) ou Err(motivo).
    pub edited: Option<Result<(String, String, bool), String>>,
    /// Abrir o link do Meet no navegador quando ficar pronto.
    pub open_link: bool,
}

#[derive(Clone, Debug)]
pub struct NewEvent {
    pub title: String,
    pub start: i64,
    pub end: i64,
    pub meet: bool,
    pub open_link: bool,
    /// Lembrete do próprio Google (notificação no celular), minutos antes. 0 = nenhum.
    pub before: u32,
}

pub enum Cmd {
    Connect,
    Disconnect,
    Refresh,
    Configure(String, String),
    Create(NewEvent),
    /// Muda título, horário, aviso (e põe Meet se pedir) de um evento.
    Update(String, NewEvent),
    Delete(String, String),
}

#[derive(Clone)]
pub struct Calendar {
    tx: Sender<Cmd>,
    pub state: Arc<Mutex<CalState>>,
}

impl Calendar {
    pub fn start(hwnd: isize, client_id: String, client_secret: String) -> Calendar {
        let (tx, rx) = channel::<Cmd>();
        let state = Arc::new(Mutex::new(CalState { configured: !client_id.is_empty(), ..Default::default() }));
        let st = state.clone();
        let raw = hwnd;
        let _ = std::thread::Builder::new().name("calendar".into()).spawn(move || {
            let post = || crate::platform::post(raw, WM_CAL, 0, 0);
            let mut id = client_id;
            let mut secret = client_secret;
            let mut refresh = load_token();
            let mut access: Option<(String, Instant)> = None;
            st.lock().unwrap().connected = refresh.is_some();
            let mut first = true;
            let mut pending: Option<NewEvent> = None;
            let mut edit: Option<(String, Option<NewEvent>, String)> = None;
            loop {
                let cmd = if first {
                    first = false;
                    Ok(Cmd::Refresh)
                } else {
                    rx.recv_timeout(Duration::from_secs(600))
                };
                match cmd {
                    Ok(Cmd::Configure(i, s)) => {
                        // outro Client ID: o login antigo não vale mais (senão a renovação falha sem explicação)
                        if i != id {
                            refresh = None;
                            access = None;
                            let _ = std::fs::remove_file(token_path());
                            let mut g = st.lock().unwrap();
                            g.connected = false;
                            g.events.clear();
                            g.error = None;
                        }
                        id = i;
                        secret = s;
                        st.lock().unwrap().configured = !id.is_empty();
                    }
                    Ok(Cmd::Disconnect) => {
                        refresh = None;
                        access = None;
                        let _ = std::fs::remove_file(token_path());
                        let mut g = st.lock().unwrap();
                        g.connected = false;
                        g.events.clear();
                        g.error = None;
                    }
                    Ok(Cmd::Connect) => {
                        if id.is_empty() {
                            let mut g = st.lock().unwrap();
                            g.error = Some("Falta google_client_id no config".into());
                            g.connecting = false;
                        } else {
                            st.lock().unwrap().connecting = true;
                            post();
                            match login(&id, &secret) {
                                Ok((rt, at, exp)) => {
                                    save_token(&rt);
                                    refresh = Some(rt);
                                    access = Some((at, Instant::now() + Duration::from_secs(exp.saturating_sub(60))));
                                    let mut g = st.lock().unwrap();
                                    g.connected = true;
                                    g.error = None;
                                }
                                Err(e) => st.lock().unwrap().error = Some(e),
                            }
                            st.lock().unwrap().connecting = false;
                        }
                    }
                    Ok(Cmd::Create(ne)) => pending = Some(ne),
                    Ok(Cmd::Update(id, ne)) => edit = Some((id, Some(ne), String::new())),
                    Ok(Cmd::Delete(id, title)) => edit = Some((id, None, title)),
                    Ok(Cmd::Refresh) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                // busca eventos se estiver conectado
                if let Some(rt) = &refresh {
                    if access.as_ref().map_or(true, |(_, until)| Instant::now() >= *until) {
                        match refresh_access(&id, &secret, rt) {
                            Ok((at, exp)) => access = Some((at, Instant::now() + Duration::from_secs(exp.saturating_sub(60)))),
                            Err(e) => {
                                access = None;
                                st.lock().unwrap().error = Some(e);
                            }
                        }
                    }
                    if let Some((eid, ne, title)) = edit.take() {
                        let res = match (&access, ne) {
                            (Some((at, _)), Some(ne)) => update(at, &eid, &ne).map(|_| (ne.title.clone(), eid.clone(), false)),
                            (Some((at, _)), None) => delete(at, &eid).map(|_| (title, eid.clone(), true)),
                            (None, _) => Err("Sem login no Google".into()),
                        };
                        st.lock().unwrap().edited = Some(res);
                    }
                    if let Some(ne) = pending.take() {
                        let res = match &access {
                            Some((at, _)) => create(at, &ne),
                            None => Err("Sem login no Google".into()),
                        };
                        let mut g = st.lock().unwrap();
                        g.created = Some(res);
                        g.open_link = ne.open_link;
                    }
                    if let Some((at, _)) = &access {
                        match events(at) {
                            Ok(ev) => {
                                let mut g = st.lock().unwrap();
                                g.events = ev;
                                g.error = None;
                            }
                            Err(e) => st.lock().unwrap().error = Some(e),
                        }
                    }
                }
                if edit.take().is_some() {
                    st.lock().unwrap().edited = Some(Err("Conecte o Google Agenda primeiro".into()));
                }
                if let Some(_ne) = pending.take() {
                    st.lock().unwrap().created = Some(Err("Conecte o Google Agenda primeiro".into()));
                }
                post();
            }
        });
        Calendar { tx, state }
    }

    pub fn send(&self, c: Cmd) {
        // login já em andamento: outro clique em Conectar não abre um segundo navegador
        if matches!(c, Cmd::Connect) {
            let mut g = self.state.lock().unwrap();
            if g.connecting {
                return;
            }
            g.connecting = true;
        }
        let _ = self.tx.send(c);
    }
}

// ---------- OAuth ----------

/// Bytes aleatórios para verificador PKCE e state: sem RNG, erro (nunca zeros previsíveis).
pub(crate) fn random_bytes(n: usize) -> Result<Vec<u8>, String> {
    let mut b = vec![0u8; n];
    #[cfg(windows)]
    {
        let st = unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        if st.0 != 0 {
            return Err("falha no gerador de números aleatórios".into());
        }
    }
    #[cfg(not(windows))]
    {
        use std::io::Read;
        let mut f = std::fs::File::open("/dev/urandom").map_err(|e| e.to_string())?;
        f.read_exact(&mut b).map_err(|e| e.to_string())?;
    }
    Ok(b)
}

pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(data).into()
}

pub(crate) fn b64url(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        let k = c.len() + 1;
        for i in 0..k {
            s.push(T[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    s
}

/// Abre o navegador no login do Google e espera o retorno em 127.0.0.1.
fn login(id: &str, secret: &str) -> Result<(String, String, u64), String> {
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let verifier = b64url(&random_bytes(32)?);
    let challenge = b64url(&sha256(verifier.as_bytes()));
    let state = b64url(&random_bytes(16)?);
    let url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&code_challenge={}&code_challenge_method=S256&state={}&access_type=offline&prompt=consent",
        http::encode(id),
        http::encode(&redirect),
        http::encode(SCOPE),
        challenge,
        state
    );
    crate::platform::open(&url);

    // espera até 5 min pelo navegador voltar
    listener.set_nonblocking(true).ok();
    let deadline = Instant::now() + Duration::from_secs(300);
    let code = loop {
        if Instant::now() > deadline {
            return Err("Tempo esgotado esperando o login".into());
        }
        match listener.accept() {
            Ok((mut sock, _)) => {
                sock.set_nonblocking(false).ok();
                sock.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut buf = [0u8; 8192];
                let n = sock.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                let query = path.split_once('?').map(|(_, q)| q).unwrap_or("");
                let param = |k: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(a, _)| *a == k).map(|(_, v)| http::decode(v)));
                if param("code").is_none() && param("error").is_none() {
                    let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                    continue; // favicon etc.
                }
                let ok = param("state").as_deref() == Some(state.as_str()) && param("code").is_some();
                let msg = if ok { "Ilhota conectada ao Google Agenda. Pode fechar esta aba." } else { "Não deu certo. Volte para a Ilhota e tente de novo." };
                let html = format!("<!doctype html><meta charset=utf-8><title>Ilhota</title><body style=\"font:16px system-ui;background:#111;color:#eee;display:grid;place-items:center;height:90vh\"><p>{msg}</p>");
                let _ = sock.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", html.len(), html).as_bytes());
                if !ok {
                    return Err(param("error").unwrap_or_else(|| "login cancelado".into()));
                }
                break param("code").unwrap();
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => return Err(e.to_string()),
        }
    };

    let r = http::post_form(
        "https://oauth2.googleapis.com/token",
        &[("code", &code), ("client_id", id), ("client_secret", secret), ("redirect_uri", &redirect), ("grant_type", "authorization_code"), ("code_verifier", &verifier)],
    )?;
    let j = r.json().ok_or("resposta inválida do Google")?;
    if !r.ok() {
        return Err(j.get("error_description").or(j.get("error")).and_then(|v| v.as_str()).unwrap_or("erro no login").to_string());
    }
    let rt = j.get("refresh_token").and_then(|v| v.as_str()).ok_or("o Google não devolveu refresh_token")?.to_string();
    let at = j.get("access_token").and_then(|v| v.as_str()).ok_or("sem access_token")?.to_string();
    let exp = j.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(3600);
    Ok((rt, at, exp))
}

fn refresh_access(id: &str, secret: &str, refresh: &str) -> Result<(String, u64), String> {
    let r = http::post_form("https://oauth2.googleapis.com/token", &[("client_id", id), ("client_secret", secret), ("refresh_token", refresh), ("grant_type", "refresh_token")])?;
    let j = r.json().ok_or("resposta inválida do Google")?;
    if !r.ok() {
        let e = j.get("error").and_then(|v| v.as_str()).unwrap_or("erro");
        return Err(if e == "invalid_grant" { "Login expirou: conecte de novo pelo menu da bandeja".into() } else { e.to_string() });
    }
    Ok((j.get("access_token").and_then(|v| v.as_str()).ok_or("sem access_token")?.to_string(), j.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(3600)))
}

/// Erros comuns do Google em português curto.
fn friendly(msg: &str) -> String {
    if msg.contains("has not been used") || msg.contains("is disabled") {
        "Ative a Google Calendar API no Google Cloud".into()
    } else if msg.contains("insufficient") || msg.contains("Insufficient") {
        "Reconecte a agenda (Desconectar → Conectar) para criar eventos".into()
    } else {
        msg.chars().take(80).collect()
    }
}

/// Muda um evento (PATCH: o resto dele fica como está).
fn update(token: &str, id: &str, ev: &NewEvent) -> Result<(), String> {
    let overrides = if ev.before > 0 { serde_json::json!([{ "method": "popup", "minutes": ev.before }]) } else { serde_json::json!([]) };
    let mut body = serde_json::json!({
        "summary": ev.title,
        "start": { "dateTime": rfc3339_utc(ev.start) },
        "end": { "dateTime": rfc3339_utc(ev.end) },
        "reminders": { "useDefault": false, "overrides": overrides },
    });
    if ev.meet {
        body["conferenceData"] = serde_json::json!({
            "createRequest": { "requestId": b64url(&random_bytes(12)?), "conferenceSolutionKey": { "type": "hangoutsMeet" } }
        });
    }
    let auth = format!("Bearer {token}");
    let url = format!("https://www.googleapis.com/calendar/v3/calendars/primary/events/{}?conferenceDataVersion=1", http::encode(id));
    let r = http::request("PATCH", &url, &[("Authorization", &auth), ("Content-Type", "application/json; charset=utf-8")], body.to_string().as_bytes())?;
    if !r.ok() {
        let j = r.json();
        return Err(friendly(j.as_ref().and_then(|j| j.pointer("/error/message")).and_then(|v| v.as_str()).unwrap_or("não deu para salvar o evento")));
    }
    Ok(())
}

fn delete(token: &str, id: &str) -> Result<(), String> {
    let auth = format!("Bearer {token}");
    let url = format!("https://www.googleapis.com/calendar/v3/calendars/primary/events/{}", http::encode(id));
    let r = http::request("DELETE", &url, &[("Authorization", &auth)], &[])?;
    // 410 = já tinha sido apagado
    if !r.ok() && r.status != 410 {
        let j = r.json();
        return Err(friendly(j.as_ref().and_then(|j| j.pointer("/error/message")).and_then(|v| v.as_str()).unwrap_or("não deu para apagar o evento")));
    }
    Ok(())
}

/// Instante Unix → data e minutos locais (o inverso de `local_date_to_unix`).
pub fn unix_to_local(t: i64) -> (i64, u32, u32, u32) {
    let (y, m, d) = today();
    let offset = days_from_civil(y, m, d) * 86_400 - local_to_unix(0, 0);
    let local = t + offset;
    let (yy, mm, dd) = civil(local.div_euclid(86_400));
    (yy, mm, dd, (local.rem_euclid(86_400) / 60) as u32)
}

/// Cria o evento na agenda principal; com `meet`, pede um link do Google Meet.
fn create(token: &str, ev: &NewEvent) -> Result<(String, Option<String>, String), String> {
    let overrides = if ev.before > 0 { serde_json::json!([{ "method": "popup", "minutes": ev.before }]) } else { serde_json::json!([]) };
    let mut body = serde_json::json!({
        "summary": ev.title,
        "start": { "dateTime": rfc3339_utc(ev.start) },
        "end": { "dateTime": rfc3339_utc(ev.end) },
        "reminders": { "useDefault": false, "overrides": overrides },
    });
    if ev.meet {
        body["conferenceData"] = serde_json::json!({
            "createRequest": { "requestId": b64url(&random_bytes(12)?), "conferenceSolutionKey": { "type": "hangoutsMeet" } }
        });
    }
    let auth = format!("Bearer {token}");
    let r = http::request(
        "POST",
        "https://www.googleapis.com/calendar/v3/calendars/primary/events?conferenceDataVersion=1",
        &[("Authorization", &auth), ("Content-Type", "application/json; charset=utf-8")],
        body.to_string().as_bytes(),
    )?;
    let j = r.json().ok_or("resposta inválida do Google")?;
    if !r.ok() {
        return Err(friendly(j.pointer("/error/message").and_then(|v| v.as_str()).unwrap_or("não deu para criar o evento")));
    }
    // mesmo critério de meeting_link (vídeo, não o telefone da conferência)
    let link = Some(meeting_link(&j)).filter(|s| !s.is_empty());
    let id = j.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    Ok((ev.title.clone(), link, id))
}

/// Dia local (0 = hoje, 1 = amanhã) + minutos desde a meia-noite local → Unix.
pub fn local_to_unix(day_offset: i64, minutes: u32) -> i64 {
    let lt = crate::platform::local_time();
    let wall_now = days_from_civil(lt.wYear as i64, lt.wMonth as u32, lt.wDay as u32) * 86_400 + lt.wHour as i64 * 3600 + lt.wMinute as i64 * 60 + lt.wSecond as i64;
    // fuso local, arredondado a 15 min
    let offset = ((wall_now - now_unix()) as f64 / 900.0).round() as i64 * 900;
    let midnight = days_from_civil(lt.wYear as i64, lt.wMonth as u32, lt.wDay as u32) + day_offset;
    midnight * 86_400 + minutes as i64 * 60 - offset
}

/// Data local de hoje.
pub fn today() -> (i64, u32, u32) {
    let lt = crate::platform::local_time();
    (lt.wYear as i64, lt.wMonth as u32, lt.wDay as u32)
}

/// Data local daqui a `days` dias.
pub fn date_after(days: i64) -> (i64, u32, u32) {
    let (y, m, d) = today();
    civil(days_from_civil(y, m, d) + days)
}

/// Data local + minutos desde a meia-noite → Unix.
pub fn local_date_to_unix(y: i64, m: u32, d: u32, minutes: u32) -> i64 {
    let (ty, tm, td) = today();
    let diff = days_from_civil(y, m, d) - days_from_civil(ty, tm, td);
    local_to_unix(diff, minutes)
}

/// Próximo horário "redondo" (meia hora) a partir de agora: (dia, minutos).
pub fn next_slot() -> (u8, u32) {
    let lt = crate::platform::local_time();
    let m = ((lt.wHour as u32 * 60 + lt.wMinute as u32) / 30 + 1) * 30;
    if m >= 24 * 60 {
        (1, 9 * 60)
    } else {
        (0, m)
    }
}

// ---------- token cifrado (DPAPI) ----------

fn token_path() -> std::path::PathBuf {
    crate::config::dir().join("google.token")
}

fn save_token(t: &str) {
    save_secret("google.token", t);
}

/// Guarda um segredo cifrado para este usuário do Windows (DPAPI) em `config::dir()/file`.
#[cfg(windows)]
pub(crate) fn save_secret(file: &str, t: &str) {
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: t.len() as u32, pbData: t.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        if CryptProtectData(&input, w!("Ilhota"), None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).is_ok() {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(out.pbData as _));
            let _ = std::fs::create_dir_all(crate::config::dir());
            let _ = std::fs::write(crate::config::dir().join(file), bytes);
        }
    }
}

fn load_token() -> Option<String> {
    load_secret("google.token")
}

#[cfg(windows)]
pub(crate) fn load_secret(file: &str) -> Option<String> {
    let data = std::fs::read(crate::config::dir().join(file)).ok()?;
    unsafe {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(&input, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut out).ok()?;
        let s = String::from_utf8_lossy(std::slice::from_raw_parts(out.pbData, out.cbData as usize)).to_string();
        let _ = windows::Win32::Foundation::LocalFree(windows::Win32::Foundation::HLOCAL(out.pbData as _));
        Some(s)
    }
}

/// Linux: arquivo só do usuário (0600). (Próximo passo: guardar na carteira do KDE.)
#[cfg(not(windows))]
pub(crate) fn save_secret(file: &str, t: &str) {
    use std::os::unix::fs::OpenOptionsExt;
    use std::io::Write;
    let _ = std::fs::create_dir_all(crate::config::dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(crate::config::dir().join(file)) {
        let _ = f.write_all(t.as_bytes());
    }
}

#[cfg(not(windows))]
pub(crate) fn load_secret(file: &str) -> Option<String> {
    std::fs::read_to_string(crate::config::dir().join(file)).ok()
}

// ---------- datas ----------

pub fn now_unix() -> i64 {
    (crate::platform::filetime_now() - 116_444_736_000_000_000) / 10_000_000
}

/// Dias desde 1970-01-01 → (ano, mês, dia). (Howard Hinnant, "civil_from_days")
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn rfc3339_utc(unix: i64) -> String {
    let (y, m, d) = civil(unix.div_euclid(86_400));
    let s = unix.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, (s / 60) % 60, s % 60)
}

/// "2026-12-02T15:00:00-03:00" → segundos Unix.
fn parse_rfc3339(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19)?);
    let mut t = days_from_civil(y, mo as u32, d as u32) * 86_400 + h * 3600 + mi * 60 + se;
    let tz = s[19..].trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    if let Some(sign) = tz.chars().next().filter(|c| *c == '+' || *c == '-') {
        let oh: i64 = tz.get(1..3)?.parse().ok()?;
        let om: i64 = tz.get(4..6).and_then(|x| x.parse().ok()).unwrap_or(0);
        let off = oh * 3600 + om * 60;
        t -= if sign == '+' { off } else { -off };
    }
    Some(t)
}

const WEEKDAYS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
const MONTHS: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];

fn day_label(date: &str) -> String {
    let lt = crate::platform::local_time();
    let today = days_from_civil(lt.wYear as i64, lt.wMonth as u32, lt.wDay as u32);
    let n = |a: usize, b: usize| date.get(a..b).and_then(|x| x.parse::<i64>().ok());
    let (Some(y), Some(m), Some(d)) = (n(0, 4), n(5, 7), n(8, 10)) else { return String::new() };
    let day = days_from_civil(y, m as u32, d as u32);
    match day - today {
        0 => String::new(),
        1 => "amanhã".into(),
        _ => format!("{}, {} {}", WEEKDAYS[(day + 4).rem_euclid(7) as usize], d, MONTHS[(m as usize + 11) % 12]),
    }
}

fn events(token: &str) -> Result<Vec<Event>, String> {
    let now = now_unix();
    let url = format!(
        "https://www.googleapis.com/calendar/v3/calendars/primary/events?timeMin={}&timeMax={}&singleEvents=true&orderBy=startTime&maxResults=8",
        http::encode(&rfc3339_utc(now - 3600)),
        http::encode(&rfc3339_utc(now + 3 * 86_400))
    );
    let auth = format!("Bearer {token}");
    let r = http::get(&url, &[("Authorization", &auth)])?;
    let j = r.json().ok_or("resposta inválida")?;
    if !r.ok() {
        let msg = j.pointer("/error/message").and_then(|v| v.as_str()).unwrap_or("erro ao ler a agenda");
        return Err(friendly(msg));
    }
    let mut out = Vec::new();
    for e in j.get("items").and_then(|v| v.as_array()).into_iter().flatten() {
        if e.get("status").and_then(|v| v.as_str()) == Some("cancelled") {
            continue;
        }
        let title = e.get("summary").and_then(|v| v.as_str()).unwrap_or("(sem título)").to_string();
        let id = e.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let start = e.get("start");
        if let Some(dt) = start.and_then(|s| s.get("dateTime")).and_then(|v| v.as_str()) {
            let unix = parse_rfc3339(dt).unwrap_or(0);
            // terminou? pula
            let end = e.pointer("/end/dateTime").and_then(|v| v.as_str()).and_then(parse_rfc3339).unwrap_or(unix);
            if end < now {
                continue;
            }
            // só o Google Meet: Zoom, Teams e complementos também trazem conferenceData
            let meet = e.get("hangoutLink").is_some() || e.pointer("/conferenceData/conferenceSolution/key/type").and_then(|v| v.as_str()) == Some("hangoutsMeet");
            let link = meeting_link(e);
            out.push(Event { id, title, time: dt.get(11..16).unwrap_or("").to_string(), day: day_label(dt), start: unix, end, meet, link });
        } else if let Some(d) = start.and_then(|s| s.get("date")).and_then(|v| v.as_str()) {
            out.push(Event { id, title, time: "dia todo".into(), day: day_label(d), start: 0, end: 0, meet: false, link: String::new() });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn meeting_links() {
        let j = |v: &str| serde_json::from_str::<serde_json::Value>(v).unwrap();
        assert_eq!(super::meeting_link(&j(r#"{"hangoutLink":"https://meet.google.com/abc-defg-hij"}"#)), "https://meet.google.com/abc-defg-hij");
        assert_eq!(super::meeting_link(&j(r#"{"conferenceData":{"entryPoints":[{"entryPointType":"phone","uri":"tel:+55"},{"entryPointType":"video","uri":"https://zoom.us/j/123"}]}}"#)), "https://zoom.us/j/123");
        // o nome do serviço no caminho ou no subdomínio falso não conta
        assert_eq!(super::meeting_link(&j(r#"{"description":"Entrar: https://phish.example/meet.google.com/x"}"#)), "");
        assert_eq!(super::meeting_link(&j(r#"{"location":"https://evil-zoom.us/j/1"}"#)), "");
        assert_eq!(super::meeting_link(&j(r#"{"location":"https://meet.google.com/abc-defg-hij"}"#)), "https://meet.google.com/abc-defg-hij");
        assert_eq!(super::meeting_link(&j(r#"{"description":"Entre: <a href=\"https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=y\">aqui</a>"}"#)), "https://teams.microsoft.com/l/meetup-join/19%3ameeting_x/0?context=y");
        assert_eq!(super::meeting_link(&j(r#"{"location":"Sala 3","description":"veja https://example.com/x"}"#)), "");
    }

    use super::*;

    #[test]
    fn local_round_trip() {
        let (y, m, d) = date_after(3);
        let t = local_date_to_unix(y, m, d, 14 * 60 + 30);
        assert_eq!(unix_to_local(t), (y, m, d, 14 * 60 + 30));
        let t0 = local_date_to_unix(y, m, d, 0);
        assert_eq!(unix_to_local(t0), (y, m, d, 0));
    }

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2026, 12, 2), 20_789);
        assert_eq!(rfc3339_utc(1_796_217_600), "2026-12-02T13:20:00Z");
        assert_eq!(parse_rfc3339("2026-12-02T10:20:00-03:00"), Some(1_796_217_600));
        assert_eq!(parse_rfc3339("2026-12-02T13:20:00Z"), Some(1_796_217_600));
        assert_eq!(parse_rfc3339("2026-12-02T13:20:00.000Z"), Some(1_796_217_600));
    }

    #[test]
    fn local_time_roundtrip() {
        let lt = crate::platform::local_time();
        let mins = lt.wHour as u32 * 60 + lt.wMinute as u32;
        let t = local_to_unix(0, mins);
        let now = now_unix();
        // mesmo minuto local de agora → no máximo 60 s de diferença
        assert!((now - t).abs() <= 60, "diferença de {} s", now - t);
        assert_eq!(local_to_unix(1, mins) - t, 86_400);
    }

    #[test]
    fn base64url() {
        assert_eq!(b64url(b"hello"), "aGVsbG8");
        assert_eq!(b64url(&sha256(b"abc"))[..10], "ungWv48Bz-"[..]);
    }
}

/// `ilhota --calendar-test`: mostra o que o Google responde (sem imprimir títulos).
pub fn debug(id: &str, secret: &str) {
    let Some(rt) = load_token() else {
        println!("sem login salvo");
        return;
    };
    let at = match refresh_access(id, secret, &rt) {
        Ok((at, _)) => {
            println!("token: renovado ok");
            at
        }
        Err(e) => {
            println!("token: erro ao renovar: {e}");
            return;
        }
    };
    let auth = format!("Bearer {at}");
    let now = now_unix();
    let url = format!(
        "https://www.googleapis.com/calendar/v3/calendars/primary/events?timeMin={}&timeMax={}&singleEvents=true&orderBy=startTime&maxResults=8",
        http::encode(&rfc3339_utc(now - 3600)),
        http::encode(&rfc3339_utc(now + 3 * 86_400))
    );
    match http::get(&url, &[("Authorization", &auth)]) {
        Ok(r) => {
            println!("eventos: HTTP {}", r.status);
            let j = r.json();
            if !r.ok() {
                println!("erro: {}", j.as_ref().and_then(|j| j.pointer("/error/message")).and_then(|v| v.as_str()).unwrap_or("?"));
            } else {
                let n = j.as_ref().and_then(|j| j.get("items")).and_then(|v| v.as_array()).map(|a| a.len()).unwrap_or(0);
                println!("itens nos próximos 3 dias: {n}");
                println!("fuso da agenda: {}", j.as_ref().and_then(|j| j.get("timeZone")).and_then(|v| v.as_str()).unwrap_or("?"));
            }
        }
        Err(e) => println!("eventos: falha de rede: {e}"),
    }
    match events(&at) {
        Ok(ev) => println!("a Ilhota montou {} evento(s)", ev.len()),
        Err(e) => println!("a Ilhota deu erro: {e}"),
    }
}
