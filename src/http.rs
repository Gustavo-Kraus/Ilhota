//! HTTP(S) mínimo. Windows: WinHTTP (TLS e proxy do sistema). Linux: HTTP/1.1
//! sobre rustls (o mesmo TLS em Rust puro do celular) com as raízes da Mozilla.
//! Sempre chamado de threads de trabalho: é bloqueante.

#[cfg(windows)]
use std::path::Path;
#[cfg(windows)]
use windows::core::{HSTRING, PCWSTR};
#[cfg(windows)]
use windows::Win32::Networking::WinHttp::*;

pub struct Response {
    pub status: u32,
    pub body: Vec<u8>,
    /// Cabeçalho ETag (para perguntar de novo com If-None-Match).
    pub etag: Option<String>,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

#[cfg(windows)]
struct Handle(*mut core::ffi::c_void);

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

pub fn get(url: &str, headers: &[(&str, &str)]) -> Result<Response, String> {
    request("GET", url, headers, &[])
}

pub fn post_form(url: &str, fields: &[(&str, &str)]) -> Result<Response, String> {
    let body = fields.iter().map(|(k, v)| format!("{}={}", encode(k), encode(v))).collect::<Vec<_>>().join("&");
    request("POST", url, &[("Content-Type", "application/x-www-form-urlencoded")], body.as_bytes())
}

#[cfg(windows)]
pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Response, String> {
    request_win(method, url, headers, body, 0)
}

/// Pedido enviado e resposta começada. A ordem dos campos é a ordem em que fecham.
#[cfg(windows)]
struct Aberto {
    req: Handle,
    _conn: Handle,
    _session: Handle,
    status: u32,
}

#[cfg(windows)]
fn abrir(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Aberto, String> {
    unsafe {
        let session = Handle(WinHttpOpen(&HSTRING::from(concat!("Ilhota/", env!("CARGO_PKG_VERSION"))), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0));
        if session.0.is_null() {
            return Err("WinHttpOpen falhou".into());
        }
        let _ = WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 15_000);

        let wurl: Vec<u16> = url.encode_utf16().collect();
        let mut c = URL_COMPONENTS {
            dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
            dwSchemeLength: u32::MAX,
            dwHostNameLength: u32::MAX,
            dwUrlPathLength: u32::MAX,
            dwExtraInfoLength: u32::MAX,
            ..Default::default()
        };
        WinHttpCrackUrl(&wurl, 0, &mut c).map_err(|e| format!("URL inválida: {e}"))?;
        let slice = |p: windows::core::PWSTR, n: u32| -> String {
            if p.is_null() {
                String::new()
            } else {
                String::from_utf16_lossy(std::slice::from_raw_parts(p.0, n as usize))
            }
        };
        let host = slice(c.lpszHostName, c.dwHostNameLength);
        let path = slice(c.lpszUrlPath, c.dwUrlPathLength) + &slice(c.lpszExtraInfo, c.dwExtraInfoLength);
        let secure = c.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;

        let conn = Handle(WinHttpConnect(session.0, &HSTRING::from(host), c.nPort, 0));
        if conn.0.is_null() {
            return Err("não conectou".into());
        }
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let req = Handle(WinHttpOpenRequest(conn.0, &HSTRING::from(method), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags));
        if req.0.is_null() {
            return Err("pedido inválido".into());
        }
        // com chave/token, o WinHTTP seguiria um redirecionamento para outro host levando os
        // cabeçalhos junto: nesse caso o redirecionamento é seguido à mão, como no Linux
        let cred = headers.iter().any(|(k, _)| e_credencial(k));
        if cred {
            let v = WINHTTP_DISABLE_REDIRECTS.to_ne_bytes();
            let _ = WinHttpSetOption(Some(req.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&v));
        }
        let hdr: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        let whdr: Vec<u16> = hdr.encode_utf16().collect();
        let body_ptr = if body.is_empty() { None } else { Some(body.as_ptr() as *const core::ffi::c_void) };
        WinHttpSendRequest(req.0, if whdr.is_empty() { None } else { Some(&whdr) }, body_ptr, body.len() as u32, body.len() as u32, 0).map_err(|e| format!("envio: {e}"))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(|e| format!("resposta: {e}"))?;

        let mut status = 0u32;
        let mut size = 4u32;
        let mut index = 0u32;
        let _ = WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as *mut _), &mut size, &mut index);
        Ok(Aberto { req, _conn: conn, _session: session, status })
    }
}

