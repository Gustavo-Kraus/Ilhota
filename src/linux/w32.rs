//! O pedacinho do Win32 que o app da ilha (`win_app`) usa, sobre o laço do Linux.
//! Assim a mesma ilha roda nos dois sistemas: aqui só existem os nomes, os timers,
//! a fila de avisos e as medidas de tela. Quem gira isso é `ilha.rs`.
#![allow(non_snake_case, non_camel_case_types, clippy::missing_safety_doc)]

pub use crate::platform::{LocalTime as SYSTEMTIME, WM_APP};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct HWND(pub *mut std::ffi::c_void);
impl Default for HWND {
    fn default() -> Self {
        HWND(std::ptr::null_mut())
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct WPARAM(pub usize);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct LPARAM(pub isize);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct LRESULT(pub isize);
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

// ---------- mensagens ----------

pub const WM_DESTROY: u32 = 0x0002;
pub const WM_KILLFOCUS: u32 = 0x0008;
pub const WM_SETTINGCHANGE: u32 = 0x001A;
pub const WM_MOUSEACTIVATE: u32 = 0x0021;
pub const WM_ENDSESSION: u32 = 0x0016;
pub const WM_DISPLAYCHANGE: u32 = 0x007E;
pub const WM_KEYDOWN: u32 = 0x0100;
pub const WM_CHAR: u32 = 0x0102;
pub const WM_TIMER: u32 = 0x0113;
pub const WM_MOUSEMOVE: u32 = 0x0200;
pub const WM_LBUTTONDOWN: u32 = 0x0201;
pub const WM_LBUTTONUP: u32 = 0x0202;
pub const WM_RBUTTONUP: u32 = 0x0205;
pub const WM_MOUSEWHEEL: u32 = 0x020A;
pub const WM_CAPTURECHANGED: u32 = 0x0215;
pub const WM_DPICHANGED: u32 = 0x02E0;
pub const WM_HOTKEY: u32 = 0x0312;
pub const WM_CONTEXTMENU: u32 = 0x007B;
pub const MA_ACTIVATE: u32 = 1;
pub const MA_NOACTIVATE: u32 = 3;

pub unsafe fn PostMessageW(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Result<()> {
    crate::platform::post(h.0 as isize, msg, wp.0, lp.0);
    Ok(())
}

// ---------- timers ----------

struct Timer {
    id: usize,
    cada: Duration,
    vence: Instant,
}
static TIMERS: Mutex<Vec<Timer>> = Mutex::new(Vec::new());

/// Repete a cada `ms` até o `KillTimer`; o mesmo id recomeça a contagem.
pub unsafe fn SetTimer(_: HWND, id: usize, ms: u32, _: Option<()>) -> usize {
    let cada = Duration::from_millis(ms.max(10) as u64);
    let mut t = TIMERS.lock().unwrap();
    t.retain(|t| t.id != id);
    t.push(Timer { id, cada, vence: Instant::now() + cada });
    id
}

pub unsafe fn KillTimer(_: HWND, id: usize) -> Result<()> {
    TIMERS.lock().unwrap().retain(|t| t.id != id);
    Ok(())
}

/// Timers vencidos agora (já rearmados, sem acumular atraso).
pub fn vencidos() -> Vec<usize> {
    let agora = Instant::now();
    let mut v = Vec::new();
    for t in TIMERS.lock().unwrap().iter_mut().filter(|t| t.vence <= agora) {
        t.vence = agora + t.cada;
        v.push(t.id);
    }
    v
}

/// Quanto falta para o próximo.
pub fn proximo() -> Option<Duration> {
    let agora = Instant::now();
    TIMERS.lock().unwrap().iter().map(|t| t.vence.saturating_duration_since(agora)).min()
}

pub unsafe fn GetLocalTime() -> SYSTEMTIME {
    crate::platform::local_time()
}

// ---------- o que é da janela: quem faz é `ilha.rs` ----------

pub unsafe fn GetDpiForWindow(_: HWND) -> u32 {
    (super::ilha::escala() * 96.0).round() as u32
}
/// Ponteiro em pixels da tela (longe de tudo quando não está em cima da ilha).
pub unsafe fn GetCursorPos(p: &mut POINT) -> Result<()> {
    *p = super::ilha::ponteiro();
    Ok(())
}
/// O Wayland já prende o ponteiro à janela enquanto o botão está apertado.
pub unsafe fn SetCapture(_: HWND) {}
pub unsafe fn ReleaseCapture() -> Result<()> {
    Ok(())
}
pub unsafe fn DestroyWindow(_: HWND) -> Result<()> {
    super::ilha::sair();
    Ok(())
}
pub unsafe fn PostQuitMessage(_: i32) {}
pub unsafe fn DefWindowProcW(_: HWND, _: u32, _: WPARAM, _: LPARAM) -> LRESULT {
    LRESULT(0)
}
/// A ilha some e volta sozinha conforme `App::hidden`.
#[derive(Clone, Copy)]
pub struct SW_HIDE;
pub unsafe fn ShowWindow(_: HWND, _: SW_HIDE) {
    super::ilha::pintar();
}
pub unsafe fn GetForegroundWindow() -> HWND {
    HWND(super::ilha::ativa().map_or(0, |j| j.id as usize) as _)
}
pub unsafe fn GetWindowThreadProcessId(h: HWND, pid: Option<&mut u32>) -> u32 {
    if let Some(p) = pid {
        *p = super::ilha::janela(h.0 as usize as u32).map_or(0, |j| j.pid);
    }
    0
}
pub const MB_ICONASTERISK: u32 = 0x40;
pub unsafe fn MessageBeep(_: u32) -> Result<()> {
    super::som::campainha();
    Ok(())
}

// ---------- atalhos globais ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HOT_KEY_MODIFIERS(pub u32);
impl std::ops::BitOr for HOT_KEY_MODIFIERS {
    type Output = Self;
    fn bitor(self, o: Self) -> Self {
        Self(self.0 | o.0)
    }
}
impl std::ops::BitOrAssign for HOT_KEY_MODIFIERS {
    fn bitor_assign(&mut self, o: Self) {
        self.0 |= o.0;
    }
}
pub const MOD_ALT: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(1);
pub const MOD_CONTROL: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(2);
pub const MOD_SHIFT: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(4);
pub const MOD_WIN: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(8);
pub const MOD_NOREPEAT: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(0x4000);

pub unsafe fn RegisterHotKey(_: HWND, id: i32, m: HOT_KEY_MODIFIERS, vk: u32) -> Result<()> {
    if super::atalhos::registrar(id, super::ilha::nome_atalho(id), m.0 & 0xf, vk as u16) { Ok(()) } else { Err("em uso".into()) }
}
pub unsafe fn UnregisterHotKey(_: HWND, id: i32) -> Result<()> {
    super::atalhos::soltar(id);
    Ok(())
}

// ---------- teclas ----------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VIRTUAL_KEY(pub u16);
macro_rules! teclas { ($($n:ident = $v:expr),* $(,)?) => { $(pub const $n: VIRTUAL_KEY = VIRTUAL_KEY($v);)* } }
teclas! {
    VK_LBUTTON = 0x01, VK_BACK = 0x08, VK_TAB = 0x09, VK_RETURN = 0x0D, VK_SHIFT = 0x10, VK_CONTROL = 0x11, VK_MENU = 0x12,
    VK_ESCAPE = 0x1B, VK_SPACE = 0x20, VK_PRIOR = 0x21, VK_NEXT = 0x22, VK_END = 0x23, VK_HOME = 0x24,
    VK_LEFT = 0x25, VK_UP = 0x26, VK_RIGHT = 0x27, VK_DOWN = 0x28, VK_DELETE = 0x2E,
    VK_VOLUME_MUTE = 0xAD, VK_VOLUME_DOWN = 0xAE, VK_VOLUME_UP = 0xAF,
}

/// O que está apertado agora e onde está o ponteiro (em pixels da superfície).
#[derive(Clone, Copy, Default)]
pub struct Entrada {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub botao: bool,
    pub ponteiro: (i32, i32),
}
pub static ENTRADA: Mutex<Entrada> = Mutex::new(Entrada { shift: false, ctrl: false, alt: false, botao: false, ponteiro: (0, 0) });

/// Negativo = apertada, como no Windows.
pub unsafe fn GetKeyState(vk: i32) -> i16 {
    let e = *ENTRADA.lock().unwrap();
    let on = match vk as u16 {
        0x01 => e.botao,
        0x10 => e.shift,
        0x11 => e.ctrl,
        0x12 => e.alt,
        _ => false,
    };
    if on { i16::MIN } else { 0 }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn timer_repete_troca_e_para() {
        unsafe {
            let h = HWND::default();
            SetTimer(h, 9001, 5000, None);
            SetTimer(h, 9001, 10, None); // o mesmo id troca o prazo
            std::thread::sleep(Duration::from_millis(15));
            assert!(vencidos().contains(&9001));
            assert!(!vencidos().contains(&9001)); // rearmado, não vence de novo na hora
            std::thread::sleep(Duration::from_millis(15));
            assert!(vencidos().contains(&9001));
            KillTimer(h, 9001).unwrap();
            std::thread::sleep(Duration::from_millis(15));
            assert!(!vencidos().contains(&9001));
        }
    }
}
