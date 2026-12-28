//! Música no Linux: qualquer player com MPRIS (Spotify, Firefox, VLC, Elisa…).
//!
//! Uma thread pergunta ao D-Bus a cada segundo (3 s quando nada toca) e avisa a janela
//! quando algo muda. Comandos (tocar/pausar, próxima…) vão por um canal.

use crate::media::{Cmd, NowPlaying};
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zbus::blocking::{fdo::DBusProxy, Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

pub const WM_MEDIA: u32 = crate::platform::WM_APP + 1;

const PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER: &str = "org.mpris.MediaPlayer2.Player";

#[derive(Clone)]
pub struct Media {
    tx: Sender<Cmd>,
    pub state: Arc<Mutex<Option<NowPlaying>>>,
}

impl Media {
    pub fn start(_: isize) -> Media {
        let (tx, rx) = channel();
        let now = Arc::new(Mutex::new(None));
        let shared = now.clone();
        std::thread::spawn(move || {
            // sem D-Bus a thread tenta de novo a cada 5 s; o aviso sai só na primeira falha
            let mut avisou = false;
            loop {
                match Connection::session() {
                    Ok(c) => {
                        avisou = false;
                        run(&c, &rx, &shared)
                    }
                    Err(e) if !avisou => {
                        crate::log(&format!("mpris: sem D-Bus: {e}"));
                        avisou = true;
                    }
                    Err(_) => {}
                }
                std::thread::sleep(Duration::from_secs(5));
            }
        });
        Media { tx, state: now }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

struct Track {
    id: String,
    title: String,
    artist: String,
    album: String,
    art_url: String,
    length: f64,
}

fn run(conn: &Connection, rx: &Receiver<Cmd>, shared: &Mutex<Option<NowPlaying>>) {
    let Ok(dbus) = DBusProxy::new(conn) else { return };
    let mut art_cache: (String, Option<Arc<Vec<u8>>>, u64) = (String::new(), None, 0);
    let mut last_key = String::new();
    let mut current: Option<String> = None;
    loop {
        // nome do player: o que está tocando, senão o último que usamos
        let names: Vec<String> = match dbus.list_names() {
            Ok(n) => n.into_iter().map(|n| n.to_string()).filter(|n| n.starts_with("org.mpris.MediaPlayer2.")).collect(),
            Err(_) => return, // conexão caiu: reconecta
        };
        let mut chosen = None;
        let mut fallback = None;
        for n in &names {
            let Ok(p) = player(conn, n) else { continue };
            let status: String = p.get_property("PlaybackStatus").unwrap_or_default();
            if status == "Playing" {
                chosen = Some(n.clone());
                break;
            }
            if current.as_deref() == Some(n.as_str()) || fallback.is_none() {
                fallback = Some(n.clone());
            }
        }
        current = chosen.or(fallback);

        let np = current.as_ref().and_then(|n| {
            let p = player(conn, n).ok()?;
            let status: String = p.get_property("PlaybackStatus").ok()?;
            let meta: HashMap<String, OwnedValue> = p.get_property("Metadata").ok()?;
            let t = track(&meta);
            let pos: i64 = p.get_property("Position").unwrap_or(0);
            if t.art_url != art_cache.0 {
                let bytes = fetch_art(&t.art_url).map(Arc::new);
                art_cache = (t.art_url.clone(), bytes, art_cache.2 + 1);
            }
            Some((
                NowPlaying {
                    title: t.title,
                    artist: t.artist,
                    album: t.album,
                    app: app_name(n),
                    playing: status == "Playing",
                    art: art_cache.1.clone(),
                    art_id: art_cache.2,
                    position: pos as f64 / 1e6,
                    duration: t.length,
                    anchor: Some(Instant::now()),
                },
                t.id,
                ))
        });

        let key = match &np {
            Some((m, id)) => format!("{}|{}|{}|{}|{}|{}", id, m.title, m.artist, m.playing, m.art_id, m.duration as i64),
            None => String::new(),
        };
        let seek_moved = {
            let g = shared.lock().unwrap();
            match (&*g, &np) {
                (Some(old), Some((new, _))) => (old.position_now() - new.position).abs() > 2.5,
                _ => false,
            }
        };
        if key != last_key || seek_moved {
            last_key = key;
            *shared.lock().unwrap() = np.as_ref().map(|(m, _)| m.clone());
            crate::platform::post(0, WM_MEDIA, 0, 0);
        }

        // espera comandos; sem nada tocando, confere a cada 3 s (chamadas D-Bus cada vez mais raras)
        let tocando = np.as_ref().is_some_and(|(m, _)| m.playing);
        let deadline = Instant::now() + Duration::from_millis(if tocando { 1000 } else { 3000 });
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(cmd) => {
                    if let (Some(n), Some((_, id))) = (&current, &np) {
                        command(conn, n, id, cmd);
                    }
                    std::thread::sleep(Duration::from_millis(120));
                    break; // relê o estado logo
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                Err(_) => return,
            }
        }
    }
}

fn player<'a>(conn: &Connection, name: &'a str) -> zbus::Result<Proxy<'a>> {
    zbus::blocking::proxy::Builder::new(conn)
        .destination(name)?
        .path(PATH)?
        .interface(PLAYER)?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
}