#[cfg(windows)]
fn cabecalho(req: &Handle, qual: u32) -> Option<String> {
    let mut buf = [0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    let mut index = 0u32;
    unsafe { WinHttpQueryHeaders(req.0, qual, PCWSTR::null(), Some(buf.as_mut_ptr() as *mut _), &mut size, &mut index).ok()? };
    Some(String::from_utf16_lossy(&buf[..(size / 2) as usize]))
}

/// Baixa direto para `destino`, sem guardar na memória. `passo(baixado, total)` devolvendo `false` cancela.
/// Em qualquer erro o arquivo é apagado. Redirecionamentos o WinHTTP segue sozinho e, por padrão,
/// nunca de HTTPS para HTTP.
#[cfg(windows)]
pub fn baixar(url: &str, destino: &Path, max: u64, passo: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<u64, String> {
    let r = baixar_em(url, destino, max, passo);
    if r.is_err() {
        let _ = std::fs::remove_file(destino);
    }
    r
}

#[cfg(windows)]
fn baixar_em(url: &str, destino: &Path, max: u64, passo: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<u64, String> {
    use std::io::Write;
    const GRANDE: &str = "arquivo grande demais";
    let a = abrir("GET", url, &[], &[])?;
    if a.status != 200 {
        return Err(format!("o servidor respondeu {}", a.status));
    }
    let total: Option<u64> = cabecalho(&a.req, WINHTTP_QUERY_CONTENT_LENGTH).and_then(|v| v.trim().parse().ok());
    if total.is_some_and(|t| t > max) {
        return Err(GRANDE.into());
    }
    let mut f = std::fs::File::create(destino).map_err(|e| format!("gravar: {e}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut feito = 0u64;
    loop {
        let mut lidos = 0u32;
        unsafe { WinHttpReadData(a.req.0, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut lidos) }.map_err(|e| format!("download interrompido: {e}"))?;
        if lidos == 0 {
            break;
        }
        feito += lidos as u64;
        if feito > max {
            return Err(GRANDE.into());
        }
        f.write_all(&buf[..lidos as usize]).map_err(|e| format!("gravar: {e}"))?;
        if !passo(feito, total) {
            return Err("cancelado".into());
        }
    }
    if total.is_some_and(|t| t != feito) {
        return Err("download interrompido".into());
    }
    f.sync_all().map_err(|e| format!("gravar: {e}"))?;
    Ok(feito)
}

#[cfg(windows)]
fn request_win(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8], saltos: u8) -> Result<Response, String> {
    let cred = headers.iter().any(|(k, _)| e_credencial(k));
    let Aberto { _session, _conn, req, status } = abrir(method, url, headers, body)?;
    unsafe {
        if cred && matches!(status, 301 | 302 | 303 | 307 | 308) {
            let mut buf = [0u16; 2048];
            let mut size = (buf.len() * 2) as u32;
            let mut index = 0u32;
            if WinHttpQueryHeaders(req.0, WINHTTP_QUERY_LOCATION, PCWSTR::null(), Some(buf.as_mut_ptr() as *mut _), &mut size, &mut index).is_ok() {
                if saltos >= 5 {
                    return Err("redirecionamentos demais".into());
                }
                let loc = String::from_utf16_lossy(&buf[..(size / 2) as usize]);
                let nova = if loc.starts_with("http") { loc } else { format!("{}{}", origin(url), loc) };
                let mut h = headers.to_vec();
                if origin(&nova) != origin(url) {
                    tira_credenciais(&mut h);
                    if status != 303 && method != "GET" {
                        return Err("redirecionamento de POST para outro host não seguido".into());
                    }
                }
                let (m, b) = if status == 303 { ("GET", &[][..]) } else { (method, body) };
                return request_win(m, &nova, &h, b, saltos + 1);
            }
        }

        let mut etag = None;
        {
            let mut buf = [0u16; 256];
            let mut size = (buf.len() * 2) as u32;
            let mut index = 0u32;
            if WinHttpQueryHeaders(req.0, WINHTTP_QUERY_ETAG, PCWSTR::null(), Some(buf.as_mut_ptr() as *mut _), &mut size, &mut index).is_ok() {
                etag = Some(String::from_utf16_lossy(&buf[..(size / 2) as usize]));
            }
        }
        let mut out = Vec::new();
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(req.0, &mut avail).is_err() || avail == 0 {
                break;
            }
            let start = out.len();
            out.resize(start + avail as usize, 0);
            let mut read = 0u32;
            if WinHttpReadData(req.0, out[start..].as_mut_ptr() as *mut _, avail, &mut read).is_err() {
                break;
            }
            out.truncate(start + read as usize);
            if out.len() > 32 * 1024 * 1024 {
                break; // o maior é o executável da atualização (~4 MB)
            }
        }
        Ok(Response { status, body: out, etag })
    }
}

#[cfg(not(windows))]
pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Response, String> {
    let mut url = url.to_string();
    let mut method = method.to_string();
    let mut body = body.to_vec();
    let mut hdrs_envio: Vec<(&str, &str)> = headers.to_vec();
    // segue até 5 redirecionamentos (GitHub manda o download para outro host)
    for _ in 0..6 {
        let (status, hdrs, out) = once(&method, &url, &hdrs_envio, &body)?;
        let header = |n: &str| hdrs.iter().find(|(k, _)| k.eq_ignore_ascii_case(n)).map(|(_, v)| v.clone());
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = header("location") {
                let nova = if loc.starts_with("http") { loc } else { format!("{}{}", origin(&url), loc) };
                // outro host: a chave e o token de quem pediu não podem seguir junto
                if origin(&nova) != origin(&url) {
                    tira_credenciais(&mut hdrs_envio);
                    // só o 303 vira GET; repetir um POST com corpo para outro host vazaria o corpo
                    if status != 303 && method != "GET" {
                        return Err("redirecionamento de POST para outro host não seguido".into());
                    }
                }
                url = nova;
                if status == 303 {
                    method = "GET".into();
                    body.clear();
                }
                continue;
            }
        }
        return Ok(Response { status, body: out, etag: header("etag") });
    }
    Err("redirecionamentos demais".into())
}

fn e_credencial(k: &str) -> bool {
    k.eq_ignore_ascii_case("authorization") || k.eq_ignore_ascii_case("x-api-key")
}

/// Tira autorização e chave de API dos cabeçalhos (ao mudar de host num redirecionamento).
fn tira_credenciais(h: &mut Vec<(&str, &str)>) {
    h.retain(|(k, _)| !e_credencial(k));
}

fn origin(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = rest.split('/').next().unwrap_or("");
    format!("{}://{}", url.split("://").next().unwrap_or("https"), host)
}

// rustls-rustcrypto é versão pré-lançamento, escolhida de propósito (Rust puro, sem C): acompanhar atualizações
#[cfg(not(windows))]
fn tls() -> std::sync::Arc<rustls::ClientConfig> {
    use std::sync::{Arc, OnceLock};
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls_rustcrypto::provider()))
            .with_safe_default_protocol_versions()
            .expect("TLS")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    })
    .clone()
}

