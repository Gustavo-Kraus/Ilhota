//! Spotify pela Web API: curtir a música que está tocando e ver a próxima da fila.
//!
//! Precisa de um app em developer.spotify.com (só o Client ID; o login usa PKCE,
//! sem segredo) com o Redirect URI `http://127.0.0.1:47823/callback`. O token de
//! renovação fica cifrado (DPAPI) em `spotify.token`.

use crate::http;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_SHOWNORMAL, WM_APP};

pub const WM_SPOTIFY: u32 = WM_APP + 65;
pub const REDIRECT: &str = "http://127.0.0.1:47823/callback";
const PORT: u16 = 47823;
const SCOPE: &str = "user-library-read user-library-modify user-read-currently-playing user-read-playback-state user-modify-playback-state";

/// Resultado do "tocar ..." do lançador.
#[derive(Clone, Debug, PartialEq)]
pub enum Played {
    /// Começou a tocar: "música · artista".
    Playing(String),
    /// Achou, mas não deu para tocar pela API: abre no app (uri, música, motivo).
    Open(String, String, String),
    /// Não achou / erro.
    Failed(String),
}
const TOKEN_FILE: &str = "spotify.token";

#[derive(Clone, Default, Debug)]
pub struct State {
    pub configured: bool,
    pub connected: bool,
    /// Música que a API diz estar tocando (para casar com a do Windows).
    pub title: String,
    pub liked: Option<bool>,
    /// Próxima da fila: (título, artista).
    pub next: Option<(String, String)>,
    pub error: Option<String>,
    /// Resposta do último "tocar ...".
    pub played: Option<Played>,
}

pub enum Cmd {
    Connect,
    Disconnect,
    /// Música mudou (ou abriu a aba): pergunta de novo.
    Refresh,
    ToggleLike,
    SetClient(String),
    /// Procura e toca a primeira música.
    Play(String),
}

pub struct Spotify {
    tx: Sender<Cmd>,
    pub state: Arc<Mutex<State>>,
}

impl Spotify {
    pub fn start(hwnd: HWND, client_id: String) -> Spotify {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State { configured: !client_id.trim().is_empty(), connected: crate::gcal::load_secret(TOKEN_FILE).is_some(), ..Default::default() }));
        let st = state.clone();
        let raw = hwnd.0 as isize;
        let _ = std::thread::Builder::new().name("spotify".into()).spawn(move || run(rx, st, raw, client_id));
        Spotify { tx, state }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

struct Ctx {
    id: String,
    refresh: Option<String>,
    access: Option<(String, Instant)>,
    track: Option<String>,
}

fn run(rx: Receiver<Cmd>, state: Arc<Mutex<State>>, hwnd: isize, id: String) {
    let post = || unsafe {
        let _ = PostMessageW(HWND(hwnd as _), WM_SPOTIFY, WPARAM(0), LPARAM(0));
    };
    let mut ctx = Ctx { id: id.trim().to_string(), refresh: crate::gcal::load_secret(TOKEN_FILE), access: None, track: None };
    while let Ok(cmd) = rx.recv() {
        // várias trocas de música seguidas: só a última importa
        let mut cmds = vec![cmd];
        while let Ok(c) = rx.try_recv() {
            cmds.push(c);
        }
        let mut refresh = false;
        for c in cmds {
            match c {
                Cmd::SetClient(new) => {
                    ctx.id = new.trim().to_string();
                    state.lock().unwrap().configured = !ctx.id.is_empty();
                }
                Cmd::Connect => {
                    if ctx.id.is_empty() {
                        state.lock().unwrap().error = Some("Coloque o Client ID do Spotify nas configurações".into());
                        continue;
                    }
                    match login(&ctx.id) {
                        Ok((rt, at, exp)) => {
                            crate::gcal::save_secret(TOKEN_FILE, &rt);
                            ctx.refresh = Some(rt);
                            ctx.access = Some((at, Instant::now() + Duration::from_secs(exp.saturating_sub(60))));
                            let mut s = state.lock().unwrap();
                            s.connected = true;
                            s.error = None;
                            refresh = true;
                        }
                        Err(e) => state.lock().unwrap().error = Some(e),
                    }
                }
                Cmd::Disconnect => {
                    let _ = std::fs::remove_file(crate::config::dir().join(TOKEN_FILE));
                    ctx.refresh = None;
                    ctx.access = None;
                    *state.lock().unwrap() = State { configured: !ctx.id.is_empty(), ..Default::default() };
                }
                Cmd::Refresh => refresh = true,
                Cmd::Play(q) => {
                    let res = match token(&mut ctx, &state) {
                        Ok(tok) => play(&tok, &q),
                        Err(e) => Played::Failed(e),
                    };
                    state.lock().unwrap().played = Some(res);
                    refresh = true;
                }
                Cmd::ToggleLike => {
                    let liked = state.lock().unwrap().liked;
                    if let (Some(track), Some(l)) = (ctx.track.clone(), liked) {
                        match token(&mut ctx, &state) {
                            Ok(tok) => {
                                let url = format!("https://api.spotify.com/v1/me/tracks?ids={track}");
                                let auth = format!("Bearer {tok}");
                                let r = http::request(if l { "DELETE" } else { "PUT" }, &url, &[("Authorization", &auth), ("Content-Length", "0")], &[]);
                                match r {
                                    Ok(r) if r.ok() => state.lock().unwrap().liked = Some(!l),
                                    Ok(r) => state.lock().unwrap().error = Some(api_error(&r)),
                                    Err(e) => state.lock().unwrap().error = Some(e),
                                }
                            }
                            Err(e) => state.lock().unwrap().error = Some(e),
                        }
                    }
                }
            }
        }
        // sem login salvo não há o que atualizar (e não é erro)
        if refresh && ctx.refresh.is_some() {
            match token(&mut ctx, &state) {
                Ok(tok) => update(&mut ctx, &state, &tok),
                Err(e) => state.lock().unwrap().error = Some(e),
            }
        }
        post();
    }
}

