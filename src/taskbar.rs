//! Barra de tarefas da Ilhota: Iniciar, apps fixados e abertos (agrupados por
//! programa), música, timer, configurações rápidas e relógio.
//!
//! É uma "appbar" do Windows: reserva a faixa de baixo da tela, então janelas
//! maximizadas não ficam por baixo dela. Enquanto ela está ligada, a barra do
//! Windows fica em "ocultar automaticamente" (encostar na borda de baixo mostra a
//! original, com a bandeja). Ao desligar ou fechar a Ilhota, tudo volta.

use std::path::{Path, PathBuf};

use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::render::{with_alpha, Align, Color, Rect, Renderer};

pub const WM_APPBAR: u32 = WM_APP + 70;
pub const BAR_H: f32 = 48.0;

#[derive(Clone, Debug)]
pub struct Item {
    /// Executável (minúsculas), para juntar fixado + janelas abertas.
    pub exe: String,
    pub lnk: Option<PathBuf>,
    pub name: String,
    pub windows: Vec<isize>,
    pub pinned: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Start,
    Item(usize),
    PlayPause,
    Music,
    Focus,
    Quick,
    Clock,
}

/// O que a barra mostra que vem do resto da Ilhota.
pub struct Info<'a> {
    pub accent: Color,
    pub fg: Color,
    pub dim: Color,
    pub music: Option<(&'a str, bool)>, // (título · artista, tocando)
    pub focus: Option<(u32, bool)>,     // (segundos restantes, rodando)
    pub clock: (u16, u16, u16, u16, u16),
    pub center: bool,
    /// Rede atual é Wi-Fi (senão cabo).
    pub wifi: bool,
    /// (%, carregando), só em PCs com bateria.
    pub battery: Option<(u8, bool)>,
}

pub struct Bar {
    pub hwnd: HWND,
    r: Renderer,
    pub items: Vec<Item>,
    pub hits: Vec<(Rect, Hit)>,
    pub hover: Option<Hit>,
    tracking: bool,
    x: i32,
    y: i32,
    prev_state: Option<isize>,
    registered: bool,
    pub hidden_for_fullscreen: bool,
    shell_msg: u32,
}

fn state_file() -> PathBuf {
    crate::config::dir().join("taskbar.state")
}

fn tray() -> HWND {
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None).unwrap_or_default() }
}

pub(crate) fn appbar_state() -> isize {
    let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: tray(), ..Default::default() };
    unsafe { SHAppBarMessage(ABM_GETSTATE, &mut abd) as isize }
}

pub(crate) fn set_appbar_state(state: isize) {
    let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: tray(), lParam: LPARAM(state), ..Default::default() };
    unsafe {
        SHAppBarMessage(ABM_SETSTATE, &mut abd);
    }
}

/// Se a Ilhota caiu com a barra ligada, devolve a barra do Windows ao normal.
pub fn restore_after_crash() {
    if let Ok(s) = std::fs::read_to_string(state_file()) {
        if let Ok(v) = s.trim().parse::<isize>() {
            set_appbar_state(v);
        }
        let _ = std::fs::remove_file(state_file());
    }
}

impl Bar {
    pub fn create(wndproc: WNDPROC) -> Option<Bar> {
        unsafe {
            let hinst: HINSTANCE = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok()?.into();
            let wc = WNDCLASSW { lpfnWndProc: wndproc, hInstance: hinst, lpszClassName: w!("IlhotaTaskbar"), hCursor: LoadCursorW(None, IDC_ARROW).ok()?, ..Default::default() };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("IlhotaTaskbar"), w!("Ilhota barra"), WS_POPUP, 0, 0, 1, 1, None, None, hinst, None).ok()?;
            let s = (windows::Win32::UI::HiDpi::GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
            let r = Renderer::new(1, 1, s, "Segoe UI Variable Text").ok()?;
            let shell_msg = RegisterWindowMessageW(w!("SHELLHOOK"));
            let _ = RegisterShellHookWindow(hwnd);
            let mut bar = Bar { hwnd, r, items: Vec::new(), hits: Vec::new(), hover: None, tracking: false, x: 0, y: 0, prev_state: None, registered: false, hidden_for_fullscreen: false, shell_msg };
            // barra do Windows em ocultar automaticamente (guarda como estava)
            let prev = appbar_state();
            bar.prev_state = Some(prev);
            let _ = std::fs::write(state_file(), prev.to_string());
            set_appbar_state(prev | ABS_AUTOHIDE as isize);
            bar.register();
            bar.refresh_items();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Some(bar)
        }
    }

