//! Câmera e microfone em uso (os pontinhos da ilha).
//!
//! Microfone: quem grava, pelo servidor de som (`som.rs`). Câmera: o kernel avisa quando
//! alguém abre ou fecha `/dev/video*` e só então se procura o dono em /proc.

use super::w32::HWND;
use crate::platform::{post, WM_APP};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub const WM_PRIVACY: u32 = WM_APP + 61;

#[derive(Clone, Default, PartialEq, Debug)]
pub struct InUse {
    pub cam: Vec<String>,
    pub mic: Vec<String>,
}

pub struct Privacy {
    pub state: Arc<Mutex<InUse>>,
}

static ESTADO: OnceLock<Arc<Mutex<InUse>>> = OnceLock::new();

impl Privacy {
    pub fn start(_: HWND) -> Privacy {
        super::som::ligar();
        let state = ESTADO.get_or_init(|| Arc::new(Mutex::new(InUse { cam: cameras(), mic: super::som::gravando() }))).clone();
        let videos = videos();
        let v: Vec<_> = videos.iter().map(|p| p.as_path()).collect();
        // shortcut: câmera USB ligada depois não é vigiada até reabrir a ilha, vigiar /dev se fizer falta
        super::inotify::vigiar("camera", &v, libc::IN_OPEN | libc::IN_CLOSE, || {
            std::thread::sleep(Duration::from_millis(250)); // quem abre costuma abrir e fechar várias vezes
            mudou();
            true
        });
        Privacy { state }
    }
}

/// Relê e avisa a ilha se mudou.
pub(super) fn mudou() {
    let Some(e) = ESTADO.get() else { return };
    let novo = InUse { cam: cameras(), mic: super::som::gravando() };
    let mut g = e.lock().unwrap();
    if *g != novo {
        *g = novo;
        post(0, WM_PRIVACY, 0, 0);
    }
}

fn videos() -> Vec<std::path::PathBuf> {
    std::fs::read_dir("/dev").into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("video"))).collect()
}

/// Programas do usuário com um `/dev/video*` aberto.
fn cameras() -> Vec<String> {
    let mut out = Vec::new();
    if videos().is_empty() {
        return out;
    }
    for p in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !p.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let abertos = std::fs::read_dir(p.path().join("fd")).into_iter().flatten().flatten();
        if abertos.filter_map(|f| std::fs::read_link(f.path()).ok()).any(|l| l.to_string_lossy().starts_with("/dev/video")) {
            let nome = std::fs::read_to_string(p.path().join("comm")).unwrap_or_default().trim().to_string();
            // o WirePlumber só confere as câmeras; quem usa pelo PipeWire aparece como "pipewire"
            if nome != "wireplumber" && !out.contains(&nome) {
                out.push(nome);
            }
        }
    }
    out
}

pub fn pretty(id: &str) -> String {
    id.to_string()
}
