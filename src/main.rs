#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Ilhota — notch / ilha dinâmica leve para Windows.
//!
//! Regra de ouro do consumo: nada de loop de render. A janela só redesenha quando
//! um evento muda o estado; o timer de animação existe só enquanto algo se move.

mod config;
mod media;
mod render;
mod stats;
mod tray;
mod ui;

use std::cell::RefCell;
use std::time::Instant;

use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_LAST_WRITE};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::Shell::{ShellExecuteW, SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::*;

use config::Config;
use media::{Cmd, Media, NowPlaying};
use render::Renderer;
use stats::Sampler;
use ui::{Action, Theme};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_FOREGROUND: u32 = WM_APP + 3;
const WM_CONFIG_CHANGED: u32 = WM_APP + 4;

const T_ANIM: usize = 1;
const T_HOVER: usize = 2;
const T_LEAVE: usize = 3;
const T_STATS: usize = 4;
const T_CONFIG: usize = 5;
const T_MINUTE: usize = 6;
const T_FG_RECHECK: usize = 7;

struct App {
    hwnd: HWND,
    cfg: Config,
    theme: Theme,
    r: Renderer,
    media: Media,
    now: Option<NowPlaying>,
    sampler: Sampler,
    // animação
    progress: f32,
    anim_from: f32,
    target: f32,
    anim_start: Instant,
    animating: bool,
    // ponteiro
    tracking: bool,
    hovering: bool,
    hovered: Option<Action>,
    hits: Vec<(render::Rect, Action)>,
    // posição
    win_x: i32,
    win_y: i32,
    hidden: bool,
    taskbar_created: u32,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static HWND_MAIN: RefCell<isize> = const { RefCell::new(0) };
}

fn ease_out_back(t: f32) -> f32 {
    let c1 = 1.2;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn clock() -> (u16, u16, u16, u16, u16) {
    let t = unsafe { GetLocalTime() };
    (t.wHour, t.wMinute, t.wDay, t.wMonth, t.wDayOfWeek)
}

impl App {
    fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd) as f32 / 96.0 }.max(1.0)
    }

    /// Calcula tamanho/posição da janela (cabe a ilha totalmente aberta) e aplica.
    fn layout(&mut self) {
        let s = self.scale();
        self.r.set_scale(s);
        let over = 1.08; // folga para o efeito de mola
        let w = (self.cfg.expanded_width.max(self.cfg.collapsed_width) * s * over).ceil() as i32 + 4;
        let top = if self.cfg.mode == config::Mode::Island { self.cfg.offset_y } else { 0.0 };
        let h = ((self.cfg.expanded_height.max(self.cfg.collapsed_height) * over + top) * s).ceil() as i32 + 4;
        let _ = self.r.resize(w, h);
        unsafe {
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let m = mi.rcMonitor;
            self.win_x = m.left + ((m.right - m.left) - w) / 2;
            self.win_y = m.top;
        }
    }

    fn paint(&mut self) {
        let now = self.now.clone();
        let stats = self.sampler.current;
        let frame = ui::Frame {
            cfg: &self.cfg,
            theme: &self.theme,
            progress: self.progress,
            peek_only: self.cfg.auto_hide && !self.hovering && self.progress <= 0.001 && !self.animating,
            media: now.as_ref(),
            stats: &stats,
            clock: clock(),
            hovered: self.hovered,
        };
        self.r.begin();
        self.hits = ui::draw(&mut self.r, &frame);
        if let Err(e) = self.r.present(self.hwnd, self.win_x, self.win_y) {
            eprintln!("present: {e:?}");
        }
    }

    fn animate_to(&mut self, target: f32) {
        if (self.target - target).abs() < f32::EPSILON && (self.animating || (self.progress - target).abs() < 0.001) {
            return;
        }
        self.anim_from = self.progress;
        self.target = target;
        self.anim_start = Instant::now();
        if !self.animating {
            self.animating = true;
            unsafe { SetTimer(self.hwnd, T_ANIM, 10, None) };
        }
        if target > 0.5 && self.cfg.modules.system {
            self.sampler.sample();
            unsafe { SetTimer(self.hwnd, T_STATS, 1000, None) };
        }
    }

    fn tick(&mut self) {
        let dur = self.cfg.animation_ms.max(1) as f32 / 1000.0;
        let t = (self.anim_start.elapsed().as_secs_f32() / dur).min(1.0);
        let e = if self.target > self.anim_from { ease_out_back(t) } else { ease_out_cubic(t) };
        self.progress = self.anim_from + (self.target - self.anim_from) * e;
        if t >= 1.0 {
            self.progress = self.target;
            self.animating = false;
            unsafe {
                let _ = KillTimer(self.hwnd, T_ANIM);
                if self.target < 0.5 {
                    let _ = KillTimer(self.hwnd, T_STATS);
                }
            }
        }
        self.paint();
    }

    fn reload_config(&mut self) {
        let (cfg, err) = config::load();
        if let Some(e) = err {
            eprintln!("config: {e}");
        }
        self.theme = Theme::from(&cfg);
        self.r.set_font(&cfg.font_family);
        self.cfg = cfg;
        self.layout();
        self.check_fullscreen();
        self.paint();
    }

    fn schedule_minute(&self) {
        let t = unsafe { GetLocalTime() };
        let ms = (60 - t.wSecond as u32) * 1000 - t.wMilliseconds as u32 + 50;
        unsafe { SetTimer(self.hwnd, T_MINUTE, ms, None) };
    }

    fn check_fullscreen(&mut self) {
        let hide = self.cfg.hide_in_fullscreen && is_fullscreen(self.hwnd);
        if hide != self.hidden {
            self.hidden = hide;
            unsafe {
                let _ = ShowWindow(self.hwnd, if hide { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
        }
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        if !self.tracking {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking = true;
        }
        if !self.hovering {
            self.hovering = true;
            unsafe {
                let _ = KillTimer(self.hwnd, T_LEAVE);
                SetTimer(self.hwnd, T_HOVER, self.cfg.hover_delay_ms.max(1), None);
            }
            if self.cfg.auto_hide && self.progress < 0.01 {
                self.paint(); // sai do modo invisível e mostra a pílula
            }
        } else {
            unsafe {
                let _ = KillTimer(self.hwnd, T_LEAVE);
            }
        }
        let h = self.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a);
        if h != self.hovered {
            self.hovered = h;
            if !self.animating {
                self.paint();
            }
        }
    }

    fn mouse_leave(&mut self) {
        self.tracking = false;
        self.hovering = false;
        self.hovered = None;
        unsafe {
            let _ = KillTimer(self.hwnd, T_HOVER);
            SetTimer(self.hwnd, T_LEAVE, self.cfg.leave_delay_ms.max(1), None);
        }
    }

    fn click(&mut self, x: f32, y: f32) {
        if let Some((_, a)) = self.hits.iter().find(|(r, _)| r.contains(x, y)) {
            self.media.send(match a {
                Action::Prev => Cmd::Prev,
                Action::TogglePlay => Cmd::TogglePlay,
                Action::Next => Cmd::Next,
            });
        } else if self.progress < 0.5 {
            self.animate_to(1.0);
        }
    }
}

fn is_fullscreen(own: HWND) -> bool {
    unsafe {
        if let Ok(st) = SHQueryUserNotificationState() {
            if st == QUNS_RUNNING_D3D_FULL_SCREEN || st == QUNS_PRESENTATION_MODE {
                return true;
            }
            let _ = QUNS_BUSY;
        }
        let fg = GetForegroundWindow();
        if fg.0.is_null() || fg == own {
            return false;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, &mut cls) as usize;
        let cls = String::from_utf16_lossy(&cls[..n]);
        if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return false;
        }
        let mut wr = RECT::default();
        if GetWindowRect(fg, &mut wr).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if mon != primary {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let m = mi.rcMonitor;
        wr.left <= m.left && wr.top <= m.top && wr.right >= m.right && wr.bottom >= m.bottom
    }
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let h = HWND_MAIN.with(|h| *h.borrow());
    let _ = PostMessageW(HWND(h as _), WM_FOREGROUND, WPARAM(0), LPARAM(0));
}

fn watch_config(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("config-watch".into()).spawn(move || unsafe {
        let dir = HSTRING::from(config::dir().as_os_str());
        let Ok(h) = FindFirstChangeNotificationW(&dir, false, FILE_NOTIFY_CHANGE_LAST_WRITE) else { return };
        loop {
            WaitForSingleObject(h, INFINITE);
            let _ = PostMessageW(HWND(raw as _), WM_CONFIG_CHANGED, WPARAM(0), LPARAM(0));
            if FindNextChangeNotification(h).is_err() {
                return;
            }
        }
    });
}

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None, // reentrância (mensagem enviada durante outra): ignora
    })
}

