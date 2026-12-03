//! Endereço local para scripts: qualquer programa deste PC pode mostrar um aviso
//! na ilha. Só escuta em 127.0.0.1 (nada de fora do PC alcança).
//!
//!   POST http://127.0.0.1:47821/notify   {"title": "Build ok", "body": "2m13s", "icon": "check"}
//!   GET  http://127.0.0.1:47821/notify?title=Build%20ok&icon=check
//!   ilhota.exe --notify "Build ok" "2m13s" check
//!
//! Atividades ao vivo (progresso, botões): ver `activity.rs`.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::http;

pub const WM_API: u32 = WM_APP + 33;
/// Atividade ao vivo mudou (lista em `activity::Shared`).
pub const WM_ACTIVITY: u32 = WM_APP + 67;

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    pub icon: String,
    /// Atividade do Claude Code (POST /claude), em vez de um aviso.
    pub claude: Option<crate::claude::Activity>,
}

pub type Queue = Arc<Mutex<VecDeque<Notice>>>;

pub fn start(hwnd: HWND, port: u16, acts: crate::activity::Shared) -> Queue {
    let q: Queue = Arc::new(Mutex::new(VecDeque::new()));
    let queue = q.clone();
    let raw = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("api".into()).spawn(move || {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else {
            eprintln!("api: porta {port} ocupada");
            return;
        };
        // accept() bloqueia: thread parada até alguém chamar
        for conn in listener.incoming().flatten() {
            let mut changed = false;
            if let Some(n) = handle(conn, &acts, &mut changed) {
                let mut g = queue.lock().unwrap();
                if g.len() < 20 {
                    g.push_back(n);
                }
                drop(g);
                unsafe {
                    let _ = PostMessageW(HWND(raw as _), WM_API, WPARAM(0), LPARAM(0));
                }
            }
            if changed {
                unsafe {
                    let _ = PostMessageW(HWND(raw as _), WM_ACTIVITY, WPARAM(0), LPARAM(0));
                }
            }
        }
    });
    q
}

fn respond(s: &mut TcpStream, code: &str, body: &str) {
    let _ = s.write_all(format!("HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
}

fn handle(mut s: TcpStream, acts: &crate::activity::Shared, changed: &mut bool) -> Option<Notice> {
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    // lê cabeçalhos + corpo (limite de 64 KB)
    let (head_end, len) = loop {
        let n = s.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
            let len = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
            break (i + 4, len.min(64 * 1024));
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    };
    while buf.len() < head_end + len {
        let n = s.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let mut first = head.lines().next().unwrap_or("").split_whitespace();
    let method = first.next().unwrap_or("");
    let target = first.next().unwrap_or("");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    if path == "/claude" && method == "POST" {
        let body = &buf[head_end..(head_end + len).min(buf.len())];
        let j: serde_json::Value = serde_json::from_slice(body).ok()?;
        let get = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").chars().take(200).collect::<String>();
        respond(&mut s, "200 OK", r#"{"ok":true}"#);
        let act = crate::claude::Activity { session: get("session"), state: get("state"), project: get("project"), text: get("text") };
        return Some(Notice { title: String::new(), body: String::new(), icon: String::new(), claude: Some(act) });
    }
    let param = |k: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(a, _)| *a == k).map(|(_, v)| http::decode(v)));
    match path {
        "/activity" => {
            let body = &buf[head_end..(head_end + len).min(buf.len())];
            let u = if method == "POST" {
                serde_json::from_slice::<serde_json::Value>(body).map_err(|_| "JSON inválido".to_string()).and_then(|j| crate::activity::Update::from_json(&j))
            } else {
                crate::activity::Update::from_query(param)
            };
            match u {
                Ok(u) => {
                    *changed = acts.lock().unwrap().apply(u);
                    respond(&mut s, "200 OK", r#"{"ok":true}"#);
                }
                Err(e) => respond(&mut s, "400 Bad Request", &serde_json::json!({"ok": false, "error": e}).to_string()),
            }
            return None;
        }
        "/activity/clicks" => {
            let id = param("id").unwrap_or_default();
            let c = acts.lock().unwrap().take_clicks(&id);
            respond(&mut s, "200 OK", &serde_json::json!({"ok": true, "clicks": c}).to_string());
            return None;
        }
        "/activities" => {
            let j = acts.lock().unwrap().to_json();
            respond(&mut s, "200 OK", &serde_json::json!({"ok": true, "activities": j}).to_string());
            return None;
        }
        "/notify" => {}
        _ => {
            respond(&mut s, "404 Not Found", r#"{"ok":false,"error":"use /notify, /activity, /activity/clicks ou /activities"}"#);
            return None;
        }
    }
    let mut n = Notice { title: param("title").unwrap_or_default(), body: param("body").unwrap_or_default(), icon: param("icon").unwrap_or_default(), claude: None };
    if method == "POST" {
        let body = &buf[head_end..(head_end + len).min(buf.len())];
        if let Ok(j) = serde_json::from_slice::<serde_json::Value>(body) {
            let get = |k: &str| j.get(k).and_then(|v| v.as_str()).map(str::to_string);
            n.title = get("title").unwrap_or(n.title);
            n.body = get("body").unwrap_or(n.body);
            n.icon = get("icon").unwrap_or(n.icon);
        } else if !body.is_empty() && n.title.is_empty() {
            n.title = String::from_utf8_lossy(body).trim().to_string(); // texto puro
        }
    }
    if n.title.trim().is_empty() {
        respond(&mut s, "400 Bad Request", r#"{"ok":false,"error":"falta title"}"#);
        return None;
    }
    n.title.truncate(200);
    n.body.truncate(400);
    respond(&mut s, "200 OK", r#"{"ok":true}"#);
    Some(n)
}

/// `ilhota.exe --notify "título" ["detalhe"] [ícone]`: manda para a ilha que está rodando.
pub fn send_cli(port: u16, title: &str, body: &str, icon: &str) -> Result<(), String> {
    let json = serde_json::json!({ "title": title, "body": body, "icon": icon }).to_string();
    post(port, "/notify", &json)
}

/// GET na ilha que está rodando; devolve o JSON da resposta.
pub fn get_json(port: u16, path: &str) -> Result<serde_json::Value, String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|_| "a Ilhota não está rodando".to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = String::new();
    let _ = s.read_to_string(&mut resp);
    let body = resp.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    serde_json::from_str(body).map_err(|e| e.to_string())
}

/// POST com JSON para a ilha que está rodando.
pub fn post(port: u16, path: &str, json: &str) -> Result<(), String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|_| "a Ilhota não está rodando (ou a API está desligada)".to_string())?;
    s.write_all(format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}", json.len()).as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = String::new();
    let _ = s.read_to_string(&mut resp);
    if resp.starts_with("HTTP/1.1 200") {
        Ok(())
    } else {
        Err(resp.lines().last().unwrap_or("erro").to_string())
    }
}