#[cfg(not(windows))]
#[allow(clippy::type_complexity)]
fn once(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<(u32, Vec<(String, String)>, Vec<u8>), String> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    use std::time::Duration;
    let (scheme, rest) = url.split_once("://").ok_or("URL inválida")?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let https = scheme.eq_ignore_ascii_case("https");
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse().unwrap_or(443)),
        _ => (hostport, if https { 443 } else { 80 }),
    };
    // tenta todos os endereços (IPv6 sem rota não pode impedir o IPv4)
    let mut sock = None;
    let mut erro = String::from("DNS: sem endereço");
    for addr in (host, port).to_socket_addrs().map_err(|e| format!("DNS: {e}"))? {
        match TcpStream::connect_timeout(&addr, Duration::from_secs(10)) {
            Ok(s) => {
                sock = Some(s);
                break;
            }
            Err(e) => erro = format!("conexão: {e}"),
        }
    }
    let sock = sock.ok_or(erro)?;
    sock.set_read_timeout(Some(Duration::from_secs(15))).ok();
    sock.set_write_timeout(Some(Duration::from_secs(15))).ok();
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Ilhota/{}\r\nAccept-Encoding: identity\r\nConnection: close\r\n", env!("CARGO_PKG_VERSION"));
    for (k, v) in headers {
        if !k.eq_ignore_ascii_case("user-agent") {
            req.push_str(&format!("{k}: {v}\r\n"));
        } else {
            req = req.replacen(&format!("User-Agent: Ilhota/{}", env!("CARGO_PKG_VERSION")), &format!("User-Agent: {v}"), 1);
        }
    }
    if !body.is_empty() || method != "GET" {
        req.push_str(&format!("Content-Length: {}\r\n", body.len()));
    }
    req.push_str("\r\n");
    let mut raw = Vec::new();
    let mut io = |s: &mut dyn ReadWrite| -> Result<(), String> {
        s.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
        s.write_all(body).map_err(|e| e.to_string())?;
        s.flush().map_err(|e| e.to_string())?;
        let mut buf = [0u8; 16384];
        loop {
            match s.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&buf[..n]);
                    if raw.len() > 32 * 1024 * 1024 {
                        break;
                    }
                }
                // servidor que fecha sem close_notify: o que chegou vale
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) if !raw.is_empty() && e.kind() == std::io::ErrorKind::ConnectionAborted => break,
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    };
    if https {
        let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|e| e.to_string())?;
        let conn = rustls::ClientConnection::new(tls(), name).map_err(|e| e.to_string())?;
        let mut st = rustls::StreamOwned::new(conn, sock);
        io(&mut st)?;
    } else {
        let mut st = sock;
        io(&mut st)?;
    }
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("resposta sem cabeçalho")?;
    let head = String::from_utf8_lossy(&raw[..end]).to_string();
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).ok_or("status inválido")?;
    let hdrs: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))).collect();
    let mut out = raw[end + 4..].to_vec();
    if hdrs.iter().any(|(k, v)| k.eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked")) {
        out = dechunk(&out);
    }
    Ok((status, hdrs, out))
}

