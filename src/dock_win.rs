//! Janela da dock no Windows: apps fixados e abertos, lupa no hover, cliques
//! (abrir, trazer para frente, minimizar, alternar janelas), menu do botão
//! direito, reservar o espaço embaixo (como a barra de tarefas) e esconder
//! sozinha / em tela cheia.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, TrackMouseEvent, KEYEVENTF_KEYUP, TME_LEAVE, TRACKMOUSEEVENT, VK_MENU};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::Config;
use crate::dock::{self, Kind, Metrics, ViewItem};
use crate::render::{Rect, Renderer};

/// Para a janela principal: wp 1 = abrir o lançador, 2 = configurações da dock.
pub const WM_DOCK: u32 = WM_APP + 77;
const WM_APPBAR: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;

const T_ANIM: usize = 1;
const T_REFRESH: usize = 2;
const T_EDGE: usize = 3;

struct App {
    /// Caminho em minúsculas (ou "uwp:título").
    key: String,
    /// O que abrir (exe ou atalho); vazio = não dá para abrir de novo.
    path: String,
    name: String,
    pinned: bool,
    wins: Vec<HWND>,
    launched: Option<Instant>,
}

struct Dock {
    hwnd: HWND,
    main: HWND,
    r: Renderer,
    cfg: Config,
    scale: f32,
    apps: Vec<App>,
    /// Tamanho atual de cada posição (anima até o alvo).
    cur: Vec<f32>,
    mouse: Option<(f32, f32)>,
    pressed: Option<usize>,
    rects: Vec<Rect>,
    bar: Rect,
    size: (i32, i32),
    pos: (i32, i32),
    last: Instant,
    anim: bool,
    appbar: bool,
    /// Escondida porque tem algo em tela cheia.
    fullscreen: bool,
    /// Esconder sozinha: quanto já desceu (px) e se deve aparecer.
    drop: f32,
    reveal: bool,
    left_at: Option<Instant>,
    tried: HashSet<String>,
    /// Linha de baixo da área da dock (px de tela) e o retângulo do monitor.
    floor: i32,
    mon: RECT,
}

thread_local! {
    static DOCK: RefCell<Option<Dock>> = const { RefCell::new(None) };
}

fn with<R>(f: impl FnOnce(&mut Dock) -> R) -> Option<R> {
    DOCK.with(|d| match d.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

/// Liga, desliga ou atualiza a dock com a config nova.
pub fn configure(main: HWND, cfg: &Config) {
    let exists = DOCK.with(|d| d.borrow().is_some());
    if !cfg.dock {
        if exists {
            shutdown();
        }
        return;
    }
    if !exists {
        if let Err(e) = create(main, cfg) {
            crate::log(&format!("dock: {e}"));
        }
        return;
    }
    with(|d| {
        d.cfg = cfg.clone();
        d.tried.clear();
        d.refresh();
        d.place();
        d.paint();
    });
}

/// Tira a dock (e devolve o espaço reservado).
pub fn shutdown() {
    let d = DOCK.with(|d| d.borrow_mut().take());
    if let Some(d) = d {
        unsafe {
            if d.appbar {
                let mut abd = appbar_data(d.hwnd);
                SHAppBarMessage(ABM_REMOVE, &mut abd);
            }
            let _ = DestroyWindow(d.hwnd);
        }
    }
}

fn create(main: HWND, cfg: &Config) -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)?.into();
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hinst, lpszClassName: w!("IlhotaDock"), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&wc);
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(ex, w!("IlhotaDock"), w!("Ilhota Dock"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None)?;
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let r = Renderer::new(10, 10, scale, &cfg.font_family)?;
        let d = Dock {
            hwnd,
            main,
            r,
            cfg: cfg.clone(),
            scale,
            apps: Vec::new(),
            cur: Vec::new(),
            mouse: None,
            pressed: None,
            rects: Vec::new(),
            bar: Rect::new(0.0, 0.0, 0.0, 0.0),
            size: (0, 0),
            pos: (0, 0),
            last: Instant::now(),
            anim: false,
            appbar: false,
            fullscreen: false,
            drop: 0.0,
            reveal: false,
            left_at: None,
            tried: HashSet::new(),
            floor: 0,
            mon: RECT::default(),
        };
        DOCK.with(|x| *x.borrow_mut() = Some(d));
        with(|d| {
            d.refresh();
            d.drop = if d.cfg.dock_autohide { d.hidden_drop() } else { 0.0 };
            d.place();
            d.paint();
        });
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, T_REFRESH, 1000, None);
        SetTimer(hwnd, T_EDGE, 120, None);
    }
    Ok(())
}

