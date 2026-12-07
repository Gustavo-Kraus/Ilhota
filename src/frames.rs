//! Relógio de quadros preso ao vsync do monitor.
//!
//! O `SetTimer` do Windows só acorda de 15,6 em 15,6 ms, então animação feita
//! com ele treme e não passa de ~64 quadros/s. Aqui uma thread espera o próximo
//! quadro da tela (`DwmFlush`) e avisa a janela com `WM_FRAME`, no máximo
//! `fps` vezes por segundo. Sem nada animando, a thread dorme (CPU zero).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::thread::{self, Thread};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_FRAME: u32 = WM_APP + 60;

struct Shared {
    on: AtomicBool,
    /// Já tem um WM_FRAME na fila: não empilha outro.
    pending: AtomicBool,
    fps: AtomicU32,
}

/// Um quadro chega na janela enquanto ela está ocupada (o `ShellExecute` do
/// recorte processa mensagens no meio) é descartado sem `handled()`. Sem isso
/// o `pending` ficava preso e a animação parava de vez: a ilha não fechava e
/// nem redesenhava. Quadro na fila há tempo demais = perdido, manda outro.
const STUCK: Duration = Duration::from_millis(500);

fn should_post(pending: bool, since_last: Duration) -> bool {
    !pending || since_last >= STUCK
}

pub struct Frames {
    shared: Arc<Shared>,
    thread: Thread,
}

impl Frames {
    pub fn new(hwnd: HWND, fps: u32) -> Frames {
        let shared = Arc::new(Shared { on: AtomicBool::new(false), pending: AtomicBool::new(false), fps: AtomicU32::new(fps) });
        let s = shared.clone();
        let raw = hwnd.0 as isize;
        let t = thread::Builder::new()
            .name("quadros".into())
            .spawn(move || {
                let mut last = Instant::now();
                loop {
                    if !s.on.load(Ordering::Acquire) {
                        thread::park();
                        continue;
                    }
                    // espera o próximo quadro da tela; sem DWM, dorme o equivalente
                    if unsafe { DwmFlush() }.is_err() {
                        thread::sleep(Duration::from_millis(8));
                    }
                    let fps = s.fps.load(Ordering::Relaxed).clamp(15, 360);
                    // folga de 1,5 ms para um quadro de 60 Hz não cair no seguinte
                    let gap = Duration::from_secs_f64(1.0 / fps as f64).saturating_sub(Duration::from_micros(1500));
                    if last.elapsed() < gap {
                        continue;
                    }
                    let was = s.pending.swap(true, Ordering::AcqRel);
                    if should_post(was, last.elapsed()) {
                        last = Instant::now();
                        unsafe {
                            let _ = PostMessageW(HWND(raw as _), WM_FRAME, WPARAM(0), LPARAM(0));
                        }
                    }
                }
            })
            .expect("thread de quadros");
        Frames { shared, thread: t.thread().clone() }
    }

    pub fn set_fps(&self, fps: u32) {
        self.shared.fps.store(fps, Ordering::Relaxed);
    }

    /// Liga/desliga os quadros.
    pub fn run(&self, on: bool) {
        if self.shared.on.swap(on, Ordering::AcqRel) != on && on {
            self.thread.unpark();
        }
    }

    /// Chamar ao tratar o WM_FRAME, para liberar o próximo.
    pub fn handled(&self) {
        self.shared.pending.store(false, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quadro_preso_e_reenviado() {
        assert!(should_post(false, Duration::ZERO));
        assert!(!should_post(true, Duration::from_millis(16)));
        assert!(should_post(true, Duration::from_millis(600)));
    }
}
