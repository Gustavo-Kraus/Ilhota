//! "Tocando agora" de qualquer app (Spotify, navegador, etc.) pelo
//! Global System Media Transport Controls do Windows. Roda numa thread MTA própria;
//! tudo é por evento, sem polling.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

#[cfg(windows)]
use windows::core::Result;
#[cfg(windows)]
use windows::Foundation::TypedEventHandler;
#[cfg(windows)]
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
#[cfg(windows)]
use windows::Storage::Streams::DataReader;
#[cfg(windows)]
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

pub const WM_MEDIA: u32 = crate::platform::WM_APP + 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub app: String,
    pub playing: bool,
    /// Bytes da capa (PNG/JPEG), decodificados na thread da UI.
    pub art: Option<Arc<Vec<u8>>>,
    /// Muda quando a capa muda, para a UI saber quando redecodificar.
    pub art_id: u64,
    /// Posição (s) no instante `anchor`, e duração total (s). 0 = desconhecida.
    pub position: f64,
    pub duration: f64,
    pub anchor: Option<std::time::Instant>,
}

impl NowPlaying {
    /// Posição estimada agora (avança sozinha enquanto toca).
    pub fn position_now(&self) -> f64 {
        let extra = match (self.playing, self.anchor) {
            (true, Some(a)) => a.elapsed().as_secs_f64(),
            _ => 0.0,
        };
        let p = self.position + extra;
        if self.duration > 0.0 { p.min(self.duration) } else { p }
    }
}

pub enum Cmd {
    Refresh,
    Rebind,
    TogglePlay,
    Next,
    Prev,
    /// Vai para a posição, em segundos.
    Seek(f64),
}

#[cfg(windows)]
#[derive(Clone)]
pub struct Media {
    tx: Sender<Cmd>,
    pub state: Arc<Mutex<Option<NowPlaying>>>,
}

#[cfg(windows)]
impl Media {
    pub fn start(hwnd: isize) -> Media {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(None));
        let m = Media { tx: tx.clone(), state: state.clone() };
        let hwnd_raw = hwnd;
        std::thread::Builder::new()
            .name("media".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                if let Err(e) = run(rx, tx, state, hwnd_raw) {
                    eprintln!("media: {e:?}");
                }
            })
            .expect("thread de mídia");
        m
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