fn appbar_data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: hwnd, uCallbackMessage: WM_APPBAR, uEdge: ABE_BOTTOM, ..Default::default() }
}

fn norm(p: &str) -> String {
    p.trim().trim_matches('"').replace('/', "\\").to_lowercase()
}

/// Fixados da config ("C:\...\app.exe|C:\...\atalho.lnk").
pub fn pins(s: &str) -> Vec<String> {
    s.split('|').map(|p| p.trim().trim_matches('"').to_string()).filter(|p| !p.is_empty()).collect()
}

/// Liga/desliga o fixado `path` na lista.
pub fn toggle_pin(list: &str, path: &str) -> String {
    let mut v = pins(list);
    let k = norm(path);
    if let Some(i) = v.iter().position(|p| norm(p) == k) {
        v.remove(i);
    } else {
        v.push(path.to_string());
    }
    v.join("|")
}

/// Destino de um atalho .lnk (para casar com o exe aberto).
fn lnk_target(path: &str) -> Option<String> {
    unsafe {
        let link: IShellLinkW = windows::Win32::System::Com::CoCreateInstance(&ShellLink, None, windows::Win32::System::Com::CLSCTX_INPROC_SERVER).ok()?;
        let pf: windows::Win32::System::Com::IPersistFile = link.cast().ok()?;
        pf.Load(&HSTRING::from(path), windows::Win32::System::Com::STGM_READ).ok()?;
        let mut buf = [0u16; 520];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
        (n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
    }
}

/// Nome bonito do programa ("Google Chrome"), da descrição do exe.
fn app_name(path: &str) -> String {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let stem = Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if path.to_lowercase().ends_with(".lnk") {
        return stem;
    }
    unsafe {
        let p = HSTRING::from(path);
        let n = GetFileVersionInfoSizeW(&p, None);
        if n > 0 {
            let mut buf = vec![0u8; n as usize];
            if GetFileVersionInfoW(&p, 0, n, buf.as_mut_ptr() as *mut _).is_ok() {
                let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
                let mut len = 0u32;
                let mut langs: Vec<String> = Vec::new();
                if VerQueryValueW(buf.as_ptr() as *const _, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() && len >= 4 {
                    let t = std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize);
                    for pair in t.chunks(2).filter(|c| c.len() == 2) {
                        langs.push(format!("{:04x}{:04x}", pair[0], pair[1]));
                    }
                }
                langs.extend(["040904b0".to_string(), "041604b0".to_string()]);
                for l in langs {
                    let q = HSTRING::from(format!("\\StringFileInfo\\{l}\\FileDescription"));
                    if VerQueryValueW(buf.as_ptr() as *const _, &q, &mut ptr, &mut len).as_bool() && len > 1 {
                        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize - 1));
                        let s = s.trim().to_string();
                        if !s.is_empty() && s.len() < 40 {
                            return s;
                        }
                    }
                }
            }
        }
    }
    let mut c = stem.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or(stem)
}

/// Ícone grande do arquivo (com transparência).
fn big_icon(path: &str, px: i32) -> Option<HBITMAP> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        item.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()
    }
}

fn window_icon(h: HWND) -> Option<HICON> {
    unsafe {
        let mut res = 0usize;
        for kind in [ICON_BIG, ICON_SMALL2] {
            if SendMessageTimeoutW(h, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG, 100, Some(&mut res)).0 != 0 && res != 0 {
                return Some(HICON(res as _));
            }
        }
        let c = GetClassLongPtrW(h, GCLP_HICON);
        (c != 0).then(|| HICON(c as _))
    }
}