    pub fn shell_msg(&self) -> u32 {
        self.shell_msg
    }

    /// Reserva a faixa de baixo do monitor principal (janelas maximizadas respeitam).
    fn register(&mut self) {
        unsafe {
            let s = self.r.scale;
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi);
            let m = mi.rcMonitor;
            let h = (BAR_H * s).round() as i32;
            let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: self.hwnd, uCallbackMessage: WM_APPBAR, uEdge: ABE_BOTTOM, ..Default::default() };
            if !self.registered {
                SHAppBarMessage(ABM_NEW, &mut abd);
                self.registered = true;
            }
            // 2 px livres embaixo: encostar ali mostra a barra do Windows (bandeja)
            abd.rc = RECT { left: m.left, top: m.bottom - h - 2, right: m.right, bottom: m.bottom - 2 };
            SHAppBarMessage(ABM_QUERYPOS, &mut abd);
            abd.rc.top = abd.rc.bottom - h;
            SHAppBarMessage(ABM_SETPOS, &mut abd);
            let w = abd.rc.right - abd.rc.left;
            self.x = abd.rc.left;
            self.y = abd.rc.top;
            let _ = self.r.resize(w.max(1), h.max(1));
        }
    }

    pub fn reposition(&mut self) {
        self.register();
    }

    pub fn destroy(&mut self) {
        unsafe {
            if self.registered {
                let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: self.hwnd, ..Default::default() };
                SHAppBarMessage(ABM_REMOVE, &mut abd);
                self.registered = false;
            }
            let _ = DeregisterShellHookWindow(self.hwnd);
            let _ = DestroyWindow(self.hwnd);
        }
        if let Some(p) = self.prev_state.take() {
            set_appbar_state(p);
        }
        let _ = std::fs::remove_file(state_file());
    }

    // ---------- apps ----------

    pub fn refresh_items(&mut self) {
        let mut items: Vec<Item> = pinned();
        for (hwnd, exe, title) in windows_list(self.hwnd) {
            match items.iter_mut().find(|i| i.exe == exe && !exe.is_empty()) {
                Some(i) => i.windows.push(hwnd),
                None => {
                    let name = Path::new(&exe).file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or(title);
                    items.push(Item { exe, lnk: None, name, windows: vec![hwnd], pinned: false });
                }
            }
        }
        self.items = items;
    }

    fn icon_key(&mut self, i: usize) -> String {
        let it = &self.items[i];
        let key = match &it.lnk {
            Some(l) => format!("l:{}", l.display()),
            None => format!("x:{}", it.exe),
        };
        if !self.r.has_image(&key) {
            // do próprio programa (o do atalho vem com a setinha do Windows)
            let exe = PathBuf::from(&it.exe);
            let path = if !it.exe.is_empty() && exe.exists() { exe } else { it.lnk.clone().unwrap_or(exe) };
            let (icon, _) = crate::explorer::shell::icon_and_type(&path, false, true);
            match icon {
                Some(h) => {
                    self.r.add_hicon(&key, h);
                    crate::explorer::shell::destroy_icon(h);
                }
                None => {
                    // sem ícone do arquivo: tenta o da janela
                    if let Some(&w) = it.windows.first() {
                        if let Some(h) = window_icon(HWND(w as _)) {
                            self.r.add_hicon(&key, h);
                        } else {
                            self.r.add_marker(&key);
                        }
                    } else {
                        self.r.add_marker(&key);
                    }
                }
            }
        }
        key
    }

    // ---------- desenho ----------

    pub fn paint(&mut self, info: &Info) {
        let s = self.r.scale;
        let (w, h) = (self.r.width as f32, self.r.height as f32);
        let mut hits = Vec::new();
        self.r.begin();
        self.r.round_rect(Rect::new(0.0, 0.0, w, h), 0.0, [0.06, 0.06, 0.075, 0.94]);
        self.r.hline(0.0, 0.0, w, [1.0, 1.0, 1.0, 0.08]);
        let fg = info.fg;
        let dim = info.dim;
        let hover = [1.0, 1.0, 1.0, 0.08];
        let fg_win = unsafe { GetForegroundWindow().0 as isize };

        // ---- direita: música | foco | rápido | relógio ----
        let mut rx = w - 10.0 * s;
        let clock_w = 92.0 * s;
        let cr = Rect::new(rx - clock_w, 4.0 * s, clock_w, h - 8.0 * s);
        if self.hover == Some(Hit::Clock) {
            self.r.round_rect(cr, 8.0 * s, hover);
        }
        let (hh, mm, d, mo, _) = info.clock;
        let year = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() }.wYear;
        self.r.text(&format!("{hh:02}:{mm:02}"), Rect::new(cr.x, cr.y + 2.0 * s, cr.w - 10.0 * s, cr.h / 2.0), 12.0 * s, fg, Align::Right, false);
        self.r.text(&format!("{d:02}/{mo:02}/{year}"), Rect::new(cr.x, cr.y + cr.h / 2.0 - 2.0 * s, cr.w - 10.0 * s, cr.h / 2.0), 11.0 * s, dim, Align::Right, false);
        hits.push((cr, Hit::Clock));
        rx = cr.x - 4.0 * s;

        let qr = Rect::new(rx - 92.0 * s, 6.0 * s, 92.0 * s, h - 12.0 * s);
        if self.hover == Some(Hit::Quick) {
            self.r.round_rect(qr, 8.0 * s, hover);
        }
        let net = if info.wifi { '\u{E701}' } else { '\u{E839}' };
        self.r.icon(net, Rect::new(qr.x + 8.0 * s, qr.y, 24.0 * s, qr.h), 11.0 * s, fg);
        self.r.icon('\u{E767}', Rect::new(qr.x + 34.0 * s, qr.y, 24.0 * s, qr.h), 11.0 * s, fg);
        // bateria só em notebook; no desktop, o sino das notificações
        let third = match info.battery {
            Some((_, true)) => '\u{E83E}',
            Some((_, false)) => '\u{E83F}',
            None => '\u{EA8F}',
        };
        self.r.icon(third, Rect::new(qr.x + 60.0 * s, qr.y, 24.0 * s, qr.h), 11.0 * s, fg);
        hits.push((qr, Hit::Quick));
        rx = qr.x - 6.0 * s;

        if let Some((left, running)) = info.focus {
            let fr = Rect::new(rx - 74.0 * s, 8.0 * s, 74.0 * s, h - 16.0 * s);
            self.r.round_rect(fr, fr.h / 2.0, if self.hover == Some(Hit::Focus) { hover } else { [1.0, 1.0, 1.0, 0.05] });
            let col = if running { info.accent } else { dim };
            self.r.icon('\u{E916}', Rect::new(fr.x + 6.0 * s, fr.y, 18.0 * s, fr.h), 10.0 * s, col);
            self.r.text(&format!("{}:{:02}", left / 60, left % 60), Rect::new(fr.x + 26.0 * s, fr.y, fr.w - 30.0 * s, fr.h), 12.0 * s, fg, Align::Left, true);
            hits.push((fr, Hit::Focus));
            rx = fr.x - 8.0 * s;
        }

        if let Some((label, playing)) = info.music {
            let mw = (240.0 * s).min(w * 0.22);
            let mr = Rect::new(rx - mw, 8.0 * s, mw, h - 16.0 * s);
            self.r.round_rect(mr, mr.h / 2.0, if self.hover == Some(Hit::Music) { hover } else { [1.0, 1.0, 1.0, 0.05] });
            let pr = Rect::new(mr.x + 4.0 * s, mr.y + 2.0 * s, mr.h - 4.0 * s, mr.h - 4.0 * s);
            if self.hover == Some(Hit::PlayPause) {
                self.r.circle(pr.x + pr.w / 2.0, pr.y + pr.h / 2.0, pr.w / 2.0, hover);
            }
            self.r.icon(if playing { '\u{E769}' } else { '\u{E768}' }, pr, 11.0 * s, fg);
            self.r.text(label, Rect::new(pr.x + pr.w + 4.0 * s, mr.y, mr.w - pr.w - 16.0 * s, mr.h), 11.5 * s, fg, Align::Left, false);
            hits.push((mr, Hit::Music));
            hits.push((pr, Hit::PlayPause));
            rx = mr.x - 8.0 * s;
        }

        // ---- Iniciar + apps ----
        let slot = 44.0 * s;
        let n = self.items.len();
        let apps_w = slot * (n as f32 + 1.0);
        let left_limit = rx - 8.0 * s;
        let x0 = if info.center { ((w - apps_w) / 2.0).max(8.0 * s).min(left_limit - apps_w) } else { 8.0 * s };
        let x0 = x0.max(8.0 * s);
        let sr = Rect::new(x0 + 2.0 * s, 4.0 * s, slot - 4.0 * s, h - 8.0 * s);
        if self.hover == Some(Hit::Start) {
            self.r.round_rect(sr, 8.0 * s, hover);
        }
        if !self.r.has_image("start") {
            if let Some(h) = crate::icon::hicon((26.0 * s) as i32) {
                self.r.add_hicon("start", h);
                unsafe {
                    let _ = DestroyIcon(h);
                }
            }
        }
        self.r.draw_image("start", Rect::new(sr.x + (sr.w - 24.0 * s) / 2.0, sr.y + (sr.h - 24.0 * s) / 2.0, 24.0 * s, 24.0 * s), 1.0);
        hits.push((sr, Hit::Start));
        for i in 0..n {
            let x = x0 + slot * (i as f32 + 1.0);
            if x + slot > left_limit {
                break; // sem espaço: o resto fica de fora
            }
            let ir = Rect::new(x + 2.0 * s, 4.0 * s, slot - 4.0 * s, h - 8.0 * s);
            // separador entre fixados e só abertos
            if i > 0 && self.items[i - 1].pinned && !self.items[i].pinned {
                self.r.vline(x, 14.0 * s, h - 28.0 * s, [1.0, 1.0, 1.0, 0.12]);
            }
            let active = self.items[i].windows.contains(&fg_win);
            if active {
                self.r.round_rect(ir, 8.0 * s, [1.0, 1.0, 1.0, 0.1]);
            } else if self.hover == Some(Hit::Item(i)) {
                self.r.round_rect(ir, 8.0 * s, hover);
            }
            let key = self.icon_key(i);
            self.r.draw_image(&key, Rect::new(ir.x + (ir.w - 24.0 * s) / 2.0, ir.y + (ir.h - 24.0 * s) / 2.0 - 2.0 * s, 24.0 * s, 24.0 * s), 1.0);
            let open = self.items[i].windows.len();
            if open > 0 {
                let lw = if active { 16.0 } else { 6.0 } * s;
                self.r.round_rect(Rect::new(ir.x + (ir.w - lw) / 2.0, ir.y + ir.h - 4.0 * s, lw, 3.0 * s), 1.5 * s, if active { info.accent } else { with_alpha(fg, 0.5) });
            }
            hits.push((ir, Hit::Item(i)));
        }
        let _ = self.r.present(self.hwnd, self.x, self.y);
        self.hits = hits;
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        // PlayPause vem depois de Music: procura de trás para frente
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h)
    }

    pub fn track_mouse(&mut self) {
        if !self.tracking {
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking = true;
        }
    }

    pub fn left(&mut self) {
        self.tracking = false;
        self.hover = None;
    }

    // ---------- cliques ----------

    pub fn click_item(&mut self, i: usize) {
        let Some(it) = self.items.get(i).cloned() else { return };
        unsafe {
            if it.windows.is_empty() {
                launch(&it);
                return;
            }
            let fg = GetForegroundWindow().0 as isize;
            match it.windows.iter().position(|w| *w == fg) {
                // já na frente: com uma janela minimiza; com várias, passa para a próxima
                Some(p) if it.windows.len() == 1 => {
                    let _ = ShowWindow(HWND(it.windows[p] as _), SW_MINIMIZE);
                }
                Some(p) => activate(HWND(it.windows[(p + 1) % it.windows.len()] as _)),
                None => activate(HWND(it.windows[0] as _)),
            }
        }
    }

    pub fn middle_item(&mut self, i: usize) {
        if let Some(it) = self.items.get(i) {
            launch(it);
        }
    }

    /// Menu do botão direito: janelas abertas, nova janela, fechar.
    pub fn menu_item(&mut self, i: usize, x: i32, y: i32) {
        let Some(it) = self.items.get(i).cloned() else { return };
        unsafe {
            let Ok(m) = CreatePopupMenu() else { return };
            let head: Vec<u16> = it.name.encode_utf16().chain(std::iter::once(0)).collect();
            let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 0, PCWSTR(head.as_ptr()));
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            for (k, w) in it.windows.iter().enumerate() {
                let title = window_title(HWND(*w as _));
                let t: Vec<u16> = title.chars().take(60).collect::<String>().encode_utf16().chain(std::iter::once(0)).collect();
                let _ = AppendMenuW(m, MF_STRING, 100 + k, PCWSTR(t.as_ptr()));
            }
            if !it.windows.is_empty() {
                let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
            }
            let _ = AppendMenuW(m, MF_STRING, 1, w!("Abrir nova janela"));
            if !it.windows.is_empty() {
                let _ = AppendMenuW(m, MF_STRING, 2, if it.windows.len() > 1 { w!("Fechar todas as janelas") } else { w!("Fechar janela") });
            }
            let mut pt = POINT { x, y };
            let _ = windows::Win32::Graphics::Gdi::ClientToScreen(self.hwnd, &mut pt);
            let _ = SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON, pt.x, pt.y, 0, self.hwnd, None).0 as usize;
            let _ = DestroyMenu(m);
            match cmd {
                1 => launch(&it),
                2 => {
                    for w in &it.windows {
                        let _ = PostMessageW(HWND(*w as _), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }
                }
                c if c >= 100 => {
                    if let Some(w) = it.windows.get(c - 100) {
                        activate(HWND(*w as _));
                    }
                }
                _ => {}
            }
        }
    }
}