fn xy(l: LPARAM) -> (f32, f32) {
    ((l.0 & 0xffff) as i16 as f32, ((l.0 >> 16) & 0xffff) as i16 as f32)
}

fn open(path: &std::path::Path) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path.as_os_str()), None, None, SW_SHOWNORMAL);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            with_app(|a| a.mouse_move(x, y));
        }
        WM_MOUSELEAVE => {
            with_app(|a| a.mouse_leave());
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            with_app(|a| a.click(x, y));
        }
        WM_TIMER => {
            let id = wp.0;
            with_app(|a| match id {
                T_ANIM => a.tick(),
                T_HOVER => {
                    let _ = KillTimer(hwnd, T_HOVER);
                    a.animate_to(1.0);
                }
                T_LEAVE => {
                    let _ = KillTimer(hwnd, T_LEAVE);
                    a.animate_to(0.0);
                    if a.cfg.auto_hide {
                        a.paint();
                    }
                }
                T_STATS => {
                    a.sampler.sample();
                    if !a.animating {
                        a.paint();
                    }
                }
                T_CONFIG => {
                    let _ = KillTimer(hwnd, T_CONFIG);
                    a.reload_config();
                }
                T_MINUTE => {
                    a.schedule_minute();
                    if !a.animating {
                        a.paint();
                    }
                }
                T_FG_RECHECK => {
                    let _ = KillTimer(hwnd, T_FG_RECHECK);
                    a.check_fullscreen();
                }
                _ => {}
            });
        }
        media::WM_MEDIA => {
            with_app(|a| {
                let n = a.media.state.lock().unwrap().clone();
                if n.as_ref().map(|m| m.art_id) != a.now.as_ref().map(|m| m.art_id) && n.as_ref().and_then(|m| m.art.as_ref()).is_none() {
                    a.r.clear_image();
                }
                a.now = n;
                if !a.animating {
                    a.paint();
                }
            });
        }
        WM_FOREGROUND => {
            with_app(|a| {
                a.check_fullscreen();
                // jogos costumam virar tela cheia logo depois de ganhar o foco
                SetTimer(hwnd, T_FG_RECHECK, 1500, None);
            });
        }
        WM_CONFIG_CHANGED => {
            SetTimer(hwnd, T_CONFIG, 200, None);
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
            with_app(|a| {
                a.layout();
                a.paint();
            });
        }
        tray::WM_TRAY => {
            let ev = (lp.0 & 0xffff) as u32;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP || ev == WM_CONTEXTMENU {
                match tray::menu(hwnd) {
                    tray::CMD_EDIT => open(&config::path()),
                    tray::CMD_FOLDER => open(&config::dir()),
                    tray::CMD_RELOAD => {
                        with_app(|a| a.reload_config());
                    }
                    tray::CMD_QUIT => {
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
        }
        WM_DESTROY => {
            tray::remove(hwnd);
            PostQuitMessage(0);
        }
        _ => {
            let tc = with_app(|a| a.taskbar_created).unwrap_or(0);
            if tc != 0 && msg == tc {
                tray::add(hwnd); // o Explorer reiniciou
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
    }
    LRESULT(0)
}

/// `ilhota --snapshot <pasta>`: desenha alguns estados em PNG, sem janela.
fn snapshot(dir: &str) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let cfg = Config::default();
    let theme = Theme::from(&cfg);
    let s = 1.5;
    let w = (cfg.expanded_width * s * 1.08) as i32 + 40;
    let h = ((cfg.expanded_height * 1.08 + cfg.offset_y) * s) as i32 + 40;
    let mut r = Renderer::new(w, h, s, &cfg.font_family)?;
    let song = NowPlaying {
        title: "Uma música com um nome bem comprido para testar o corte".into(),
        artist: "Artista Exemplo".into(),
        app: "Spotify.exe".into(),
        playing: true,
        art: None,
        art_id: 0,
    };
    let mut st = stats::Snapshot { cpu: 0.23, ram: 0.61, ..Default::default() };
    st.battery = Some(stats::Battery { percent: 82, charging: false });
    let cases: [(&str, f32, bool); 5] = [("1-fechada-relogio", 0.0, false), ("2-fechada-musica", 0.0, true), ("3-meio", 0.5, true), ("4-aberta-musica", 1.0, true), ("5-aberta-relogio", 1.0, false)];
    for (name, p, with_song) in cases {
        let frame = ui::Frame {
            cfg: &cfg,
            theme: &theme,
            progress: p,
            peek_only: false,
            media: if with_song { Some(&song) } else { None },
            stats: &st,
            clock: (14, 37, 2, 12, 3),
            hovered: if p == 1.0 { Some(Action::TogglePlay) } else { None },
        };
        r.begin();
        r.round_rect(render::Rect::new(0.0, 0.0, w as f32, h as f32), 0.0, 0.0, [0.32, 0.38, 0.48, 1.0]);
        ui::draw(&mut r, &frame);
        r.save_png(&format!("{dir}/{name}.png"))?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("--media-test") {
        return media::debug();
    }
    if args.len() >= 3 && args[1] == "--snapshot" {
        return snapshot(&args[2]);
    }
    unsafe {
        let _mutex = CreateMutexW(None, true, w!("Local\\Ilhota.Instancia"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(()); // já está rodando
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;

        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("IlhotaWindow"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("IlhotaWindow"),
            w!("Ilhota"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            hinst,
            None,
        )?;
        HWND_MAIN.with(|h| *h.borrow_mut() = hwnd.0 as isize);

        let (cfg, err) = config::load();
        if let Some(e) = err {
            eprintln!("config: {e}");
        }
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let r = Renderer::new(1, 1, scale, &cfg.font_family)?;
        let media = Media::start(hwnd);
        let app = App {
            hwnd,
            theme: Theme::from(&cfg),
            cfg,
            r,
            media,
            now: None,
            sampler: Sampler::default(),
            progress: 0.0,
            anim_from: 0.0,
            target: 0.0,
            anim_start: Instant::now(),
            animating: false,
            tracking: false,
            hovering: false,
            hovered: None,
            hits: Vec::new(),
            win_x: 0,
            win_y: 0,
            hidden: false,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        with_app(|a| {
            a.layout();
            a.paint();
            a.schedule_minute();
            a.check_fullscreen();
        });
        if !with_app(|a| a.hidden).unwrap_or(false) {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }

        tray::add(hwnd);
        watch_config(hwnd);
        let _hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        APP.with(|a| a.borrow_mut().take());
    }
    Ok(())
}