/// Token de acesso válido (renova quando venceu).
/// Erro vira mensagem para a tela: rede caída não é "não conectado".
fn token(ctx: &mut Ctx, state: &Arc<Mutex<State>>) -> Result<String, String> {
    if let Some((t, until)) = &ctx.access {
        if Instant::now() < *until {
            return Ok(t.clone());
        }
    }
    let Some(rt) = ctx.refresh.clone() else { return Err("Spotify não conectado".into()) };
    let r = http::post_form("https://accounts.spotify.com/api/token", &[("grant_type", "refresh_token"), ("refresh_token", &rt), ("client_id", &ctx.id)])?;
    let j = r.json().ok_or("resposta inválida do Spotify")?;
    if !r.ok() {
        if j.get("error").and_then(|v| v.as_str()) == Some("invalid_grant") {
            let _ = std::fs::remove_file(crate::config::dir().join(TOKEN_FILE));
            ctx.refresh = None;
            let mut s = state.lock().unwrap();
            s.connected = false;
            s.error = Some("Login do Spotify expirou: conecte de novo".into());
            return Err("Login do Spotify expirou: conecte de novo".into());
        }
        return Err(api_error(&r));
    }
    let at = j.get("access_token").and_then(|v| v.as_str()).ok_or("resposta do Spotify sem token")?.to_string();
    let exp = j.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(3600);
    // o Spotify pode girar o refresh token
    if let Some(new) = j.get("refresh_token").and_then(|v| v.as_str()) {
        crate::gcal::save_secret(TOKEN_FILE, new);
        ctx.refresh = Some(new.to_string());
    }
    ctx.access = Some((at.clone(), Instant::now() + Duration::from_secs(exp.saturating_sub(60))));
    Ok(at)
}

fn api_error(r: &http::Response) -> String {
    let msg = r.json().and_then(|j| j.get("error").and_then(|e| e.get("message")).and_then(|m| m.as_str()).map(String::from)).unwrap_or_default();
    match r.status {
        401 => "Spotify: login inválido, conecte de novo".into(),
        403 => format!("Spotify recusou ({msg})"),
        429 => "Spotify: muitas consultas, espere um pouco".into(),
        _ => format!("Spotify: erro {} {msg}", r.status),
    }
}

/// Procura a música e manda tocar no aparelho ativo.
fn play(tok: &str, q: &str) -> Played {
    let auth = format!("Bearer {tok}");
    let h = [("Authorization", auth.as_str())];
    let url = format!("https://api.spotify.com/v1/search?type=track&limit=1&q={}", http::encode(q));
    let r = match http::get(&url, &h) {
        Ok(r) if r.ok() => r,
        Ok(r) => return Played::Failed(api_error(&r)),
        Err(e) => return Played::Failed(e),
    };
    let j = r.json().unwrap_or_default();
    let item = &j["tracks"]["items"][0];
    let Some(uri) = item["uri"].as_str() else { return Played::Failed(format!("Nada encontrado para \"{q}\"")) };
    let artist = item["artists"][0]["name"].as_str().unwrap_or("");
    let name = item["name"].as_str().unwrap_or("");
    let desc = if artist.is_empty() { name.to_string() } else { format!("{name} · {artist}") };
    let body = serde_json::json!({ "uris": [uri] }).to_string();
    let len = body.len().to_string();
    let r = http::request("PUT", "https://api.spotify.com/v1/me/player/play", &[("Authorization", &auth), ("Content-Type", "application/json"), ("Content-Length", &len)], body.as_bytes());
    match r {
        Ok(r) if r.ok() => Played::Playing(desc),
        // 404: nenhum aparelho aberto; 403: conta grátis ou login antigo sem a permissão
        Ok(r) if r.status == 404 => Played::Open(uri.to_string(), desc, "Abrindo no Spotify".into()),
        Ok(r) if r.status == 403 || r.status == 401 => Played::Open(uri.to_string(), desc, "Tocar direto pede Premium (ou conectar o Spotify de novo)".into()),
        Ok(r) => Played::Open(uri.to_string(), desc, api_error(&r)),
        Err(e) => Played::Open(uri.to_string(), desc, e),
    }
}