#[cfg(windows)]
fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>, state: Arc<Mutex<Option<NowPlaying>>>, hwnd: isize) -> Result<()> {
    let mgr = Manager::RequestAsync()?.get()?;
    {
        let tx = tx.clone();
        mgr.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Cmd::Rebind);
            Ok(())
        }))?;
    }
    {
        let tx = tx.clone();
        mgr.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = tx.send(Cmd::Rebind);
            Ok(())
        }))?;
    }

    // a sessão que estamos ouvindo (o objeto, não o nome: quando o Spotify
    // reinicia ou atualiza, vem uma sessão nova com o mesmo nome) e como soltar
    let mut hooked: Option<(Session, Vec<Box<dyn Fn()>>)> = None;
    let mut session: Option<Session> = None;
    let mut last_art_key = String::new();
    let mut art_id = 0u64;
    let mut pending = Some(Cmd::Rebind);
    let mut deferred: std::collections::VecDeque<Cmd> = std::collections::VecDeque::new();

    loop {
        let cmd = match pending.take().or_else(|| deferred.pop_front()) {
            Some(c) => c,
            // sem aviso por 5 s: confere mesmo assim (há apps que param de avisar)
            None => match rx.recv_timeout(std::time::Duration::from_secs(5)) {
                Ok(c) => c,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let cur = mgr.GetCurrentSession().ok();
                    let same = match (&cur, &session) {
                        (Some(a), Some(b)) => windows::core::Interface::as_raw(a) == windows::core::Interface::as_raw(b),
                        (None, None) => true,
                        _ => false,
                    };
                    if same { Cmd::Refresh } else { Cmd::Rebind }
                }
                Err(_) => return Ok(()),
            },
        };
        match cmd {
            Cmd::Rebind => {
                session = mgr.GetCurrentSession().ok();
                let same = match (&hooked, &session) {
                    (Some((h, _)), Some(s)) => windows::core::Interface::as_raw(h) == windows::core::Interface::as_raw(s),
                    _ => false,
                };
                if !same {
                    if let Some((_, removers)) = hooked.take() {
                        for r in removers {
                            r();
                        }
                    }
                    if let Some(s) = &session {
                        let mut removers: Vec<Box<dyn Fn()>> = Vec::new();
                        let t1 = tx.clone();
                        if let Ok(tok) = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = t1.send(Cmd::Refresh);
                            Ok(())
                        })) {
                            let s2 = s.clone();
                            removers.push(Box::new(move || {
                                let _ = s2.RemoveMediaPropertiesChanged(tok);
                            }));
                        }
                        let t2 = tx.clone();
                        if let Ok(tok) = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = t2.send(Cmd::Refresh);
                            Ok(())
                        })) {
                            let s2 = s.clone();
                            removers.push(Box::new(move || {
                                let _ = s2.RemovePlaybackInfoChanged(tok);
                            }));
                        }
                        let t3 = tx.clone();
                        if let Ok(tok) = s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = t3.send(Cmd::Refresh);
                            Ok(())
                        })) {
                            let s2 = s.clone();
                            removers.push(Box::new(move || {
                                let _ = s2.RemoveTimelinePropertiesChanged(tok);
                            }));
                        }
                        hooked = Some((s.clone(), removers));
                    }
                }
                pending = Some(Cmd::Refresh);
                continue;
            }
            Cmd::Refresh => {
                // Junta rajadas de eventos (é comum chegarem vários de uma vez).
                while let Ok(c) = rx.try_recv() {
                    match c {
                        Cmd::Rebind => pending = Some(Cmd::Rebind),
                        Cmd::Refresh => {}
                        other => deferred.push_back(other), // play/pause, seek... não se perdem
                    }
                }
                if pending.is_some() {
                    continue;
                }
                let np = match &session {
                    Some(s) => read(s, &mut last_art_key, &mut art_id, &state).ok(),
                    None => None,
                };
                let changed = {
                    let mut g = state.lock().unwrap();
                    // O Spotify avisa a posição a cada segundo; se ela só confirma o
                    // que a UI já estima, não acorda a janela (CPU parada em 0%).
                    let changed = !same_visible(&g, &np);
                    if changed {
                        *g = np;
                    }
                    changed
                };
                if changed {
                    crate::platform::post(hwnd, WM_MEDIA, 0, 0);
                }
            }
            Cmd::TogglePlay => {
                if let Some(s) = &session {
                    let _ = s.TryTogglePlayPauseAsync().and_then(|a| a.get());
                }
            }
            Cmd::Next => {
                if let Some(s) = &session {
                    let _ = s.TrySkipNextAsync().and_then(|a| a.get());
                }
            }
            Cmd::Prev => {
                if let Some(s) = &session {
                    let _ = s.TrySkipPreviousAsync().and_then(|a| a.get());
                }
            }
            Cmd::Seek(secs) => {
                if let Some(s) = &session {
                    let start = s.GetTimelineProperties().and_then(|t| t.StartTime()).map(|d| d.Duration).unwrap_or(0);
                    let ticks = start + (secs * 10_000_000.0) as i64;
                    let _ = s.TryChangePlaybackPositionAsync(ticks).and_then(|a| a.get());
                    pending = Some(Cmd::Refresh);
                }
            }
        }
    }
}

fn same_visible(a: &Option<NowPlaying>, b: &Option<NowPlaying>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.title == b.title
                && a.artist == b.artist
                && a.album == b.album
                && a.app == b.app
                && a.playing == b.playing
                && a.art_id == b.art_id
                && (a.duration - b.duration).abs() < 0.5
                && (a.position_now() - b.position).abs() < 2.0
        }
        _ => false,
    }
}

#[cfg(windows)]
fn read(s: &Session, last_key: &mut String, art_id: &mut u64, state: &Arc<Mutex<Option<NowPlaying>>>) -> Result<NowPlaying> {
    let props = s.TryGetMediaPropertiesAsync()?.get()?;
    let title = props.Title()?.to_string();
    let artist = props.Artist()?.to_string();
    let album = props.AlbumTitle().map(|h| h.to_string()).unwrap_or_default();
    let app = s.SourceAppUserModelId()?.to_string();
    let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing;

    let key = format!("{app}\u{1}{title}\u{1}{artist}");
    let art = if key == *last_key {
        state.lock().unwrap().as_ref().and_then(|n| n.art.clone())
    } else {
        *last_key = key;
        *art_id += 1;
        read_thumb(&props).ok().flatten()
    };

    let (position, duration) = timeline(s, playing).unwrap_or((0.0, 0.0));
    Ok(NowPlaying { title, artist, album, app, playing, art, art_id: *art_id, position, duration, anchor: Some(std::time::Instant::now()) })
}

