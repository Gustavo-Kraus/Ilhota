//! Endereço local para scripts: qualquer programa deste PC pode mostrar um aviso
//! na ilha. Só escuta em 127.0.0.1 (nada de fora do PC alcança).
//!
//!   POST http://127.0.0.1:47821/notify   {"title": "Build ok", "body": "2m13s", "icon": "check"}
//!   GET  http://127.0.0.1:47821/notify?title=Build%20ok&icon=check
//!   ilhota.exe --notify "Build ok" "2m13s" check
//!
//! Página da web aberta no navegador também alcança 127.0.0.1 (uma `<img>` já faz
//! um GET): esses pedidos levam 403, ver `browser_check`.
//!
//! Atividades ao vivo (progresso, botões): ver `activity.rs`.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::platform::WM_APP;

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

pub fn start(hwnd: isize, port: u16, acts: crate::activity::Shared) -> Queue {
    let q: Queue = Arc::new(Mutex::new(VecDeque::new()));
    let queue = q.clone();
    let raw = hwnd;
    let _ = std::thread::Builder::new().name("api".into()).spawn(move || {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else {
            eprintln!("api: porta {port} ocupada");
            return;
        };
        // accept() bloqueia: thread parada até alguém chamar
        for conn in listener.incoming().flatten() {
            let (queue, acts) = (queue.clone(), acts.clone());
            // uma thread por conexão: um cliente parado (3 s de leitura) não atrasa os outros
            let _ = std::thread::Builder::new().name("api-conn".into()).spawn(move || {
                conn.set_read_timeout(Some(Duration::from_secs(3))).ok();
                let mut changed = false;
                if let Some(n) = handle(conn, &acts, &mut changed) {
                    let mut g = queue.lock().unwrap();
                    if g.len() < 20 {
                        g.push_back(n);
                    } else {
                        crate::log(&format!("api: aviso descartado (fila cheia): {}", n.title));
                    }
                    drop(g);
                    crate::platform::post(raw, WM_API, 0, 0);
                }
                if changed {
                    crate::platform::post(raw, WM_ACTIVITY, 0, 0);
                }
            });
        }
    });
    q
}

