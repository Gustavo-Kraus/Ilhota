//! Ritmo da animação. No Windows uma thread segue o DWM; aqui quem dá o ritmo é o próprio
//! compositor, e isto só guarda se a animação está ligada e o limite de quadros.

use super::w32::HWND;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

pub const WM_FRAME: u32 = crate::platform::WM_APP + 60;

static LIGADO: AtomicBool = AtomicBool::new(false);
static FPS: AtomicU32 = AtomicU32::new(60);

pub struct Frames;

impl Frames {
    pub fn new(_: HWND, fps: u32) -> Frames {
        FPS.store(fps, Relaxed);
        Frames
    }
    pub fn set_fps(&self, fps: u32) {
        FPS.store(fps, Relaxed);
    }
    pub fn run(&self, on: bool) {
        LIGADO.store(on, Relaxed);
        if on {
            super::ilha::pintar();
        }
    }
    pub fn handled(&self) {}
}

pub fn ligado() -> bool {
    LIGADO.load(Relaxed)
}

/// Quanto falta para o próximo quadro permitido; zero = já pode.
pub fn falta(ultimo: Instant) -> Duration {
    let fps = FPS.load(Relaxed).clamp(15, 360);
    // folga: num monitor de 60 Hz, pedir 60 não pode cair para 30
    Duration::from_secs_f64(1.0 / fps as f64).saturating_sub(Duration::from_millis(2)).saturating_sub(ultimo.elapsed())
}