fn launch(it: &Item) {
    let target = it.lnk.clone().unwrap_or_else(|| PathBuf::from(&it.exe));
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(target.as_os_str()), None, None, SW_SHOWNORMAL);
    }
}

fn activate(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        if !SetForegroundWindow(h).as_bool() {
            // o Windows às vezes recusa: Alt "solto" libera a troca de foco
            let alt = [
                INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, ..Default::default() } } },
                INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MENU, dwFlags: KEYEVENTF_KEYUP, ..Default::default() } } },
            ];
            SendInput(&alt, std::mem::size_of::<INPUT>() as i32);
            let _ = SetForegroundWindow(h);
        }
    }
}

/// Aperta (e solta) uma combinação de teclas: Win abre o Iniciar, Win+A as
/// configurações rápidas, Win+N as notificações/calendário.
pub fn press(keys: &[VIRTUAL_KEY]) {
    let mut v = Vec::new();
    for k in keys {
        v.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: *k, ..Default::default() } } });
    }
    for k in keys.iter().rev() {
        v.push(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: *k, dwFlags: KEYEVENTF_KEYUP, ..Default::default() } } });
    }
    unsafe {
        SendInput(&v, std::mem::size_of::<INPUT>() as i32);
    }
}

fn window_title(h: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn window_icon(h: HWND) -> Option<HICON> {
    unsafe {
        let mut res = 0usize;
        let _ = SendMessageTimeoutW(h, WM_GETICON, WPARAM(ICON_BIG as usize), LPARAM(0), SMTO_ABORTIFHUNG, 60, Some(&mut res));
        if res == 0 {
            res = GetClassLongPtrW(h, GCLP_HICON);
        }
        (res != 0).then_some(HICON(res as _))
    }
}

fn exe_of(pid: u32) -> String {
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if ok {
            String::from_utf16_lossy(&buf[..len as usize]).to_lowercase()
        } else {
            String::new()
        }
    }
}