fn command(conn: &Connection, name: &str, track_id: &str, cmd: Cmd) {
    let Ok(p) = player(conn, name) else { return };
    let r = match cmd {
        Cmd::TogglePlay => p.call_method("PlayPause", &()).map(|_| ()),
        Cmd::Next => p.call_method("Next", &()).map(|_| ()),
        Cmd::Prev => p.call_method("Previous", &()).map(|_| ()),
        Cmd::Seek(s) => match zbus::zvariant::ObjectPath::try_from(track_id) {
            Ok(path) => p.call_method("SetPosition", &(path, (s * 1e6) as i64)).map(|_| ()),
            Err(_) => Ok(()),
        },
        Cmd::Refresh | Cmd::Rebind => Ok(()),
    };
    if let Err(e) = r {
        crate::log(&format!("mpris: {e}"));
    }
}

fn app_name(bus: &str) -> String {
    let n = bus.trim_start_matches("org.mpris.MediaPlayer2.");
    let n = n.split('.').next().unwrap_or(n); // "firefox.instance123" → "firefox"
    let mut c = n.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::Str(s) => s.to_string(),
        Value::ObjectPath(p) => p.to_string(),
        Value::Array(a) => a.iter().map(text).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        Value::Value(b) => text(b),
        _ => String::new(),
    }
}

fn number(v: &Value) -> f64 {
    match v {
        Value::I64(n) => *n as f64,
        Value::U64(n) => *n as f64,
        Value::I32(n) => *n as f64,
        Value::U32(n) => *n as f64,
        Value::F64(n) => *n,
        Value::Value(b) => number(b),
        _ => 0.0,
    }
}

fn track(meta: &HashMap<String, OwnedValue>) -> Track {
    let s = |k: &str| meta.get(k).map(|v| text(v)).unwrap_or_default();
    Track {
        id: s("mpris:trackid"),
        title: s("xesam:title"),
        artist: s("xesam:artist"),
        album: s("xesam:album"),
        art_url: s("mpris:artUrl"),
        length: meta.get("mpris:length").map(|v| number(v) / 1e6).unwrap_or(0.0),
    }
}

/// Capa: arquivo local (file://) ou link da web (Spotify manda https).
fn fetch_art(url: &str) -> Option<Vec<u8>> {
    if url.is_empty() {
        return None;
    }
    if let Some(path) = url.strip_prefix("file://") {
        let path = percent_decode(path);
        // o player escolhe o caminho: só imagem de tamanho razoável, para não ler qualquer arquivo
        if !std::fs::metadata(&path).is_ok_and(|m| m.len() <= 10 << 20) {
            return None;
        }
        return std::fs::read(&path).ok().filter(|b| e_imagem(b));
    }
    if url.starts_with("https://") || url.starts_with("http://") {
        let r = crate::http::get(url, &[]).ok()?;
        return (r.status == 200 && !r.body.is_empty()).then_some(r.body);
    }
    None
}

/// Cabeçalho de imagem (JPEG, PNG, GIF, WebP): confere o conteúdo, não o nome, porque
/// players nem sempre dão extensão ao arquivo da capa.
fn e_imagem(b: &[u8]) -> bool {
    b.starts_with(&[0xFF, 0xD8, 0xFF])
        || b.starts_with(b"\x89PNG\r\n\x1a\n")
        || b.starts_with(b"GIF8")
        || (b.len() >= 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP")
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            // pelos bytes: o player pode mandar "%" seguido de "ã" sem codificar, e cortar a
            // &str no meio da letra entra em pânico (e fecha a ilha)
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn percent_decode_accents() {
        assert_eq!(super::percent_decode("/home/u/M%C3%BAsica/capa%20a.jpg"), "/home/u/Música/capa a.jpg");
        // "%" + letra + "ã" sem codificar: antes cortava a &str no meio do "ã"
        assert_eq!(super::percent_decode("/home/u/100%aã.jpg"), "/home/u/100%aã.jpg");
        assert_eq!(super::percent_decode("/fim%4"), "/fim%4");
    }

    #[test]
    fn capa_local_so_imagem() {
        assert!(super::e_imagem(b"\x89PNG\r\n\x1a\nresto"));
        assert!(super::e_imagem(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(super::e_imagem(b"RIFF\0\0\0\0WEBPVP8 "));
        assert!(!super::e_imagem(b"root:x:0:0:root:/root:/bin/bash"));
        assert!(!super::e_imagem(b"RIFF\0\0\0\0WAVE"));
        assert!(!super::e_imagem(b""));
    }
}