fn activate(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        // o Windows só deixa trocar o foco logo depois de uma tecla: um Alt solto
        keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
        keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        let _ = SetForegroundWindow(h);
    }
}

fn launch(path: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), None, None, SW_SHOWNORMAL);
    }
}

impl Dock {
    fn metrics(&self) -> Metrics {
        Metrics::from(&self.cfg, self.scale)
    }

    /// Posições da dock agora (botão, fixados, divisória, abertos).
    fn kinds(&self) -> Vec<Kind> {
        let mut k = Vec::new();
        if self.cfg.dock_launcher {
            k.push(Kind::Start);
        }
        let pinned = self.apps.iter().filter(|a| a.pinned).count();
        let others = self.apps.len() - pinned;
        for _ in 0..pinned {
            k.push(Kind::App);
        }
        if others > 0 && (pinned > 0 || self.cfg.dock_launcher) {
            k.push(Kind::Sep);
        }
        for _ in 0..others {
            k.push(Kind::App);
        }
        k
    }

    /// Índice do app na posição `i` (None = botão ou divisória).
    fn app_at(&self, i: usize) -> Option<usize> {
        let kinds = self.kinds();
        if kinds.get(i) != Some(&Kind::App) {
            return None;
        }
        Some(kinds[..i].iter().filter(|k| **k == Kind::App).count())
    }

    /// Lê as janelas abertas e monta a lista. `true` se mudou.
    fn refresh(&mut self) -> bool {
        let live = crate::layouts::live_windows();
        let own = unsafe { GetWindowThreadProcessId(self.main, None) };
        let mut list: Vec<App> = Vec::new();
        for p in pins(&self.cfg.dock_apps) {
            let target = if p.to_lowercase().ends_with(".lnk") { lnk_target(&p).unwrap_or_default() } else { p.clone() };
            let key = if target.is_empty() { norm(&p) } else { norm(&target) };
            if list.iter().any(|a| a.key == key) {
                continue;
            }
            let old = self.apps.iter().find(|a| a.key == key);
            let name = old.map(|o| o.name.clone()).unwrap_or_else(|| app_name(&p));
            list.push(App { key, path: p, name, pinned: true, wins: Vec::new(), launched: old.and_then(|o| o.launched) });
        }
        for l in live {
            if unsafe { GetWindowThreadProcessId(l.hwnd, None) } == own {
                continue;
            }
            let uwp = l.exe.to_lowercase().ends_with("\\applicationframehost.exe");
            let key = if uwp { format!("uwp:{}", l.title.to_lowercase()) } else { norm(&l.exe) };
            if let Some(a) = list.iter_mut().find(|a| a.key == key) {
                a.wins.push(l.hwnd);
                continue;
            }
            if !self.cfg.dock_running {
                continue;
            }
            let old = self.apps.iter().find(|a| a.key == key);
            let name = if uwp { l.title.clone() } else { old.map(|o| o.name.clone()).unwrap_or_else(|| app_name(&l.exe)) };
            list.push(App { key, path: if uwp { String::new() } else { l.exe.clone() }, name, pinned: false, wins: vec![l.hwnd], launched: None });
        }
        // abertos não fixados: a ordem de antes (não pula quando troca o foco)
        let first = list.iter().position(|a| !a.pinned).unwrap_or(list.len());
        let order = |k: &str| self.apps.iter().position(|a| a.key == k).unwrap_or(usize::MAX);
        list[first..].sort_by_key(|a| order(&a.key));
        for a in list.iter_mut() {
            if !a.wins.is_empty() {
                a.launched = None;
            }
            if a.launched.is_some_and(|t| t.elapsed().as_secs_f32() > 8.0) {
                a.launched = None;
            }
        }
        let changed = list.len() != self.apps.len() || list.iter().zip(&self.apps).any(|(a, b)| a.key != b.key || a.wins.len() != b.wins.len() || a.name != b.name);
        self.apps = list;
        let n = self.kinds().len();
        if self.cur.len() != n {
            self.cur = vec![1.0; n];
        }
        // tela cheia (jogo, vídeo): some
        let fs = unsafe {
            let fg = GetForegroundWindow();
            let mut cls = [0u16; 32];
            let n = GetClassNameW(fg, &mut cls);
            let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
            let mut rc = RECT::default();
            !fg.is_invalid() && fg != self.hwnd && !["Progman", "WorkerW", "Shell_TrayWnd"].contains(&cls.as_str()) && GetWindowRect(fg, &mut rc).is_ok() && rc.left <= self.mon.left && rc.top <= self.mon.top && rc.right >= self.mon.right && rc.bottom >= self.mon.bottom && self.mon.right > self.mon.left
        };
        if fs != self.fullscreen {
            self.fullscreen = fs;
            unsafe {
                let _ = ShowWindow(self.hwnd, if fs { SW_HIDE } else { SW_SHOWNOACTIVATE });
            }
        }
        changed
    }