/// Janelas que o Windows mostraria na barra: (hwnd, exe, título).
pub fn windows_list(own_bar: HWND) -> Vec<(isize, String, String)> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<isize>);
        v.push(h.0 as isize);
        TRUE
    }
    let mut all: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut all as *mut _ as isize));
    }
    let mut out = Vec::new();
    for raw in all {
        let h = HWND(raw as _);
        unsafe {
            if h == own_bar || !IsWindowVisible(h).as_bool() {
                continue;
            }
            if GetWindow(h, GW_OWNER).is_ok_and(|o| !o.0.is_null()) {
                continue;
            }
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            let app = ex & WS_EX_APPWINDOW.0 != 0;
            if !app && (ex & WS_EX_TOOLWINDOW.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0) {
                continue;
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            if cloaked != 0 {
                continue;
            }
            let title = window_title(h);
            if title.is_empty() {
                continue;
            }
            let mut cls = [0u16; 64];
            let n = GetClassNameW(h, &mut cls) as usize;
            let cls = String::from_utf16_lossy(&cls[..n]);
            if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "IlhotaWindow" | "IlhotaShadow" | "IlhotaTaskbar") {
                continue;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let mut exe = exe_of(pid);
            if exe.ends_with("applicationframehost.exe") {
                // app da Store: o processo de verdade está na janela filha
                unsafe extern "system" fn child(c: HWND, l: LPARAM) -> BOOL {
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(c, Some(&mut pid));
                    let out = &mut *(l.0 as *mut (u32, u32));
                    if pid != out.0 {
                        out.1 = pid;
                        return FALSE;
                    }
                    TRUE
                }
                let mut pair = (pid, 0u32);
                let _ = EnumChildWindows(h, Some(child), LPARAM(&mut pair as *mut _ as isize));
                if pair.1 != 0 {
                    exe = exe_of(pair.1);
                }
            }
            out.push((raw, exe, title));
        }
    }
    out
}

/// Apps fixados na barra do Windows (os mesmos atalhos que ela usa).
pub fn pinned() -> Vec<Item> {
    let Some(appdata) = std::env::var_os("APPDATA").map(PathBuf::from) else { return Vec::new() };
    let dir = appdata.join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar");
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"))).collect();
    files.sort();
    let mut out = Vec::new();
    for lnk in files {
        let exe = lnk_target(&lnk).unwrap_or_default().to_lowercase();
        let name = lnk.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        out.push(Item { exe, lnk: Some(lnk), name, windows: Vec::new(), pinned: true });
    }
    out
}

fn lnk_target(lnk: &Path) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).ok()?;
        let mut buf = [0u16; 1024];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
        let s = String::from_utf16_lossy(&buf[..n]);
        (!s.is_empty()).then_some(s)
    }
}
