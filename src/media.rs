//! "Tocando agora" de qualquer app (Spotify, navegador, etc.) pelo
//! Global System Media Transport Controls do Windows. Roda numa thread MTA própria;
//! tudo é por evento, sem polling.

use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

use windows::core::Result;
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_MEDIA: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    pub title: String,
    pub artist: String,
    pub app: String,
    pub playing: bool,
    /// Bytes da capa (PNG/JPEG), decodificados na thread da UI.
    pub art: Option<Arc<Vec<u8>>>,
    /// Muda quando a capa muda, para a UI saber quando redecodificar.
    pub art_id: u64,
}

pub enum Cmd {
    Refresh,
    Rebind,
    TogglePlay,
    Next,
    Prev,
}

#[derive(Clone)]
pub struct Media {
    tx: Sender<Cmd>,
    pub state: Arc<Mutex<Option<NowPlaying>>>,
}

impl Media {
    pub fn start(hwnd: HWND) -> Media {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(None));
        let m = Media { tx: tx.clone(), state: state.clone() };
        let hwnd_raw = hwnd.0 as isize;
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

    let mut hooked: HashSet<String> = HashSet::new();
    let mut session: Option<Session> = None;
    let mut last_art_key = String::new();
    let mut art_id = 0u64;
    let mut pending = Some(Cmd::Rebind);

    loop {
        let cmd = match pending.take() {
            Some(c) => c,
            None => match rx.recv() {
                Ok(c) => c,
                Err(_) => return Ok(()),
            },
        };
        match cmd {
            Cmd::Rebind => {
                session = mgr.GetCurrentSession().ok();
                if let Some(s) = &session {
                    let id = s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
                    if hooked.insert(id) {
                        let t1 = tx.clone();
                        let _ = s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = t1.send(Cmd::Refresh);
                            Ok(())
                        }));
                        let t2 = tx.clone();
                        let _ = s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                            let _ = t2.send(Cmd::Refresh);
                            Ok(())
                        }));
                    }
                }
                pending = Some(Cmd::Refresh);
                continue;
            }
            Cmd::Refresh => {
                // Junta rajadas de eventos (é comum chegarem vários de uma vez).
                while let Ok(c) = rx.try_recv() {
                    if matches!(c, Cmd::Rebind) {
                        pending = Some(Cmd::Rebind);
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
                    let changed = *g != np;
                    *g = np;
                    changed
                };
                if changed {
                    unsafe {
                        let _ = PostMessageW(HWND(hwnd as _), WM_MEDIA, WPARAM(0), LPARAM(0));
                    }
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
        }
    }
}

fn read(s: &Session, last_key: &mut String, art_id: &mut u64, state: &Arc<Mutex<Option<NowPlaying>>>) -> Result<NowPlaying> {
    let props = s.TryGetMediaPropertiesAsync()?.get()?;
    let title = props.Title()?.to_string();
    let artist = props.Artist()?.to_string();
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

    Ok(NowPlaying { title, artist, app, playing, art, art_id: *art_id })
}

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

/// `ilhota --media-test`: mostra no console o que o Windows informa sobre a mídia.
pub fn debug() -> Result<()> {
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
                Ok(n) => println!("lido: título={:?} artista={:?} tocando={} capa={:?} bytes", n.title, n.artist, n.playing, n.art.as_ref().map(|a| a.len())),
                Err(e) => println!("erro ao ler: {e:?}"),
            }
        }
        Err(e) => println!("sem sessão atual: {e:?}"),
    }
    Ok(())
}
