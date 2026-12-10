//! Letras sincronizadas pelo LRCLIB (biblioteca comunitária grátis). Uma busca
//! por música: título, artista, álbum e duração. Resultado guardado em memória.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use crate::platform::WM_APP;

use crate::http;

pub const WM_LYRICS: u32 = WM_APP + 31;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics {
    /// Música a que pertence (título + artista), para descartar resultados atrasados.
    pub key: String,
    /// (segundos, linha), em ordem.
    pub lines: Vec<(f64, String)>,
}

impl Lyrics {
    /// Índice da linha que está sendo cantada em `pos`.
    pub fn current(&self, pos: f64) -> Option<usize> {
        let i = self.lines.partition_point(|(t, _)| *t <= pos + 0.15);
        i.checked_sub(1)
    }

    /// Segundos até a próxima linha começar.
    pub fn until_next(&self, pos: f64) -> Option<f64> {
        let i = self.lines.partition_point(|(t, _)| *t <= pos + 0.15);
        self.lines.get(i).map(|(t, _)| (t - pos).max(0.05))
    }
}

pub fn key(title: &str, artist: &str) -> String {
    format!("{title}\u{1}{artist}")
}

pub struct Query {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
}

#[derive(Clone)]
pub struct LyricsHandle {
    tx: Sender<Query>,
    /// Letra da música atual (ou `None`: buscando, sem letra, ou desligado).
    pub state: Arc<Mutex<Option<Lyrics>>>,
}

impl LyricsHandle {
    pub fn start(hwnd: isize) -> LyricsHandle {
        let (tx, rx) = channel::<Query>();
        let state = Arc::new(Mutex::new(None));
        let st = state.clone();
        let raw = hwnd;
        let _ = std::thread::Builder::new().name("lyrics".into()).spawn(move || {
            let mut cache: HashMap<String, Option<Lyrics>> = HashMap::new();
            while let Ok(mut q) = rx.recv() {
                // pulou várias músicas rápido: só a última interessa
                while let Ok(newer) = rx.try_recv() {
                    q = newer;
                }
                let k = key(&q.title, &q.artist);
                // a duração entra na chave: a mesma música pode ter versões com tempos diferentes
                let ck = format!("{k}\u{1}{:.0}", q.duration);
                let found = match cache.get(&ck) {
                    Some(c) => c.clone(),
                    None => match fetch(&q) {
                        Ok(lines) => {
                            let l = lines.map(|lines| Lyrics { key: k.clone(), lines });
                            if cache.len() > 200 {
                                cache.clear();
                            }
                            cache.insert(ck.clone(), l.clone());
                            l
                        }
                        // falha de rede: não grava no cache, tenta de novo na próxima vez
                        Err(()) => None,
                    },
                };
                *st.lock().unwrap() = found;
                crate::platform::post(raw, WM_LYRICS, 0, 0);
            }
        });
        LyricsHandle { tx, state }
    }

    pub fn request(&self, q: Query) {
        *self.state.lock().unwrap() = None;
        let _ = self.tx.send(q);
    }

    pub fn clear(&self) {
        *self.state.lock().unwrap() = None;
    }
}

/// Títulos de vídeo/single costumam ter "(feat. X)", "- Remastered"... que o LRCLIB não tem.
fn clean_title(t: &str) -> String {
    let mut s = t.to_string();
    for sep in [" (feat", " [feat", " (with", " - Remaster", " - remaster", " (Remaster", " - Live", " (Live"] {
        if let Some(i) = s.find(sep) {
            s.truncate(i);
        }
    }
    s.trim().to_string()
}

/// `Ok(None)`: a API respondeu, mas não há letra. `Err`: falha de rede ou resposta inválida.
fn fetch(q: &Query) -> Result<Option<Vec<(f64, String)>>, ()> {
    let ua = [("User-Agent", "Ilhota/0.1 (notch para Windows)")];
    if q.duration > 0.0 {
        let url = format!(
            "https://lrclib.net/api/get?track_name={}&artist_name={}&album_name={}&duration={:.0}",
            http::encode(&q.title),
            http::encode(&q.artist),
            http::encode(&q.album),
            q.duration
        );
        // 404 (sem correspondência exata) é Ok com status ruim: cai na busca; erro de rede também cai
        if let Ok(r) = http::get(&url, &ua) {
            if r.ok() {
                if let Some(l) = r.json().and_then(|j| j.get("syncedLyrics").and_then(|v| v.as_str()).map(parse_lrc)) {
                    if !l.is_empty() {
                        return Ok(Some(l));
                    }
                }
            }
        }
    }
    // busca mais solta: título limpo + artista, escolhe a de duração mais próxima
    let url = format!("https://lrclib.net/api/search?track_name={}&artist_name={}", http::encode(&clean_title(&q.title)), http::encode(&q.artist));
    let r = http::get(&url, &ua).map_err(|_| ())?;
    if !r.ok() {
        return Err(());
    }
    let j = r.json().ok_or(())?;
    let arr = j.as_array().ok_or(())?;
    let mut com_letra = arr.iter().filter(|e| e.get("syncedLyrics").and_then(|v| v.as_str()).is_some_and(|s| !s.is_empty()));
    // sem duração não há como comparar: fica o primeiro resultado (ordem de relevância do LRCLIB)
    let best = if q.duration > 0.0 {
        com_letra.min_by_key(|e| {
            let d = e.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0);
            ((d - q.duration).abs() * 10.0) as i64
        })
    } else {
        com_letra.next()
    };
    let Some(best) = best else { return Ok(None) };
    if q.duration > 0.0 {
        let d = best.get("duration").and_then(|v| v.as_f64()).unwrap_or(0.0);
        if (d - q.duration).abs() > 8.0 {
            return Ok(None); // versão diferente: as linhas ficariam fora de tempo
        }
    }
    let l = parse_lrc(best.get("syncedLyrics").and_then(|v| v.as_str()).ok_or(())?);
    Ok((!l.is_empty()).then_some(l))
}

/// "[01:23.45] texto" → (83.45, "texto"). Linhas com vários tempos viram várias entradas.
pub fn parse_lrc(text: &str) -> Vec<(f64, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line.trim();
        let mut times = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            // tag que não é tempo ([ar:...], [Refrão]) para aqui sem consumir o texto
            let Some((m, s)) = stripped[..end].split_once(':') else { break };
            let (Ok(m), Ok(s)) = (m.parse::<f64>(), s.parse::<f64>()) else { break };
            times.push(m * 60.0 + s);
            rest = stripped[end + 1..].trim_start();
        }
        for t in times {
            out.push((t, rest.to_string()));
        }
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc() {
        let l = parse_lrc("[00:01.50] Primeira\n[ar:x]\n[00:04.00][00:10.00] Refrão\n[00:07.25]Segunda");
        assert_eq!(l.len(), 4);
        assert_eq!(l[0], (1.5, "Primeira".to_string()));
        assert_eq!(l[2].1, "Segunda");
        // tag que não é tempo não some com o texto
        assert_eq!(parse_lrc("[00:02.00][Refrão] letra")[0], (2.0, "[Refrão] letra".to_string()));
        let ly = Lyrics { key: String::new(), lines: l };
        assert_eq!(ly.current(0.5), None);
        assert_eq!(ly.current(5.0), Some(1));
        assert!((ly.until_next(5.0).unwrap() - 2.25).abs() < 1e-6);
    }

    #[test]
    fn cleans_titles() {
        assert_eq!(clean_title("Why Don’t You Say So (feat. Avery Anna)"), "Why Don’t You Say So");
        assert_eq!(clean_title("Song - Remastered 2011"), "Song");
    }
}