#[cfg(not(windows))]
trait ReadWrite: std::io::Read + std::io::Write {}
#[cfg(not(windows))]
impl<T: std::io::Read + std::io::Write> ReadWrite for T {}

/// Corpo "chunked" do HTTP/1.1 → bytes.
#[cfg_attr(windows, allow(dead_code))]
fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let Some(i) = b.windows(2).position(|w| w == b"\r\n") else { break };
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[..i]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        b = &b[i + 2..];
        if size == 0 || size > b.len() {
            if size > 0 {
                out.extend_from_slice(b);
            }
            break;
        }
        out.extend_from_slice(&b[..size]);
        b = b.get(size + 2..).unwrap_or(&[]);
    }
    out
}

/// Codificação para URL / formulário (RFC 3986, sem reservar nada).
pub fn encode(s: &str) -> String {
    let mut o = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => o.push(b as char),
            _ => o.push_str(&format!("%{b:02X}")),
        }
    }
    o
}

pub fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
            }
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn credenciais_saem_ao_trocar_de_host() {
        let mut h = vec![("Authorization", "Bearer x"), ("x-api-key", "k"), ("Accept", "a")];
        tira_credenciais(&mut h);
        assert_eq!(h, vec![("Accept", "a")]);
    }

    #[test]
    fn chunked() {
        assert_eq!(dechunk(b"4\r\nWiki\r\n5;x=1\r\npedia\r\n0\r\n\r\n"), b"Wikipedia");
    }

    #[test]
    fn roundtrip() {
        let s = "Coração & ação / ?=x";
        assert_eq!(decode(&encode(s)), s);
        assert_eq!(encode("a b"), "a%20b");
        assert_eq!(decode("a+b%21"), "a b!");
    }

    /// Servidor de uma resposta só: cabeçalho e corpo como vierem; fechar antes do fim é problema do teste.
    #[cfg(windows)]
    pub(crate) fn servir(cabecalho: String, corpo: Vec<u8>) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/x", l.local_addr().unwrap());
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut pedido = Vec::new();
            let mut b = [0u8; 1024];
            while !pedido.windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut b) {
                    Ok(n) if n > 0 => pedido.extend_from_slice(&b[..n]),
                    _ => return,
                }
            }
            let _ = s.write_all(cabecalho.as_bytes()).and_then(|()| s.write_all(&corpo));
        });
        url
    }

    #[cfg(windows)]
    fn destino(nome: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ilhota-http-{}-{nome}", std::process::id()));
        let _ = std::fs::remove_file(&d);
        d
    }

    #[cfg(windows)]
    fn ok(tamanho: usize) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Length: {tamanho}\r\nConnection: close\r\n\r\n")
    }

    #[cfg(windows)]
    #[test]
    fn corte_no_meio_e_erro() {
        let d = destino("corte");
        let e = baixar(&servir(ok(1000), vec![1; 400]), &d, 5000, &mut |_, _| true);
        assert!(e.is_err(), "{e:?}");
        assert!(!d.exists());
        let e = baixar(&servir("HTTP/1.1 404 Not Found\r\nContent-Length: 3\r\n\r\n".into(), b"nao".to_vec()), &d, 5000, &mut |_, _| true);
        assert!(e.unwrap_err().contains("404"));
        assert!(!d.exists());
    }

    #[cfg(windows)]
    #[test]
    fn acima_do_limite_e_erro() {
        let d = destino("limite");
        for cabecalho in [ok(2000), "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_string()] {
            let e = baixar(&servir(cabecalho, vec![1; 2000]), &d, 1999, &mut |_, _| true);
            assert!(e.as_ref().unwrap_err().contains("grande"), "{e:?}");
            assert!(!d.exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn mais_de_32_mib_chega_inteiro() {
        let d = destino("grande");
        let corpo: Vec<u8> = (0..33 * 1024 * 1024u32).map(|i| (i % 251) as u8).collect();
        let n = corpo.len();
        let mut visto = (0, None);
        let r = baixar(&servir(ok(n), corpo.clone()), &d, n as u64, &mut |a, t| {
            visto = (a, t);
            true
        });
        assert_eq!(r, Ok(n as u64));
        assert_eq!(visto, (n as u64, Some(n as u64)));
        assert!(std::fs::read(&d).unwrap() == corpo);
        let _ = std::fs::remove_file(&d);
    }

    #[cfg(windows)]
    #[test]
    fn cancelar_apaga() {
        let d = destino("cancelar");
        let e = baixar(&servir(ok(1 << 20), vec![1; 1 << 20]), &d, 2 << 20, &mut |_, _| false);
        assert_eq!(e, Err("cancelado".to_string()));
        assert!(!d.exists());
    }
}