    fn hidden_drop(&self) -> f32 {
        let m = self.metrics();
        m.bar_h() + m.margin + 16.0 * self.scale
    }

    /// Tamanho e lugar da janela (e o espaço reservado embaixo).
    fn place(&mut self) {
        let m = self.metrics();
        unsafe {
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            self.mon = mi.rcMonitor;
            let reserve = self.cfg.dock_reserve && !self.cfg.dock_autohide;
            if reserve {
                let mut abd = appbar_data(self.hwnd);
                if !self.appbar {
                    SHAppBarMessage(ABM_NEW, &mut abd);
                    self.appbar = true;
                }
                let band = (m.bar_h() + m.margin * 2.0).ceil() as i32;
                abd.rc = RECT { left: mi.rcMonitor.left, right: mi.rcMonitor.right, bottom: mi.rcMonitor.bottom, top: mi.rcMonitor.bottom - band };
                SHAppBarMessage(ABM_QUERYPOS, &mut abd);
                abd.rc.top = abd.rc.bottom - band;
                SHAppBarMessage(ABM_SETPOS, &mut abd);
                self.floor = abd.rc.bottom;
            } else {
                if self.appbar {
                    let mut abd = appbar_data(self.hwnd);
                    SHAppBarMessage(ABM_REMOVE, &mut abd);
                    self.appbar = false;
                }
                self.floor = mi.rcWork.bottom;
            }
            let mw = mi.rcMonitor.right - mi.rcMonitor.left;
            let kinds = self.kinds();
            let w = (m.window_w(&kinds).ceil() as i32).min(mw).max(50);
            let h = m.window_h().ceil() as i32;
            let unmag: f32 = dock::layout(&kinds, &vec![1.0; kinds.len()], &m, 0.0, 0.0).1.w;
            let side = (m.margin.max(8.0 * self.scale)) as i32;
            let x = match self.cfg.dock_align.as_str() {
                "left" | "esquerda" => mi.rcMonitor.left + side - (w - unmag as i32) / 2,
                "right" | "direita" => mi.rcMonitor.right - side - unmag as i32 - (w - unmag as i32) / 2,
                _ => mi.rcMonitor.left + (mw - w) / 2,
            };
            let y = self.floor - h;
            if (w, h) != self.size {
                let _ = self.r.resize(w, h);
                self.size = (w, h);
            }
            self.pos = (x, y);
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        }
    }