#[cfg(windows)]
/// (posição atual, duração) em segundos. A posição que o Windows informa é a da
/// última atualização do app; somamos o tempo desde então se estiver tocando.
fn timeline(s: &Session, playing: bool) -> Result<(f64, f64)> {
    let t = s.GetTimelineProperties()?;
    let start = t.StartTime()?.Duration;
    let end = t.EndTime()?.Duration;
    let pos = t.Position()?.Duration;
    let updated = t.LastUpdatedTime()?.UniversalTime;
    let now = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    let now = ((now.dwHighDateTime as i64) << 32) | now.dwLowDateTime as i64;
    let extra = if playing && updated > 0 { (now - updated).clamp(0, 24 * 3600 * 10_000_000) } else { 0 };
    let dur = (end - start).max(0) as f64 / 1e7;
    let p = ((pos - start + extra).max(0)) as f64 / 1e7;
    Ok((if dur > 0.0 { p.min(dur) } else { p }, dur))
}

#[cfg(windows)]
fn read_thumb(props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties) -> Result<Option<Arc<Vec<u8>>>> {
    let Ok(thumb) = props.Thumbnail() else { return Ok(None) };
    let stream = thumb.OpenReadAsync()?.get()?;
    let size = stream.Size()? as u32;
    if size == 0 || size > 16 * 1024 * 1024 {
        return Ok(None);
    }
    let reader = DataReader::CreateDataReader(&stream)?;
    reader.LoadAsync(size)?.get()?;
    let mut buf = vec![0u8; size as usize];
    reader.ReadBytes(&mut buf)?;
    Ok(Some(Arc::new(buf)))
}

#[cfg(windows)]
/// `ilhota --media-test`: mostra no console o que o Windows informa sobre a mídia.
pub fn debug(dump_art: Option<&str>) -> Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mgr = Manager::RequestAsync()?.get()?;
    let sessions = mgr.GetSessions()?;
    println!("sessões: {}", sessions.Size()?);
    for s in &sessions {
        println!("  - {}", s.SourceAppUserModelId()?);
    }
    match mgr.GetCurrentSession() {
        Ok(s) => {
            println!("atual: {}", s.SourceAppUserModelId()?);
            let mut key = String::new();
            let mut id = 0;
            let st = Arc::new(Mutex::new(None));
            match read(&s, &mut key, &mut id, &st) {
                Ok(n) => {
                    println!(
                        "lido: título={:?} artista={:?} tocando={} capa={:?} bytes posição={:.1}s duração={:.1}s",
                        n.title,
                        n.artist,
                        n.playing,
                        n.art.as_ref().map(|a| a.len()),
                        n.position,
                        n.duration
                    );
                    if std::env::var_os("ILHOTA_LYRICS").is_some() {
                        let h = crate::lyrics::LyricsHandle::start(0);
                        h.request(crate::lyrics::Query { title: n.title.clone(), artist: n.artist.clone(), album: n.album.clone(), duration: n.duration });
                        for _ in 0..40 {
                            std::thread::sleep(std::time::Duration::from_millis(250));
                            if h.state.lock().unwrap().is_some() {
                                break;
                            }
                        }
                        let found = h.state.lock().unwrap().clone();
                        match found {
                            Some(l) => println!("letra: {} linhas sincronizadas; agora: {:?}", l.lines.len(), l.current(n.position).map(|i| l.lines[i].1.chars().take(30).collect::<String>())),
                            None => println!("letra: não encontrada"),
                        }
                    }
                    if let (Some(path), Some(art)) = (dump_art, n.art.as_ref()) {
                        let _ = std::fs::write(path, art.as_slice());
                        println!("capa salva em {path}");
                    }
                }
                Err(e) => println!("erro ao ler: {e:?}"),
            }
        }
        Err(e) => println!("sem sessão atual: {e:?}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn np(pos: f64, playing: bool) -> NowPlaying {
        NowPlaying { title: "a".into(), artist: "b".into(), app: "c".into(), playing, position: pos, duration: 200.0, anchor: Some(std::time::Instant::now()), ..Default::default() }
    }

    #[test]
    fn timeline_tick_is_not_a_change() {
        assert!(same_visible(&Some(np(10.0, true)), &Some(np(10.5, true))));
    }

    #[test]
    fn seek_and_pause_are_changes() {
        assert!(!same_visible(&Some(np(10.0, true)), &Some(np(60.0, true))));
        assert!(!same_visible(&Some(np(10.0, true)), &Some(np(10.0, false))));
        assert!(!same_visible(&None, &Some(np(0.0, true))));
    }
}