fn update(ctx: &mut Ctx, state: &Arc<Mutex<State>>, tok: &str) {
    let auth = format!("Bearer {tok}");
    let h = [("Authorization", auth.as_str())];
    // o que está tocando
    let cur = http::get("https://api.spotify.com/v1/me/player/currently-playing", &h);
    let (id, title) = match &cur {
        Ok(r) if r.status == 204 => (None, String::new()),
        Ok(r) if r.ok() => {
            let j = r.json().unwrap_or_default();
            let item = &j["item"];
            (item["id"].as_str().map(String::from), item["name"].as_str().unwrap_or("").to_string())
        }
        Ok(r) => {
            state.lock().unwrap().error = Some(api_error(r));
            return;
        }
        Err(e) => {
            state.lock().unwrap().error = Some(e.clone());
            return;
        }
    };
    ctx.track = id.clone();
    let liked = id.as_ref().and_then(|id| {
        let r = http::get(&format!("https://api.spotify.com/v1/me/tracks/contains?ids={id}"), &h).ok()?;
        r.json()?.as_array()?.first()?.as_bool()
    });
    // próxima da fila (a API só responde para quem tem Premium)
    let next = http::get("https://api.spotify.com/v1/me/player/queue", &h).ok().filter(|r| r.ok()).and_then(|r| {
        let j = r.json()?;
        let q = j["queue"].as_array()?.first()?.clone();
        let artist = q["artists"].as_array().and_then(|a| a.first()).and_then(|a| a["name"].as_str()).unwrap_or("").to_string();
        Some((q["name"].as_str()?.to_string(), artist))
    });
    let mut s = state.lock().unwrap();
    s.title = title;
    s.liked = liked;
    s.next = next;
    s.error = None;
}

/// Abre o navegador no login do Spotify e espera a volta em 127.0.0.1:47823.
fn login(id: &str) -> Result<(String, String, u64), String> {
    let listener = TcpListener::bind(("127.0.0.1", PORT)).map_err(|e| format!("porta {PORT} ocupada: {e}"))?;
    let verifier = crate::gcal::b64url(&crate::gcal::random_bytes(48)?);
    let challenge = crate::gcal::b64url(&crate::gcal::sha256(verifier.as_bytes()));
    let st = crate::gcal::b64url(&crate::gcal::random_bytes(16)?);
    let url = format!(
        "https://accounts.spotify.com/authorize?client_id={}&response_type=code&redirect_uri={}&scope={}&code_challenge_method=S256&code_challenge={}&state={}",
        http::encode(id),
        http::encode(REDIRECT),
        http::encode(SCOPE),
        challenge,
        st
    );
    // valor <= 32 é erro (sem navegador padrão): não espera 5 min por um login que não abriu
    let abriu = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, SW_SHOWNORMAL) };
    if (abriu.0 as usize) <= 32 {
        return Err("Não consegui abrir o navegador para o login do Spotify".into());
    }
    listener.set_nonblocking(true).ok();
    let deadline = Instant::now() + Duration::from_secs(300);
    let code = loop {
        if Instant::now() > deadline {
            return Err("Tempo esgotado esperando o login do Spotify".into());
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
                    continue;
                }
                let ok = param("state").as_deref() == Some(st.as_str()) && param("code").is_some();
                let msg = if ok { "Ilhota conectada ao Spotify. Pode fechar esta aba." } else { "Não deu certo. Volte para a Ilhota e tente de novo." };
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
    let r = http::post_form("https://accounts.spotify.com/api/token", &[("grant_type", "authorization_code"), ("code", &code), ("redirect_uri", REDIRECT), ("client_id", id), ("code_verifier", &verifier)])?;
    let j = r.json().ok_or("resposta inválida do Spotify")?;
    if !r.ok() {
        return Err(j.get("error_description").or(j.get("error")).and_then(|v| v.as_str()).unwrap_or("erro no login").to_string());
    }
    let rt = j.get("refresh_token").and_then(|v| v.as_str()).ok_or("o Spotify não devolveu refresh_token")?.to_string();
    let at = j.get("access_token").and_then(|v| v.as_str()).ok_or("sem access_token")?.to_string();
    Ok((rt, at, j.get("expires_in").and_then(|v| v.as_u64()).unwrap_or(3600)))
}