    fn paint(&mut self) {
        if self.size.0 <= 0 {
            return;
        }
        let m = self.metrics();
        let theme = crate::ui::Theme::from(&self.cfg);
        // ícones que faltam
        let px = (m.icon * m.mag).ceil() as i32;
        for a in &self.apps {
            let key = format!("dock:{}", a.key);
            if self.r.has_image(&key) || self.tried.contains(&key) {
                continue;
            }
            self.tried.insert(key.clone());
            let target = if a.path.to_lowercase().ends_with(".lnk") { a.path.clone() } else { a.path.clone() };
            if !target.is_empty() {
                if let Some(b) = big_icon(&target, px.max(48)) {
                    self.r.add_hbitmap(&key, b);
                    continue;
                }
            }
            if let Some(h) = a.wins.first().and_then(|w| window_icon(*w)) {
                self.r.add_hicon(&key, h);
            }
        }
        // logo da Ilhota no botão do lançador
        if !self.r.has_image("dock:start") && !self.tried.contains("dock:start") {
            self.tried.insert("dock:start".into());
            if let Some(h) = crate::icon::hicon(px.max(48)) {
                self.r.add_hicon("dock:start", h);
                unsafe {
                    let _ = DestroyIcon(h);
                }
            }
        }
        let kinds = self.kinds();
        let mut items: Vec<ViewItem> = Vec::with_capacity(kinds.len());
        let mut ai = 0;
        for k in &kinds {
            match k {
                Kind::App => {
                    let a = &self.apps[ai];
                    ai += 1;
                    let hop = a.launched.map(|t| {
                        let s = t.elapsed().as_secs_f32();
                        if s > 6.0 { 0.0 } else { (s * std::f32::consts::PI * 1.6).sin().abs() * (-s * 0.35).exp() }
                    });
                    items.push(ViewItem { kind: Kind::App, name: a.name.clone(), icon: Some(format!("dock:{}", a.key)), open: a.wins.len(), hop: hop.unwrap_or(0.0) });
                }
                k => items.push(ViewItem { kind: *k, name: String::new(), icon: (*k == Kind::Start).then(|| "dock:start".to_string()), open: 0, hop: 0.0 }),
            }
        }
        if self.cur.len() != items.len() {
            self.cur = vec![1.0; items.len()];
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let hover = self.mouse.and_then(|(x, y)| dock::hit(&self.rects, &kinds, x, y, &self.bar));
        let p = dock::Paint { items: &items, scales: &self.cur, hover, pressed: self.pressed, bg: theme.bg, fg: theme.fg, accent: theme.accent, opacity: self.cfg.dock_opacity.clamp(0.15, 1.0), labels: self.cfg.dock_labels, drop: self.drop };
        self.r.begin();
        let (rects, bar) = dock::draw(&mut self.r, &m, &p, w, h, w / 2.0);
        self.rects = rects;
        self.bar = bar;
        let _ = self.r.present(self.hwnd, self.pos.0, self.pos.1);
    }

    /// Um passo da animação (lupa, pulinho, esconder). `true` = continua.
    fn step(&mut self) -> bool {
        let dt = self.last.elapsed().as_secs_f32().clamp(0.001, 0.05);
        self.last = Instant::now();
        let m = self.metrics();
        let kinds = self.kinds();
        let center = self.size.0 as f32 / 2.0;
        let mx = self.mouse.map(|(x, _)| x).filter(|_| self.drop < 1.0);
        let target = dock::targets(&kinds, &m, center, mx);
        if self.cur.len() != target.len() {
            self.cur = vec![1.0; target.len()];
        }
        let k = (dt * 16.0).min(1.0);
        let mut moving = false;
        for (c, t) in self.cur.iter_mut().zip(&target) {
            let d = t - *c;
            if d.abs() > 0.002 {
                *c += d * k;
                moving = true;
            } else {
                *c = *t;
            }
        }
        // esconder sozinha
        if self.cfg.dock_autohide {
            let want = if self.reveal || self.mouse.is_some() || self.pressed.is_some() { 0.0 } else { self.hidden_drop() };
            let d = want - self.drop;
            if d.abs() > 0.5 {
                self.drop += d * (dt * 12.0).min(1.0);
                moving = true;
            } else {
                self.drop = want;
            }
        } else {
            self.drop = 0.0;
        }
        let hopping = self.apps.iter().any(|a| a.launched.is_some_and(|t| t.elapsed().as_secs_f32() < 6.0));
        self.paint();
        moving || hopping
    }

    fn kick(&mut self) {
        if !self.anim {
            self.anim = true;
            self.last = Instant::now();
            unsafe {
                SetTimer(self.hwnd, T_ANIM, 15, None);
            }
        }
    }

    /// Mouse perto da borda de baixo (esconder sozinha) → aparece.
    fn edge_check(&mut self) {
        if !self.cfg.dock_autohide || self.fullscreen {
            return;
        }
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        let m = self.metrics();
        let half = (self.bar.w.max(m.icon * 3.0) / 2.0) as i32;
        let cx = self.pos.0 + self.size.0 / 2;
        let near = pt.y >= self.floor - (4.0 * self.scale) as i32 && pt.y <= self.floor + 2 && (pt.x - cx).abs() <= half;
        if near && !self.reveal {
            self.reveal = true;
            self.left_at = None;
            self.kick();
        } else if self.reveal && self.mouse.is_none() {
            // saiu: espera um pouco e desce
            let t = *self.left_at.get_or_insert_with(Instant::now);
            if t.elapsed().as_millis() > 700 && !near {
                self.reveal = false;
                self.left_at = None;
                self.kick();
            }
        }
    }

    /// Clique na posição `i`. Devolve uma ação para fazer fora do empréstimo.
    fn click(&mut self, i: usize) -> Option<Do> {
        let kinds = self.kinds();
        match kinds.get(i)? {
            Kind::Start => Some(Do::Main(1)),
            Kind::Sep => None,
            Kind::App => {
                let ai = self.app_at(i)?;
                let a = &mut self.apps[ai];
                if a.wins.is_empty() {
                    if a.path.is_empty() {
                        return None;
                    }
                    a.launched = Some(Instant::now());
                    return Some(Do::Launch(a.path.clone()));
                }
                let fg = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
                match a.wins.iter().position(|w| *w == fg) {
                    // já está na frente: uma janela minimiza, várias alternam
                    Some(_) if a.wins.len() == 1 => Some(Do::Minimize(a.wins[0])),
                    Some(p) => Some(Do::Activate(a.wins[(p + 1) % a.wins.len()])),
                    None => Some(Do::Activate(a.wins[0])),
                }
            }
        }
    }
}

enum Do {
    Main(usize),
    Launch(String),
    Activate(HWND),
    Minimize(HWND),
}

fn run(d: Do, main: HWND) {
    match d {
        Do::Main(wp) => unsafe {
            let _ = PostMessageW(main, WM_DOCK, WPARAM(wp), LPARAM(0));
        },
        Do::Launch(p) => launch(&p),
        Do::Activate(h) => activate(h),
        Do::Minimize(h) => unsafe {
            let _ = ShowWindow(h, SW_MINIMIZE);
        },
    }
}

/// Menu do botão direito em cima da posição `i`.
fn context_menu(hwnd: HWND, i: usize) {
    // monta com a dock emprestada, mostra o menu sem ela
    let Some((main, info)) = with(|d| {
        let app = d.app_at(i).map(|ai| {
            let a = &d.apps[ai];
            (a.name.clone(), a.path.clone(), a.pinned, a.wins.clone())
        });
        (d.main, app)
    }) else {
        return;
    };
    const NEW: usize = 1;
    const PIN: usize = 2;
    const CLOSE: usize = 3;
    const SETTINGS: usize = 4;
    const LAUNCHER: usize = 5;
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let add = |id: usize, text: &str, enabled: bool| {
            let flags = if enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
            let _ = AppendMenuW(menu, flags, id, &HSTRING::from(text));
        };
        match &info {
            Some((name, path, pinned, wins)) => {
                add(0, name, false);
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                if !path.is_empty() {
                    add(NEW, if wins.is_empty() { "Abrir" } else { "Abrir nova janela" }, true);
                    add(PIN, if *pinned { "Desafixar da dock" } else { "Fixar na dock" }, true);
                }
                if !wins.is_empty() {
                    add(CLOSE, &if wins.len() == 1 { "Fechar".to_string() } else { format!("Fechar {} janelas", wins.len()) }, true);
                }
            }
            None => add(LAUNCHER, "Abrir o lançador", true),
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        add(SETTINGS, "Configurações da dock", true);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        match (cmd, info) {
            (NEW, Some((_, path, _, _))) => {
                with(|d| {
                    if let Some(ai) = d.app_at(i) {
                        d.apps[ai].launched = Some(Instant::now());
                        d.kick();
                    }
                });
                launch(&path);
            }
            (PIN, Some((_, path, _, _))) => {
                let (mut cfg, _) = crate::config::load();
                cfg.dock_apps = toggle_pin(&cfg.dock_apps, &path);
                if crate::settings::save(&cfg, &["dock_apps"]).is_ok() {
                    with(|d| {
                        d.cfg.dock_apps = cfg.dock_apps.clone();
                        d.refresh();
                        d.place();
                        d.paint();
                    });
                }
            }
            (CLOSE, Some((_, _, _, wins))) => {
                for w in wins {
                    let _ = PostMessageW(w, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            (SETTINGS, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(2), LPARAM(0));
            }
            (LAUNCHER, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(1), LPARAM(0));
            }
            _ => {}
        }
    }
}

fn xy(l: LPARAM) -> (f32, f32) {
    ((l.0 & 0xffff) as i16 as f32, ((l.0 >> 16) & 0xffff) as i16 as f32)
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            with(|d| {
                if d.mouse.is_none() {
                    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                    let _ = TrackMouseEvent(&mut tme);
                }
                d.mouse = Some(xy(lp));
                d.left_at = None;
                d.kick();
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(|d| {
                d.mouse = None;
                d.pressed = None;
                d.kick();
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            with(|d| {
                let kinds = d.kinds();
                d.pressed = dock::hit(&d.rects, &kinds, x, y, &d.bar);
                d.paint();
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            let act = with(|d| {
                let kinds = d.kinds();
                let at = dock::hit(&d.rects, &kinds, x, y, &d.bar);
                let was = d.pressed.take();
                let r = at.filter(|i| Some(*i) == was).and_then(|i| d.click(i));
                d.kick();
                (r, d.main)
            });
            if let Some((Some(a), main)) = act {
                run(a, main);
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            // meio: abre outra janela do app
            let (x, y) = xy(lp);
            let path = with(|d| {
                let kinds = d.kinds();
                let i = dock::hit(&d.rects, &kinds, x, y, &d.bar)?;
                let ai = d.app_at(i)?;
                let a = &mut d.apps[ai];
                (!a.path.is_empty()).then(|| {
                    a.launched = Some(Instant::now());
                    a.path.clone()
                })
            })
            .flatten();
            if let Some(p) = path {
                with(|d| d.kick());
                launch(&p);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = xy(lp);
            let i = with(|d| {
                let kinds = d.kinds();
                dock::hit(&d.rects, &kinds, x, y, &d.bar)
            })
            .flatten();
            if let Some(i) = i {
                context_menu(hwnd, i);
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                T_ANIM => {
                    let go = with(|d| d.step()).unwrap_or(false);
                    if !go {
                        with(|d| d.anim = false);
                        let _ = KillTimer(hwnd, T_ANIM);
                    }
                }
                T_REFRESH => {
                    with(|d| {
                        if d.refresh() {
                            d.place();
                            d.paint();
                        }
                    });
                }
                T_EDGE => {
                    with(|d| d.edge_check());
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_APPBAR => {
            if wp.0 as u32 == ABN_POSCHANGED as u32 {
                with(|d| {
                    d.place();
                    d.paint();
                });
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
            with(|d| {
                d.scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
                d.r.set_scale(d.scale);
                d.tried.clear();
                d.place();
                d.paint();
            });
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_list() {
        let s = toggle_pin("", r"C:\Apps\Code.exe");
        let s = toggle_pin(&s, r"C:\Program Files\Google\Chrome\chrome.exe");
        assert_eq!(pins(&s).len(), 2);
        let s = toggle_pin(&s, r"c:\apps\code.EXE");
        assert_eq!(pins(&s), vec![r"C:\Program Files\Google\Chrome\chrome.exe".to_string()]);
        assert_eq!(norm(r#""C:/A/B.exe""#), r"c:\a\b.exe");
    }
}
