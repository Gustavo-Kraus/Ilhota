//! HTTP(S) mínimo sobre o WinHTTP do Windows (TLS e proxy do sistema, sem
//! dependências extras). Sempre chamado de threads de trabalho: é bloqueante.

use windows::core::{HSTRING, PCWSTR};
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

struct Handle(*mut core::ffi::c_void);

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

pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Response, String> {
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
        let hdr: String = headers.iter().map(|(k, v)| format!("{k}: {v}\r\n")).collect();
        let whdr: Vec<u16> = hdr.encode_utf16().collect();
        let body_ptr = if body.is_empty() { None } else { Some(body.as_ptr() as *const core::ffi::c_void) };
        WinHttpSendRequest(req.0, if whdr.is_empty() { None } else { Some(&whdr) }, body_ptr, body.len() as u32, body.len() as u32, 0).map_err(|e| format!("envio: {e}"))?;
        WinHttpReceiveResponse(req.0, std::ptr::null_mut()).map_err(|e| format!("resposta: {e}"))?;

        let mut status = 0u32;
        let mut size = 4u32;
        let mut index = 0u32;
        let _ = WinHttpQueryHeaders(req.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as *mut _), &mut size, &mut index);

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
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let s = "Coração & ação / ?=x";
        assert_eq!(decode(&encode(s)), s);
        assert_eq!(encode("a b"), "a%20b");
        assert_eq!(decode("a+b%21"), "a b!");
    }
}