fn respond(s: &mut impl Write, code: &str, body: &str) {
    let _ = s.write_all(format!("HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
}

/// Atende um pedido. Recebe qualquer `Read + Write` para os testes usarem um stream na memória.
fn handle(mut s: impl Read + Write, acts: &crate::activity::Shared, changed: &mut bool) -> Option<Notice> {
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
    if let Err(e) = browser_check(&head) {
        respond(&mut s, "403 Forbidden", &serde_json::json!({"ok": false, "error": e}).to_string());
        return None;
    }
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
    let param = |k: &str| query_param(query, k);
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
    let Some(n) = notice(method, query, &buf[head_end..(head_end + len).min(buf.len())]) else {
        respond(&mut s, "400 Bad Request", r#"{"ok":false,"error":"falta title"}"#);
        return None;
    };
    respond(&mut s, "200 OK", r#"{"ok":true}"#);
    Some(n)
}

fn query_param(query: &str, k: &str) -> Option<String> {
    query.split('&').find_map(|kv| kv.split_once('=').filter(|(a, _)| *a == k).map(|(_, v)| http::decode(v)))
}

/// Aviso do /notify: da query e, no POST, do corpo (JSON ou texto puro). `None` sem título.
fn notice(method: &str, query: &str, body: &[u8]) -> Option<Notice> {
    let param = |k: &str| query_param(query, k);
    let mut n = Notice { title: param("title").unwrap_or_default(), body: param("body").unwrap_or_default(), icon: param("icon").unwrap_or_default(), claude: None };
    if method == "POST" {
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
        return None;
    }
    // corta por letra: String::truncate corta por byte e entra em pânico no meio de um
    // "ã", e um pânico em qualquer thread fecha a ilha inteira (panic = "abort")
    n.title = n.title.chars().take(200).collect();
    n.body = n.body.chars().take(400).collect();
    Some(n)
}

/// Pedido de página da web? O navegador põe `Origin` (fetch, formulário) ou
/// `Sec-Fetch-Site` (até numa `<img>`) e a página não consegue tirar; curl, PowerShell,
/// scripts e os nossos clientes não mandam nenhum dos dois. `Sec-Fetch-Site: none` é o
/// endereço digitado na barra do navegador: esse pode. E o `Host`, se vier, tem de ser
/// local: um site que aponta o próprio nome para 127.0.0.1 (DNS rebinding) manda o nome dele.
fn browser_check(head: &str) -> Result<(), &'static str> {
    const WEB: &str = "pedidos de páginas da web não são aceitos";
    // pula a linha do pedido; para na linha vazia (o corpo não é cabeçalho)
    for line in head.lines().skip(1).take_while(|l| !l.is_empty()) {
        let Some((name, value)) = line.split_once(':') else { continue };
        let (name, value) = (name.trim(), value.trim());
        if name.eq_ignore_ascii_case("origin") || (name.eq_ignore_ascii_case("sec-fetch-site") && !value.eq_ignore_ascii_case("none")) {
            return Err(WEB);
        }
        if name.eq_ignore_ascii_case("host") && !local_host(value) {
            return Err("use 127.0.0.1 ou localhost no endereço");
        }
    }
    Ok(())
}

/// "127.0.0.1", "localhost" ou "[::1]", com ou sem ":porta".
fn local_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    ["127.0.0.1", "localhost", "[::1]"].iter().any(|h| host.strip_prefix(h).is_some_and(|rest| rest.is_empty() || rest.strip_prefix(':').is_some_and(|port| port.bytes().all(|b| b.is_ascii_digit()))))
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
    s.write_all(get_request(path).as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = String::new();
    let _ = s.read_to_string(&mut resp);
    let body = resp.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    serde_json::from_str(body).map_err(|e| e.to_string())
}

fn get_request(path: &str) -> String {
    format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
}

/// POST com JSON para a ilha que está rodando.
pub fn post(port: u16, path: &str, json: &str) -> Result<(), String> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).map_err(|_| "a Ilhota não está rodando (ou a API está desligada)".to_string())?;
    // sem prazo, uma porta ocupada por outro programa travaria o hook do Claude Code para sempre
    s.set_read_timeout(Some(Duration::from_secs(3))).ok();
    s.set_write_timeout(Some(Duration::from_secs(3))).ok();
    s.write_all(post_request(path, json).as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = String::new();
    let _ = s.read_to_string(&mut resp);
    if resp.starts_with("HTTP/1.1 200") {
        Ok(())
    } else {
        Err(erro_da_resposta(&resp))
    }
}

/// Mensagem de erro do corpo `{"ok":false,"error":"..."}`; sem JSON, a última linha.
fn erro_da_resposta(resp: &str) -> String {
    let body = resp.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    serde_json::from_str::<serde_json::Value>(body).ok().and_then(|j| j["error"].as_str().map(String::from)).unwrap_or_else(|| body.lines().last().unwrap_or("erro").to_string())
}

fn post_request(path: &str, json: &str) -> String {
    format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}", json.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Passa o pedido inteiro pelo `handle`, num stream na memória: (resposta, aviso).
    fn call(req: &str, acts: &crate::activity::Shared) -> (String, Option<Notice>) {
        struct Mem(std::io::Cursor<Vec<u8>>, Vec<u8>);
        impl Read for Mem {
            fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
                self.0.read(b)
            }
        }
        impl Write for Mem {
            fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
                self.1.write(b)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut m = Mem(std::io::Cursor::new(req.as_bytes().to_vec()), Vec::new());
        let n = handle(&mut m, acts, &mut false);
        (String::from_utf8(m.1).unwrap(), n)
    }

    fn error_of(resp: &str) -> String {
        let j: serde_json::Value = serde_json::from_str(resp.split_once("\r\n\r\n").unwrap().1).unwrap();
        j["error"].as_str().unwrap_or("").to_string()
    }

    #[test]
    fn erro_sem_json_cru() {
        let r = "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\n\r\n{\"ok\":false,\"error\":\"falta title\"}";
        assert_eq!(erro_da_resposta(r), "falta title");
        assert_eq!(erro_da_resposta("HTTP/1.1 500 X\r\n\r\ntexto puro"), "texto puro");
    }

    #[test]
    fn long_accented_text() {
        // "a" + 150 "ã" = 301 bytes, e o byte 200 cai no meio de um "ã": o truncate(200) de
        // antes entrava em pânico ("assertion failed: self.is_char_boundary(new_len)") e fechava a ilha
        let title = format!("a{}", "ã".repeat(150));
        assert_eq!(title.len(), 301);
        assert!(!title.is_char_boundary(200));
        let acts = crate::activity::shared();
        let (resp, n) = call(&post_request("/notify", &serde_json::json!({"title": title, "body": "ç".repeat(500)}).to_string()), &acts);
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        let n = n.unwrap();
        assert_eq!(n.title, title); // 151 letras: cabe inteiro
        assert_eq!(n.body, "ç".repeat(400));
        // pela URL, com mais de 200 letras: corta na letra 200
        let (resp, n) = call(&get_request(&format!("/notify?title={}", http::encode(&"ã".repeat(300)))), &acts);
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert_eq!(n.unwrap().title, "ã".repeat(200));
    }

    #[test]
    fn notice_sources() {
        let n = notice("GET", "title=Build%20ok&icon=check", b"").unwrap();
        assert_eq!((n.title.as_str(), n.icon.as_str()), ("Build ok", "check"));
        // texto puro no corpo (curl -d "Build ok")
        assert_eq!(notice("POST", "", b"Build ok\n").unwrap().title, "Build ok");
        assert_eq!(notice("POST", "", br#"{"body":"sem titulo"}"#), None);
        assert_eq!(notice("GET", "", b""), None);
    }

    #[test]
    fn scripts_pass() {
        // curl "http://127.0.0.1:47821/notify?title=oi"
        assert_eq!(browser_check("GET /notify?title=oi HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nUser-Agent: curl/8.9.1\r\nAccept: */*\r\n\r\n"), Ok(()));
        // Invoke-RestMethod -Method Post -ContentType application/json (PowerShell 5.1)
        assert_eq!(browser_check("POST /notify HTTP/1.1\r\nUser-Agent: Mozilla/5.0 (Windows NT; Windows NT 10.0; pt-BR) WindowsPowerShell/5.1.26100.2161\r\nContent-Type: application/json\r\nHost: 127.0.0.1:47821\r\nContent-Length: 14\r\nExpect: 100-continue\r\nConnection: Keep-Alive\r\n\r\n{\"title\":\"oi\"}"), Ok(()));
        // o que api::post e api::get_json mandam (--notify, --activity, --run, --claude-hook)
        assert_eq!(browser_check(&post_request("/notify", r#"{"title":"oi"}"#)), Ok(()));
        assert_eq!(browser_check(&get_request("/activity/clicks?id=render")), Ok(()));
        // endereço digitado na barra do navegador
        assert_eq!(browser_check("GET /notify?title=oi HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nSec-Fetch-Site: none\r\nSec-Fetch-Mode: navigate\r\nSec-Fetch-User: ?1\r\nSec-Fetch-Dest: document\r\n\r\n"), Ok(()));
        // localhost, [::1], qualquer caixa e HTTP/1.0 sem Host
        assert_eq!(browser_check("GET /activities HTTP/1.1\r\nHost: localhost:47821\r\n\r\n"), Ok(()));
        assert_eq!(browser_check("GET /activities HTTP/1.1\r\nhost: LOCALHOST\r\n\r\n"), Ok(()));
        assert_eq!(browser_check("GET /activities HTTP/1.1\r\nHost: [::1]:47821\r\n\r\n"), Ok(()));
        assert_eq!(browser_check("GET /activities HTTP/1.0\r\n\r\n"), Ok(()));
        // linha do pedido e corpo não são cabeçalho
        assert_eq!(browser_check("GET /notify?title=Origin:x HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"), Ok(()));
        assert_eq!(browser_check("POST /notify HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\nOrigin: x"), Ok(()));
    }

    #[test]
    fn web_pages_refused() {
        let web = Err("pedidos de páginas da web não são aceitos");
        // <img src="http://127.0.0.1:47821/notify?title=..."> num site qualquer (sem Origin)
        assert_eq!(browser_check("GET /notify?title=x HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nUser-Agent: Mozilla/5.0\r\nAccept: image/avif,image/webp,image/apng,image/*,*/*;q=0.8\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: no-cors\r\nSec-Fetch-Dest: image\r\n\r\n"), web);
        // fetch POST com text/plain: não tem preflight
        assert_eq!(browser_check("POST /notify HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nContent-Type: text/plain;charset=UTF-8\r\nOrigin: https://example.com\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: no-cors\r\nContent-Length: 1\r\n\r\nx"), web);
        // só o Origin (navegador sem Sec-Fetch-*), em qualquer caixa
        assert_eq!(browser_check("POST /notify HTTP/1.1\r\nHost: 127.0.0.1:47821\r\norigin: https://example.com\r\n\r\n"), web);
        assert_eq!(browser_check("POST /notify HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nORIGIN: null\r\n\r\n"), web);
        // página de outro servidor deste PC (outra porta) também
        assert_eq!(browser_check("GET /notify?title=x HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nsec-fetch-site: same-site\r\n\r\n"), web);
        // DNS rebinding: o nome do site aponta para 127.0.0.1
        assert!(browser_check("GET /notify?title=x HTTP/1.1\r\nHost: evil.example\r\n\r\n").is_err());
        assert!(browser_check("GET /notify?title=x HTTP/1.1\r\nHost: localhost.evil.example:47821\r\n\r\n").is_err());
        assert!(browser_check("GET /notify?title=x HTTP/1.1\r\nHost: 127.0.0.1.nip.io:47821\r\n\r\n").is_err());
    }

    #[test]
    fn refused_before_routing() {
        let acts = crate::activity::shared();
        // a <img> do site não vira aviso
        let (resp, n) = call("GET /notify?title=x HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nSec-Fetch-Site: cross-site\r\nSec-Fetch-Mode: no-cors\r\nSec-Fetch-Dest: image\r\n\r\n", &acts);
        assert!(resp.starts_with("HTTP/1.1 403 Forbidden\r\n"), "{resp}");
        assert_eq!(error_of(&resp), "pedidos de páginas da web não são aceitos");
        assert!(n.is_none());
        // nem atividade
        let json = r#"{"id":"x","title":"Falso"}"#;
        let (resp, _) = call(&format!("POST /activity HTTP/1.1\r\nHost: 127.0.0.1:47821\r\nOrigin: https://example.com\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{json}", json.len()), &acts);
        assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");
        assert!(acts.lock().unwrap().list.is_empty());
        let (resp, _) = call("GET /activities HTTP/1.1\r\nHost: evil.example\r\n\r\n", &acts);
        assert!(resp.starts_with("HTTP/1.1 403"), "{resp}");
        // os clientes da própria ilha continuam passando
        let (resp, _) = call(&post_request("/activity", json), &acts);
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert_eq!(acts.lock().unwrap().list.len(), 1);
        let (resp, n) = call(&post_request("/notify", &serde_json::json!({"title": "Build ok", "body": "2m13s", "icon": "check"}).to_string()), &acts);
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert_eq!(n.map(|n| n.title), Some("Build ok".to_string()));
        let (resp, n) = call(&post_request("/claude", r#"{"session":"s1","state":"working","project":"ilhota","text":"Pensando…"}"#), &acts);
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
        assert_eq!(n.and_then(|n| n.claude).map(|a| a.state), Some("working".to_string()));
        let (resp, _) = call(&get_request("/activity/clicks?id=x"), &acts);
        assert!(resp.starts_with("HTTP/1.1 200"), "{resp}");
    }
}
