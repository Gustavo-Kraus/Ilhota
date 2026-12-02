//! Explorador de arquivos da Ilhota (Alt+X). Uma janela comum (aparece no
//! Alt+Tab), desenhada com o mesmo renderizador da ilha. Só existe enquanto
//! está aberta: fechar devolve toda a memória.

pub mod fs;
pub mod shell;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::render::{with_alpha, Align, Color, Rect, Renderer};
use fs::{Cloud, Entry, SortKey};

const WM_DIRCHANGED: u32 = WM_APP + 50;
const T_REFRESH: usize = 1;
const T_PREVIEW: usize = 2;

// medidas em px lógicos
const TOOL_H: f32 = 54.0;
const SIDE_W: f32 = 232.0;
const PREV_W: f32 = 380.0;
const HEAD_H: f32 = 32.0;
const ROW_H: f32 = 30.0;
const STATUS_H: f32 = 28.0;
const SIDE_ROW: f32 = 30.0;

const G_BACK: char = '\u{E72B}';
const G_FWD: char = '\u{E72A}';
const G_UP: char = '\u{E74A}';
const G_REFRESH: char = '\u{E72C}';
const G_SEARCH: char = '\u{E721}';
const G_CLOUD: char = '\u{E753}';
const G_CHECK: char = '\u{E73E}';
const G_PC: char = '\u{E7F8}';
const G_DRIVE: char = '\u{EDA2}';
const G_SORT_UP: char = '\u{E70E}';
const G_SORT_DOWN: char = '\u{E70D}';

struct Pal {
    bg: Color,
    side: Color,
    panel: Color,
    fg: Color,
    dim: Color,
    line: Color,
    hover: Color,
    sel: Color,
    accent: Color,
    field: Color,
}

impl Pal {
    fn new(accent: Color) -> Pal {
        Pal {
            bg: [0.11, 0.11, 0.125, 1.0],
            side: [0.085, 0.085, 0.095, 1.0],
            panel: [0.095, 0.095, 0.105, 1.0],
            fg: [0.93, 0.93, 0.95, 1.0],
            dim: [0.62, 0.62, 0.67, 1.0],
            line: [1.0, 1.0, 1.0, 0.07],
            hover: [1.0, 1.0, 1.0, 0.06],
            sel: [accent[0], accent[1], accent[2], 0.24],
            accent,
            field: [1.0, 1.0, 1.0, 0.06],
        }
    }
    fn rgb(c: Color) -> u32 {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
        b(c[0]) | b(c[1]) << 8 | b(c[2]) << 16
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Back,
    Fwd,
    Up,
    Refresh,
    Address,
    Search,
    TogglePreview,
    ToggleHidden,
    Side(usize),
    Header(SortKey),
    Row(usize),
    Drive(usize),
    Content,
    DownloadPreview,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edit {
    Address,
    Search,
    /// Renomeando o item `view[i]`.
    Rename(usize),
}

enum PreviewKind {
    Nothing,
    Handler,
    Thumb(String),
    Text(Vec<String>),
    /// Arquivo só na nuvem: precisa de um clique para baixar.
    Cloud,
    Folder,
    None,
}

#[derive(Clone)]
enum Side {
    Header(&'static str),
    Item { label: String, path: Option<PathBuf>, glyph: char },
}

struct Explorer {
    hwnd: HWND,
    r: Renderer,
    pal: Pal,
    s: f32,
    path: Option<PathBuf>,
    back: Vec<Option<PathBuf>>,
    fwd: Vec<Option<PathBuf>>,
    all: Vec<Entry>,
    view: Vec<usize>,
    drives: Vec<fs::Drive>,
    sort: SortKey,
    desc: bool,
    show_hidden: bool,
    types: HashMap<String, String>,
    sel: Option<usize>,
    scroll: f32,
    hover: Option<Hit>,
    hits: Vec<(Rect, Hit)>,
    edit: Option<Edit>,
    text: String,
    caret: usize,
    search: String,
    show_preview: bool,
    preview: Option<shell::Preview>,
    preview_path: Option<PathBuf>,
    preview_kind: PreviewKind,
    error: Option<String>,
    onedrive_roots: Vec<PathBuf>,
    side: Vec<Side>,
    watch_stop: isize,
    watch_gen: u64,
}

thread_local! {
    static EXP: RefCell<Option<Explorer>> = const { RefCell::new(None) };
    static LAST_PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static ACCENT: RefCell<Color> = const { RefCell::new([0.35, 0.78, 0.98, 1.0]) };
}

fn with_exp<R>(f: impl FnOnce(&mut Explorer) -> R) -> Option<R> {
    EXP.with(|e| match e.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None,
    })
}

/// `ilhota --explorer-snapshot <png> [pasta] [nº do item]`: desenha o explorador num PNG.
pub fn snapshot(out: &str, folder: Option<PathBuf>, select: Option<usize>) -> windows::core::Result<()> {
    create([0.35, 0.78, 0.98, 1.0])?;
    with_exp(|e| {
        unsafe {
            let _ = ShowWindow(e.hwnd, SW_HIDE);
        }
        let _ = e.r.resize((1240.0 * e.s) as i32, (780.0 * e.s) as i32);
        if folder.is_some() {
            e.navigate(folder.clone(), true);
        }
        if let Some(i) = select {
            e.sel = Some(i.min(e.item_count().saturating_sub(1)));
            e.update_preview(false);
            e.preview = None; // a prévia do Windows é outra janela: fica fora do PNG
        }
        e.hover = None;
        e.draw();
        let _ = e.r.save_png(out); // primeiro quadro carrega os ícones
        e.draw();
        if let Err(err) = e.r.save_png(out) {
            eprintln!("snapshot: {err:?}");
        }
    });
    EXP.with(|x| x.borrow_mut().take());
    Ok(())
}

/// Alt+X: abre; se já está na frente, fecha; se está atrás, traz para a frente.
pub fn toggle(accent: Color) {
    ACCENT.with(|a| *a.borrow_mut() = accent);
    let existing = EXP.with(|e| e.try_borrow().ok().and_then(|g| g.as_ref().map(|x| x.hwnd.0 as isize)));
    if let Some(h) = existing {
        let hwnd = HWND(h as _);
        unsafe {
            if GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool() {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            } else {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
            }
        }
        return;
    }
    if let Err(e) = create(accent) {
        eprintln!("explorador: {e:?}");
    }
}

fn create(accent: Color) -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("IlhotaExplorer"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let work = mi.rcWork;
        let dpi = windows::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0;
        let (w, h) = ((1240.0 * dpi) as i32, (780.0 * dpi) as i32);
        let (w, h) = (w.min(work.right - work.left), h.min(work.bottom - work.top));
        let x = work.left + ((work.right - work.left) - w) / 2;
        let y = work.top + ((work.bottom - work.top) - h) / 2;
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, w!("IlhotaExplorer"), w!("Explorador · Ilhota"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h, None, None, hinst, None)?;
        let pal = Pal::new(accent);
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let cap = Pal::rgb(pal.side);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &cap as *const _ as _, 4);

        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let r = Renderer::new((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1), s, "Segoe UI Variable Text")?;
        let onedrive = fs::onedrive_roots();
        let mut e = Explorer {
            hwnd,
            r,
            pal,
            s,
            path: None,
            back: Vec::new(),
            fwd: Vec::new(),
            all: Vec::new(),
            view: Vec::new(),
            drives: Vec::new(),
            sort: SortKey::Name,
            desc: false,
            show_hidden: false,
            types: HashMap::new(),
            sel: None,
            scroll: 0.0,
            hover: None,
            hits: Vec::new(),
            edit: None,
            text: String::new(),
            caret: 0,
            search: String::new(),
            show_preview: true,
            preview: None,
            preview_path: None,
            preview_kind: PreviewKind::Nothing,
            error: None,
            onedrive_roots: onedrive.iter().map(|(_, p)| p.clone()).collect(),
            side: Vec::new(),
            watch_stop: 0,
            watch_gen: 0,
        };
        e.build_side(&onedrive);
        let start = LAST_PATH.with(|l| l.borrow().clone());
        e.navigate(start, false);
        EXP.with(|x| *x.borrow_mut() = Some(e));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

impl Explorer {
    fn build_side(&mut self, onedrive: &[(String, PathBuf)]) {
        let mut v = vec![Side::Header("Acesso rápido")];
        for (label, path, g) in fs::quick_access() {
            v.push(Side::Item { label, path: Some(path), glyph: g });
        }
        if !onedrive.is_empty() {
            v.push(Side::Header("OneDrive"));
            for (label, path) in onedrive {
                v.push(Side::Item { label: label.clone(), path: Some(path.clone()), glyph: G_CLOUD });
            }
        }
        v.push(Side::Header("Este Computador"));
        v.push(Side::Item { label: "Este Computador".into(), path: None, glyph: G_PC });
        for d in fs::drives() {
            v.push(Side::Item { label: d.label.clone(), path: Some(d.root.clone()), glyph: G_DRIVE });
        }
        self.side = v;
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    // ---------- navegação ----------

    fn navigate(&mut self, to: Option<PathBuf>, push: bool) {
        let to = to.map(|p| normalize(&p));
        let (list, err) = match &to {
            Some(p) => match fs::list(p, &self.onedrive_roots) {
                Ok(l) => (l, None),
                Err(e) => (Vec::new(), Some(e)),
            },
            None => (Vec::new(), None),
        };
        if err.is_some() && push {
            // não sai da pasta atual: só avisa
            self.error = err;
            self.invalidate();
            return;
        }
        if push && self.path != to {
            self.back.push(self.path.clone());
            self.fwd.clear();
        }
        self.path = to;
        self.all = list;
        self.error = err;
        if self.path.is_none() {
            self.drives = fs::drives();
        }
        self.search.clear();
        if matches!(self.edit, Some(Edit::Search) | Some(Edit::Rename(_))) {
            self.edit = None;
        }
        self.sel = None;
        self.scroll = 0.0;
        self.resort();
        self.watch();
        self.close_preview();
        LAST_PATH.with(|l| *l.borrow_mut() = self.path.clone());
        self.set_title();
        self.invalidate();
    }

    fn set_title(&self) {
        let name = match &self.path {
            Some(p) => p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string_lossy().to_string()),
            None => "Este Computador".into(),
        };
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(format!("{name} · Explorador")));
        }
    }

    fn go_back(&mut self) {
        if let Some(p) = self.back.pop() {
            self.fwd.push(self.path.clone());
            self.navigate(p, false);
        }
    }

    fn go_fwd(&mut self) {
        if let Some(p) = self.fwd.pop() {
            self.back.push(self.path.clone());
            self.navigate(p, false);
        }
    }

    fn go_up(&mut self) {
        let parent = self.path.as_ref().map(|p| p.parent().map(|q| q.to_path_buf()));
        match parent {
            Some(Some(p)) => self.navigate(Some(p), true),
            Some(None) => self.navigate(None, true), // raiz do disco → Este Computador
            None => {}
        }
    }

    fn refresh(&mut self) {
        let keep = self.sel.and_then(|i| self.view.get(i)).map(|&k| self.all[k].name.clone());
        if let Some(p) = self.path.clone() {
            match fs::list(&p, &self.onedrive_roots) {
                Ok(l) => {
                    self.all = l;
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        } else {
            self.drives = fs::drives();
        }
        self.resort();
        self.sel = keep.and_then(|n| self.view.iter().position(|&k| self.all[k].name == n));
        self.invalidate();
    }

    fn type_of(&mut self, k: usize) -> String {
        let e = &self.all[k];
        if e.is_dir {
            return "Pasta de arquivos".into();
        }
        if let Some(t) = self.types.get(&e.ext) {
            return t.clone();
        }
        let (icon, ty) = shell::icon_and_type(&e.path, false, false);
        if let Some(h) = icon {
            let key = format!("e:{}", e.ext);
            if !self.r.has_image(&key) {
                self.r.add_hicon(&key, h);
            }
            shell::destroy_icon(h);
        }
        let ty = if ty.is_empty() { format!("Arquivo {}", e.ext.to_uppercase()) } else { ty };
        self.types.insert(e.ext.clone(), ty.clone());
        ty
    }

    fn resort(&mut self) {
        if self.sort == SortKey::Type {
            for k in 0..self.all.len() {
                let _ = self.type_of(k);
            }
        }
        let types = self.types.clone();
        let ty = move |e: &Entry| if e.is_dir { String::new() } else { types.get(&e.ext).cloned().unwrap_or_default() };
        fs::sort(&mut self.all, self.sort, self.desc, &ty);
        let q = self.search.to_lowercase();
        self.view = (0..self.all.len()).filter(|&k| (self.show_hidden || !self.all[k].hidden()) && (q.is_empty() || self.all[k].name.to_lowercase().contains(&q))).collect();
        if let Some(s) = self.sel {
            if s >= self.view.len() {
                self.sel = None;
            }
        }
    }

    /// Observa a pasta atual: criar/apagar/renomear arquivos atualiza a lista sozinha.
    fn watch(&mut self) {
        unsafe {
            if self.watch_stop != 0 {
                let _ = SetEvent(HANDLE(self.watch_stop as _));
                self.watch_stop = 0;
            }
        }
        let Some(dir) = self.path.clone() else { return };
        let Ok(stop) = (unsafe { CreateEventW(None, true, false, None) }) else { return };
        self.watch_gen += 1;
        let gen = self.watch_gen;
        self.watch_stop = stop.0 as isize;
        let (hwnd, stop_raw) = (self.hwnd.0 as isize, stop.0 as isize);
        let _ = std::thread::Builder::new().name("explorer-watch".into()).spawn(move || unsafe {
            let stop = HANDLE(stop_raw as _);
            let flags = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_ATTRIBUTES;
            let Ok(ch) = FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, flags) else {
                let _ = CloseHandle(stop);
                return;
            };
            loop {
                let r = WaitForMultipleObjects(&[ch, stop], false, INFINITE);
                if r.0 != 0 {
                    break; // parou (trocou de pasta / fechou)
                }
                let _ = PostMessageW(HWND(hwnd as _), WM_DIRCHANGED, WPARAM(gen as usize), LPARAM(0));
                if FindNextChangeNotification(ch).is_err() {
                    break;
                }
            }
            let _ = FindCloseChangeNotification(ch);
            let _ = CloseHandle(stop);
        });
    }

    // ---------- seleção e abrir ----------

    fn selected(&self) -> Option<&Entry> {
        self.sel.and_then(|i| self.view.get(i)).map(|&k| &self.all[k])
    }

    fn select(&mut self, i: Option<usize>) {
        if self.sel == i {
            return;
        }
        self.sel = i;
        self.ensure_visible();
        unsafe { SetTimer(self.hwnd, T_PREVIEW, 140, None) };
        self.invalidate();
    }

    fn open_selected(&mut self) {
        if self.path.is_none() {
            if let Some(d) = self.sel.and_then(|i| self.drives.get(i)) {
                let root = d.root.clone();
                self.navigate(Some(root), true);
            }
            return;
        }
        let Some(e) = self.selected().cloned() else { return };
        if e.is_dir {
            self.navigate(Some(e.path), true);
        } else if e.ext == "lnk" {
            shell::open(&e.path);
        } else {
            shell::open(&e.path);
        }
    }

    fn item_count(&self) -> usize {
        if self.path.is_none() {
            self.drives.len()
        } else {
            self.view.len()
        }
    }

    fn ensure_visible(&mut self) {
        let Some(i) = self.sel else { return };
        let l = self.layout();
        let rh = ROW_H * self.s;
        let top = i as f32 * rh;
        if top < self.scroll {
            self.scroll = top;
        } else if top + rh > self.scroll + l.list.h {
            self.scroll = top + rh - l.list.h;
        }
    }

    fn max_scroll(&self) -> f32 {
        let l = self.layout();
        (self.item_count() as f32 * ROW_H * self.s - l.list.h).max(0.0)
    }

    // ---------- prévia ----------

    fn close_preview(&mut self) {
        self.preview = None;
        if let PreviewKind::Thumb(k) = &self.preview_kind {
            let k = k.clone();
            self.r.remove_image(&k);
        }
        self.preview_kind = PreviewKind::Nothing;
        self.preview_path = None;
    }

    fn update_preview(&mut self, allow_download: bool) {
        if !self.show_preview {
            self.close_preview();
            return;
        }
        let Some(e) = self.selected().cloned() else {
            self.close_preview();
            self.invalidate();
            return;
        };
        if self.preview_path.as_ref() == Some(&e.path) && !allow_download {
            return;
        }
        self.close_preview();
        self.preview_path = Some(e.path.clone());
        if e.is_dir {
            self.preview_kind = PreviewKind::Folder;
        } else if e.cloud == Cloud::Online && !allow_download {
            self.preview_kind = PreviewKind::Cloud;
        } else if let Some(p) = shell::Preview::open(self.hwnd, &e.path, &e.ext, self.preview_host_rect()) {
            self.preview = Some(p);
            self.preview_kind = PreviewKind::Handler;
        } else if let Some(lines) = text_preview(&e) {
            self.preview_kind = PreviewKind::Text(lines);
        } else if let Some(bmp) = shell::thumbnail(&e.path, (PREV_W * self.s) as i32, false) {
            let key = format!("t:{}", e.path.display());
            self.preview_kind = if self.r.add_hbitmap(&key, bmp) { PreviewKind::Thumb(key) } else { PreviewKind::None };
        } else {
            self.preview_kind = PreviewKind::None;
        }
        self.invalidate();
    }

    /// Área (em px) onde o manipulador de prévia do Windows desenha.
    fn preview_host_rect(&self) -> RECT {
        let l = self.layout();
        let p = l.preview;
        let pad = 14.0 * self.s;
        RECT { left: (p.x + pad) as i32, top: (p.y + pad) as i32, right: (p.x + p.w - pad) as i32, bottom: (p.y + p.h - 120.0 * self.s) as i32 }
    }

    // ---------- comandos do shell ----------

    fn menu(&mut self, item: bool, x: i32, y: i32) {
        let Some(folder) = self.path.clone() else { return };
        let items: Vec<PathBuf> = if item { self.selected().map(|e| vec![e.path.clone()]).unwrap_or_default() } else { Vec::new() };
        let mut pt = POINT { x, y };
        unsafe {
            let _ = ClientToScreen(self.hwnd, &mut pt);
        }
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        match shell::context_menu(self.hwnd, &folder, &items, pt, shift) {
            shell::MenuResult::Rename => self.begin_rename(),
            shell::MenuResult::Changed => unsafe {
                SetTimer(self.hwnd, T_REFRESH, 300, None);
            },
            shell::MenuResult::None => {}
        }
    }

    fn verb(&mut self, verb: &str, on_selection: bool) {
        let Some(folder) = self.path.clone() else { return };
        let items: Vec<PathBuf> = if on_selection {
            match self.selected() {
                Some(e) => vec![e.path.clone()],
                None => return,
            }
        } else {
            Vec::new()
        };
        if shell::invoke_verb(self.hwnd, &folder, &items, verb) {
            unsafe { SetTimer(self.hwnd, T_REFRESH, 300, None) };
        }
    }

    fn begin_rename(&mut self) {
        let Some(i) = self.sel else { return };
        let Some(e) = self.selected().cloned() else { return };
        self.text = e.name.clone();
        // seleciona só o nome, sem a extensão (como o Windows)
        self.caret = if e.is_dir { self.text.chars().count() } else { e.name.rfind('.').map(|p| e.name[..p].chars().count()).unwrap_or(self.text.chars().count()) };
        self.edit = Some(Edit::Rename(i));
        self.invalidate();
    }

    fn commit_rename(&mut self) {
        let Some(Edit::Rename(i)) = self.edit.take() else { return };
        let new = self.text.trim().to_string();
        let Some(&k) = self.view.get(i) else { return };
        let e = self.all[k].clone();
        if new.is_empty() || new == e.name {
            self.invalidate();
            return;
        }
        match shell::rename(self.hwnd, &e.path, &new) {
            Ok(()) => {
                self.refresh();
                self.sel = self.view.iter().position(|&k| self.all[k].name == new);
            }
            Err(msg) => self.error = Some(msg),
        }
        self.invalidate();
    }

    fn new_folder(&mut self) {
        let Some(dir) = self.path.clone() else { return };
        let mut name = "Nova pasta".to_string();
        let mut n = 2;
        while dir.join(&name).exists() {
            name = format!("Nova pasta ({n})");
            n += 1;
        }
        if std::fs::create_dir(dir.join(&name)).is_ok() {
            self.refresh();
            self.sel = self.view.iter().position(|&k| self.all[k].name == name);
            self.ensure_visible();
            self.begin_rename();
        }
    }

    // ---------- layout ----------

    fn layout(&self) -> Layout {
        let s = self.s;
        let (w, h) = (self.r.width as f32, self.r.height as f32);
        let tool = Rect::new(0.0, 0.0, w, TOOL_H * s);
        let side = Rect::new(0.0, tool.h, SIDE_W * s, h - tool.h);
        let status = Rect::new(side.w, h - STATUS_H * s, w - side.w, STATUS_H * s);
        let prev_w = if self.show_preview && w > 900.0 * s { PREV_W * s } else { 0.0 };
        let preview = Rect::new(w - prev_w, tool.h, prev_w, h - tool.h - status.h);
        let content = Rect::new(side.w, tool.h, w - side.w - prev_w, h - tool.h - status.h);
        let header = Rect::new(content.x, content.y, content.w, HEAD_H * s);
        let list = Rect::new(content.x, content.y + header.h, content.w, content.h - header.h);
        Layout { tool, side, content, header, list, preview, status }
    }

    fn columns(&self, l: &Layout) -> Cols {
        let s = self.s;
        let x0 = l.content.x + 12.0 * s;
        let right = l.content.x + l.content.w - 12.0 * s;
        let size_w = 96.0 * s;
        let type_w = if l.content.w > 760.0 * s { 170.0 * s } else { 0.0 };
        let date_w = if l.content.w > 520.0 * s { 150.0 * s } else { 0.0 };
        let size_x = right - size_w;
        let type_x = size_x - type_w;
        let date_x = type_x - date_w;
        Cols { name_x: x0, name_w: date_x - x0 - 12.0 * s, date_x, date_w, type_x, type_w, size_x, size_w }
    }

    // ---------- desenho ----------

    fn paint(&mut self, hdc: HDC) {
        self.draw();
        if let Err(e) = self.r.present_dc(hdc) {
            eprintln!("explorador present: {e:?}");
        }
    }

    fn draw(&mut self) {
        let s = self.s;
        let l = self.layout();
        let p = &self.pal;
        let (bg, side_c, panel_c, fg, dim, line, hover_c, sel_c, accent, field) = (p.bg, p.side, p.panel, p.fg, p.dim, p.line, p.hover, p.sel, p.accent, p.field);
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        // pastas com milhares de tipos: limita o cache de ícones
        if self.r.image_count() > 800 {
            self.r.clear_images();
            self.preview_kind = match std::mem::replace(&mut self.preview_kind, PreviewKind::Nothing) {
                PreviewKind::Thumb(_) => PreviewKind::None,
                k => k,
            };
        }
        self.r.begin();
        self.r.fill(bg);

        // ----- barra de cima -----
        self.r.round_rect(l.tool, 0.0, side_c);
        let bsz = 34.0 * s;
        let by = (l.tool.h - bsz) / 2.0;
        let mut x = 10.0 * s;
        let buttons = [(Hit::Back, G_BACK, !self.back.is_empty()), (Hit::Fwd, G_FWD, !self.fwd.is_empty()), (Hit::Up, G_UP, self.path.is_some()), (Hit::Refresh, G_REFRESH, true)];
        for (hit, g, enabled) in buttons {
            let br = Rect::new(x, by, bsz, bsz);
            if enabled && self.hover == Some(hit) {
                self.r.round_rect(br, 8.0 * s, hover_c);
            }
            self.r.icon(g, br, 12.0 * s, if enabled { fg } else { with_alpha(dim, 0.4) });
            if enabled {
                hits.push((br, hit));
            }
            x += bsz + 2.0 * s;
        }
        x += 8.0 * s;
        let right_w = 110.0 * s + 8.0 * s + 34.0 * s;
        let search_w = (260.0 * s).min((l.tool.w - x) * 0.35);
        let addr = Rect::new(x, by, l.tool.w - x - search_w - right_w - 24.0 * s, bsz);
        let search = Rect::new(addr.x + addr.w + 8.0 * s, by, search_w, bsz);
        // endereço
        let editing_addr = self.edit == Some(Edit::Address);
        self.r.round_rect(addr, 8.0 * s, if editing_addr { with_alpha(accent, 0.35) } else { field });
        let ai = Rect::new(addr.x + 12.0 * s, addr.y, addr.w - 24.0 * s, addr.h);
        if editing_addr {
            draw_edit(&mut self.r, &self.text, self.caret, ai, 12.5 * s, fg, accent);
        } else {
            let crumbs = match &self.path {
                Some(pth) => breadcrumb(pth, &self.onedrive_roots),
                None => "Este Computador".into(),
            };
            self.r.text(&crumbs, ai, 12.5 * s, fg, Align::Left, false);
        }
        hits.push((addr, Hit::Address));
        // busca
        let editing_search = self.edit == Some(Edit::Search);
        self.r.round_rect(search, 8.0 * s, if editing_search { with_alpha(accent, 0.35) } else { field });
        self.r.icon(G_SEARCH, Rect::new(search.x + 6.0 * s, search.y, 24.0 * s, search.h), 11.0 * s, dim);
        let si = Rect::new(search.x + 32.0 * s, search.y, search.w - 40.0 * s, search.h);
        if editing_search {
            draw_edit(&mut self.r, &self.search, self.caret, si, 12.5 * s, fg, accent);
        } else if self.search.is_empty() {
            let place = self.path.as_ref().and_then(|p| p.file_name()).map(|n| format!("Pesquisar em {}", n.to_string_lossy())).unwrap_or_else(|| "Pesquisar".into());
            self.r.text(&place, si, 12.0 * s, dim, Align::Left, false);
        } else {
            self.r.text(&self.search, si, 12.5 * s, fg, Align::Left, false);
        }
        if self.path.is_some() {
            hits.push((search, Hit::Search));
        }
        // botões da direita: ocultos | prévia
        let hb = Rect::new(search.x + search.w + 8.0 * s, by, 34.0 * s, bsz);
        if self.hover == Some(Hit::ToggleHidden) || self.show_hidden {
            self.r.round_rect(hb, 8.0 * s, if self.show_hidden { with_alpha(accent, 0.3) } else { hover_c });
        }
        self.r.icon('\u{E7B3}', hb, 13.0 * s, if self.show_hidden { fg } else { dim });
        hits.push((hb, Hit::ToggleHidden));
        let pb = Rect::new(hb.x + hb.w + 8.0 * s, by, 110.0 * s - 8.0 * s, bsz);
        self.r.round_rect(pb, 8.0 * s, if self.show_preview { with_alpha(accent, 0.3) } else if self.hover == Some(Hit::TogglePreview) { hover_c } else { field });
        self.r.text("Painel de prévia", pb, 11.5 * s, fg, Align::Center, false);
        hits.push((pb, Hit::TogglePreview));

        // ----- barra lateral -----
        self.r.round_rect(l.side, 0.0, side_c);
        let mut y = l.side.y + 8.0 * s;
        let side = self.side.clone();
        for (i, item) in side.iter().enumerate() {
            match item {
                Side::Header(t) => {
                    y += 6.0 * s;
                    self.r.text(t, Rect::new(l.side.x + 18.0 * s, y, l.side.w - 24.0 * s, 20.0 * s), 11.0 * s, dim, Align::Left, true);
                    y += 22.0 * s;
                }
                Side::Item { label, path, glyph } => {
                    let rr = Rect::new(l.side.x + 8.0 * s, y, l.side.w - 16.0 * s, SIDE_ROW * s - 2.0 * s);
                    let active = &self.path == path;
                    if active {
                        self.r.round_rect(rr, 8.0 * s, sel_c);
                        self.r.round_rect(Rect::new(rr.x, rr.y + 8.0 * s, 3.0 * s, rr.h - 16.0 * s), 1.5 * s, accent);
                    } else if self.hover == Some(Hit::Side(i)) {
                        self.r.round_rect(rr, 8.0 * s, hover_c);
                    }
                    self.r.icon(*glyph, Rect::new(rr.x + 8.0 * s, rr.y, 22.0 * s, rr.h), 12.0 * s, if active { accent } else { dim });
                    self.r.text(label, Rect::new(rr.x + 36.0 * s, rr.y, rr.w - 40.0 * s, rr.h), 12.5 * s, fg, Align::Left, active);
                    hits.push((rr, Hit::Side(i)));
                    y += SIDE_ROW * s;
                }
            }
        }

        // ----- conteúdo -----
        let cols = self.columns(&l);
        hits.push((l.content, Hit::Content));
        let computer = self.path.is_none();
        // cabeçalho
        let heads: Vec<(SortKey, &str, f32, f32, Align)> = if computer {
            vec![(SortKey::Name, "Nome", cols.name_x, cols.name_w, Align::Left)]
        } else {
            vec![
                (SortKey::Name, "Nome", cols.name_x, cols.name_w, Align::Left),
                (SortKey::Modified, "Data de modificação", cols.date_x, cols.date_w, Align::Left),
                (SortKey::Type, "Tipo", cols.type_x, cols.type_w, Align::Left),
                (SortKey::Size, "Tamanho", cols.size_x, cols.size_w, Align::Right),
            ]
        };
        for (key, label, hx, hw, al) in heads {
            if hw <= 0.0 {
                continue;
            }
            let hr = Rect::new(hx - 6.0 * s, l.header.y, hw + 12.0 * s, l.header.h);
            if !computer && self.hover == Some(Hit::Header(key)) {
                self.r.round_rect(hr, 6.0 * s, hover_c);
            }
            self.r.text(label, Rect::new(hx, l.header.y, hw - 14.0 * s, l.header.h), 11.5 * s, dim, al, true);
            if !computer && self.sort == key {
                let gx = if matches!(al, Align::Right) { hx - 2.0 * s } else { hx + hw - 14.0 * s };
                self.r.icon(if self.desc { G_SORT_DOWN } else { G_SORT_UP }, Rect::new(gx, l.header.y, 14.0 * s, l.header.h), 8.0 * s, dim);
            }
            if !computer {
                hits.push((hr, Hit::Header(key)));
            }
        }
        self.r.hline(l.content.x, l.header.y + l.header.h - 1.0, l.content.w, line);

        // linhas
        let rh = ROW_H * s;
        self.r.push_clip(l.list);
        let first = (self.scroll / rh).floor().max(0.0) as usize;
        let count = self.item_count();
        let visible = ((l.list.h / rh).ceil() as usize + 1).min(count.saturating_sub(first));
        for i in first..first + visible {
            let ry = l.list.y + i as f32 * rh - self.scroll;
            let row = Rect::new(l.content.x + 6.0 * s, ry + 1.0 * s, l.content.w - 12.0 * s, rh - 2.0 * s);
            let selected = self.sel == Some(i);
            if selected {
                self.r.round_rect(row, 6.0 * s, sel_c);
            } else if self.hover == Some(Hit::Row(i)) || self.hover == Some(Hit::Drive(i)) {
                self.r.round_rect(row, 6.0 * s, hover_c);
            }
            if computer {
                let d = self.drives[i].clone();
                let key = format!("d:{}", d.root.display());
                if !self.r.has_image(&key) {
                    if let (Some(h), _) = shell::icon_and_type(&d.root, true, true) {
                        self.r.add_hicon(&key, h);
                        shell::destroy_icon(h);
                    }
                }
                self.r.draw_image(&key, Rect::new(cols.name_x, ry + (rh - 20.0 * s) / 2.0, 20.0 * s, 20.0 * s), 1.0);
                let name_w = (cols.name_w * 0.45).max(200.0 * s);
                self.r.text(&d.label, Rect::new(cols.name_x + 30.0 * s, ry, name_w, rh), 12.5 * s, fg, Align::Left, false);
                if d.total > 0 {
                    let bx = cols.name_x + 30.0 * s + name_w + 10.0 * s;
                    let bw = (l.content.x + l.content.w - 24.0 * s - bx - 200.0 * s).max(60.0 * s);
                    let used = 1.0 - d.free as f32 / d.total as f32;
                    let bh = 6.0 * s;
                    let byy = ry + (rh - bh) / 2.0;
                    self.r.round_rect(Rect::new(bx, byy, bw, bh), bh / 2.0, field);
                    let col = if used > 0.9 { [1.0, 0.36, 0.33, 1.0] } else { accent };
                    self.r.round_rect(Rect::new(bx, byy, (bw * used).max(bh), bh), bh / 2.0, col);
                    let txt = format!("{} livres de {}", fs::size_text(d.free), fs::size_text(d.total));
                    self.r.text(&txt, Rect::new(bx + bw + 10.0 * s, ry, 190.0 * s, rh), 11.5 * s, dim, Align::Left, false);
                }
                hits.push((row, Hit::Drive(i)));
                continue;
            }
            let k = self.view[i];
            let key = icon_key(&self.all[k]);
            if !self.r.has_image(&key) {
                let e = &self.all[k];
                let real = key.starts_with("p:");
                let (icon, ty) = shell::icon_and_type(&e.path, e.is_dir, real);
                if let Some(h) = icon {
                    self.r.add_hicon(&key, h);
                    shell::destroy_icon(h);
                }
                if !e.is_dir && !ty.is_empty() && !self.types.contains_key(&e.ext) {
                    let ext = e.ext.clone();
                    self.types.insert(ext, ty);
                }
            }
            let e = self.all[k].clone();
            self.r.draw_image(&key, Rect::new(cols.name_x, ry + (rh - 20.0 * s) / 2.0, 20.0 * s, 20.0 * s), if e.hidden() { 0.5 } else { 1.0 });
            let name_rect = Rect::new(cols.name_x + 30.0 * s, ry, cols.name_w - 52.0 * s, rh);
            if self.edit == Some(Edit::Rename(i)) {
                let box_r = Rect::new(name_rect.x - 4.0 * s, ry + 3.0 * s, name_rect.w + 8.0 * s, rh - 6.0 * s);
                self.r.round_rect(box_r, 5.0 * s, [0.0, 0.0, 0.0, 0.7]);
                self.r.round_rect(Rect::new(box_r.x, box_r.y + box_r.h - 2.0 * s, box_r.w, 2.0 * s), 1.0 * s, accent);
                draw_edit(&mut self.r, &self.text, self.caret, Rect::new(name_rect.x, ry, name_rect.w, rh), 12.5 * s, fg, accent);
            } else {
                self.r.text(&e.name, name_rect, 12.5 * s, if e.hidden() { dim } else { fg }, Align::Left, false);
            }
            // status do OneDrive
            let cg = match e.cloud {
                Cloud::Online => Some((G_CLOUD, dim)),
                Cloud::Local => Some((G_CHECK, [0.4, 0.8, 0.5, 1.0])),
                Cloud::Pinned => Some((G_CHECK, accent)),
                Cloud::None => None,
            };
            if let Some((g, c)) = cg {
                self.r.icon(g, Rect::new(cols.name_x + cols.name_w - 18.0 * s, ry, 18.0 * s, rh), 10.0 * s, c);
            }
            if cols.date_w > 0.0 {
                self.r.text(&fs::date_text(e.modified), Rect::new(cols.date_x, ry, cols.date_w - 8.0 * s, rh), 12.0 * s, dim, Align::Left, false);
            }
            if cols.type_w > 0.0 {
                let ty = self.type_of(k);
                self.r.text(&ty, Rect::new(cols.type_x, ry, cols.type_w - 8.0 * s, rh), 12.0 * s, dim, Align::Left, false);
            }
            if !e.is_dir {
                self.r.text(&fs::size_text(e.size), Rect::new(cols.size_x, ry, cols.size_w, rh), 12.0 * s, dim, Align::Right, false);
            }
            hits.push((row, Hit::Row(i)));
        }
        if count == 0 {
            let msg = match &self.error {
                Some(e) => e.clone(),
                None if !self.search.is_empty() => "Nenhum item corresponde à pesquisa".into(),
                None => "Esta pasta está vazia".into(),
            };
            self.r.text(&msg, Rect::new(l.list.x, l.list.y + 40.0 * s, l.list.w, 30.0 * s), 13.0 * s, dim, Align::Center, false);
        }
        self.r.pop_clip();
        // barra de rolagem
        let total = count as f32 * rh;
        if total > l.list.h {
            let bh = (l.list.h * l.list.h / total).max(30.0 * s);
            let byy = l.list.y + (l.list.h - bh) * (self.scroll / (total - l.list.h)).clamp(0.0, 1.0);
            self.r.round_rect(Rect::new(l.content.x + l.content.w - 6.0 * s, byy, 3.0 * s, bh), 1.5 * s, with_alpha(fg, 0.25));
        }

        // ----- barra de status -----
        self.r.hline(l.status.x, l.status.y, l.status.w + l.preview.w, line);
        let n = count;
        let mut st = format!("{n} {}", if n == 1 { "item" } else { "itens" });
        if let Some(e) = self.selected() {
            st.push_str("   ·   1 item selecionado");
            if !e.is_dir {
                st.push_str(&format!("   ·   {}", fs::size_text(e.size)));
            }
        }
        if let (Some(err), true) = (&self.error, count > 0) {
            st.push_str(&format!("   ·   {err}"));
        }
        self.r.text(&st, Rect::new(l.status.x + 14.0 * s, l.status.y, l.status.w - 28.0 * s, l.status.h), 11.5 * s, dim, Align::Left, false);

        // ----- painel de prévia -----
        if l.preview.w > 0.0 {
            self.r.round_rect(l.preview, 0.0, panel_c);
            self.r.vline(l.preview.x, l.preview.y, l.preview.h, line);
            let pad = 14.0 * s;
            let area = Rect::new(l.preview.x + pad, l.preview.y + pad, l.preview.w - pad * 2.0, l.preview.h - pad - 120.0 * s);
            let info_y = l.preview.y + l.preview.h - 110.0 * s;
            match &self.preview_kind {
                PreviewKind::Nothing => {
                    self.r.text("Selecione um arquivo para ver a prévia", area, 12.5 * s, dim, Align::Center, false);
                }
                PreviewKind::Handler => {} // o Windows desenha numa janela filha
                PreviewKind::Thumb(k) => {
                    let k = k.clone();
                    self.r.draw_image(&k, area, 1.0);
                }
                PreviewKind::Text(lines) => {
                    let lh = 17.0 * s;
                    self.r.push_clip(area);
                    for (i, ln) in lines.iter().enumerate() {
                        let yy = area.y + i as f32 * lh;
                        if yy > area.y + area.h {
                            break;
                        }
                        self.r.text(ln, Rect::new(area.x, yy, area.w, lh), 11.5 * s, fg, Align::Left, false);
                    }
                    self.r.pop_clip();
                }
                PreviewKind::Cloud => {
                    self.r.icon(G_CLOUD, Rect::new(area.x, area.y + area.h * 0.25, area.w, 50.0 * s), 30.0 * s, dim);
                    self.r.text("Este arquivo está só no OneDrive", Rect::new(area.x, area.y + area.h * 0.25 + 56.0 * s, area.w, 20.0 * s), 12.5 * s, fg, Align::Center, false);
                    let br = Rect::new(area.x + area.w / 2.0 - 90.0 * s, area.y + area.h * 0.25 + 90.0 * s, 180.0 * s, 32.0 * s);
                    self.r.round_rect(br, 16.0 * s, if self.hover == Some(Hit::DownloadPreview) { accent } else { with_alpha(accent, 0.8) });
                    self.r.text("Baixar e mostrar", br, 12.0 * s, [0.0, 0.0, 0.0, 1.0], Align::Center, true);
                    hits.push((br, Hit::DownloadPreview));
                }
                PreviewKind::Folder => {
                    if let Some(e) = self.selected() {
                        let key = icon_key(e);
                        self.r.draw_image(&key, Rect::new(area.x + area.w / 2.0 - 32.0 * s, area.y + area.h * 0.3, 64.0 * s, 64.0 * s), 1.0);
                    }
                }
                PreviewKind::None => {
                    if let Some(e) = self.selected() {
                        let key = icon_key(e);
                        self.r.draw_image(&key, Rect::new(area.x + area.w / 2.0 - 32.0 * s, area.y + area.h * 0.3, 64.0 * s, 64.0 * s), 1.0);
                    }
                    self.r.text("Sem prévia para este tipo de arquivo", Rect::new(area.x, area.y + area.h * 0.3 + 76.0 * s, area.w, 20.0 * s), 12.0 * s, dim, Align::Center, false);
                }
            }
            if let Some(e) = self.selected().cloned() {
                let ix = l.preview.x + pad;
                let iw = l.preview.w - pad * 2.0;
                self.r.hline(ix, info_y - 8.0 * s, iw, line);
                self.r.text(&e.name, Rect::new(ix, info_y, iw, 22.0 * s), 13.5 * s, fg, Align::Left, true);
                let ty = if e.is_dir { "Pasta de arquivos".to_string() } else { self.types.get(&e.ext).cloned().unwrap_or_default() };
                let mut lines = vec![ty];
                if !e.is_dir {
                    lines.push(format!("Tamanho: {}", fs::size_text(e.size)));
                }
                lines.push(format!("Modificado em {}", fs::date_text(e.modified)));
                match e.cloud {
                    Cloud::Online => lines.push("OneDrive: disponível quando estiver online".into()),
                    Cloud::Local => lines.push("OneDrive: disponível neste dispositivo".into()),
                    Cloud::Pinned => lines.push("OneDrive: sempre neste dispositivo".into()),
                    Cloud::None => {}
                }
                for (j, t) in lines.iter().enumerate() {
                    self.r.text(t, Rect::new(ix, info_y + 24.0 * s + j as f32 * 18.0 * s, iw, 18.0 * s), 11.5 * s, dim, Align::Left, false);
                }
            }
        }

        self.hits = hits;
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        // o último que cabe ganha: os itens específicos vêm depois de "Content"
        self.hits.iter().rev().find(|(r, h)| r.contains(x, y) && *h != Hit::Content).map(|(_, h)| *h).or_else(|| self.hits.iter().find(|(r, h)| r.contains(x, y) && *h == Hit::Content).map(|(_, h)| *h))
    }

    // ---------- entrada ----------

    fn click(&mut self, x: f32, y: f32) {
        let hit = self.hit(x, y);
        if let Some(Edit::Rename(_)) = self.edit {
            if !matches!(hit, Some(Hit::Row(i)) if Some(Edit::Rename(i)) == self.edit) {
                self.commit_rename();
            }
        } else if self.edit.is_some() && !matches!(hit, Some(Hit::Address) | Some(Hit::Search)) {
            self.edit = None;
        }
        match hit {
            Some(Hit::Back) => self.go_back(),
            Some(Hit::Fwd) => self.go_fwd(),
            Some(Hit::Up) => self.go_up(),
            Some(Hit::Refresh) => {
                self.refresh();
                self.update_preview(false);
            }
            Some(Hit::Address) => {
                if self.edit != Some(Edit::Address) {
                    self.text = self.path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                    self.caret = self.text.chars().count();
                    self.edit = Some(Edit::Address);
                }
            }
            Some(Hit::Search) => {
                if self.edit != Some(Edit::Search) {
                    self.caret = self.search.chars().count();
                    self.edit = Some(Edit::Search);
                }
            }
            Some(Hit::ToggleHidden) => {
                self.show_hidden = !self.show_hidden;
                self.resort();
            }
            Some(Hit::TogglePreview) => {
                self.show_preview = !self.show_preview;
                self.update_preview(false);
            }
            Some(Hit::Side(i)) => {
                if let Some(Side::Item { path, .. }) = self.side.get(i).cloned() {
                    self.navigate(path, true);
                }
            }
            Some(Hit::Header(k)) => {
                if self.sort == k {
                    self.desc = !self.desc;
                } else {
                    self.sort = k;
                    self.desc = matches!(k, SortKey::Modified | SortKey::Size);
                }
                let keep = self.selected().map(|e| e.path.clone());
                self.resort();
                self.sel = keep.and_then(|p| self.view.iter().position(|&k| self.all[k].path == p));
            }
            Some(Hit::Row(i)) | Some(Hit::Drive(i)) => self.select(Some(i)),
            Some(Hit::Content) => self.select(None),
            Some(Hit::DownloadPreview) => self.update_preview(true),
            None => {}
        }
        self.invalidate();
    }

    fn double_click(&mut self, x: f32, y: f32) {
        match self.hit(x, y) {
            Some(Hit::Row(i)) | Some(Hit::Drive(i)) => {
                self.sel = Some(i);
                self.open_selected();
            }
            Some(Hit::Address) => {}
            _ => {}
        }
    }

    fn wheel(&mut self, delta: i16) {
        let step = ROW_H * self.s * 3.0 * (delta as f32 / 120.0);
        self.scroll = (self.scroll - step).clamp(0.0, self.max_scroll());
        self.invalidate();
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        let h = self.hit(x, y).filter(|h| *h != Hit::Content);
        if h != self.hover {
            self.hover = h;
            self.invalidate();
        }
    }

    fn char_in(&mut self, ch: u32) {
        let Some(edit) = self.edit else {
            // digitar com a lista em foco pula para o primeiro nome que começa assim
            if let Some(c) = char::from_u32(ch).filter(|c| !c.is_control()) {
                let c = c.to_lowercase().next().unwrap_or(c);
                if self.path.is_some() {
                    let start = self.sel.map(|i| i + 1).unwrap_or(0);
                    let n = self.view.len();
                    if let Some(i) = (0..n).map(|j| (start + j) % n).find(|&i| self.all[self.view[i]].name.to_lowercase().starts_with(c)) {
                        self.select(Some(i));
                    }
                }
            }
            return;
        };
        match ch {
            0x0D => match edit {
                Edit::Address => {
                    let t = self.text.trim().trim_matches('"').to_string();
                    self.edit = None;
                    let expanded = expand_env(&t);
                    if t.is_empty() || t.eq_ignore_ascii_case("este computador") {
                        self.navigate(None, true);
                    } else if Path::new(&expanded).is_dir() {
                        self.navigate(Some(PathBuf::from(expanded)), true);
                    } else if Path::new(&expanded).exists() {
                        shell::open(Path::new(&expanded));
                    } else {
                        self.error = Some(format!("Não encontrei \"{t}\""));
                    }
                }
                Edit::Search => self.edit = None,
                Edit::Rename(_) => self.commit_rename(),
            },
            0x1B => {
                if edit == Edit::Search {
                    self.search.clear();
                    self.resort();
                }
                self.edit = None;
            }
            _ => {
                if edit == Edit::Search {
                    crate::edit_char(&mut self.search, &mut self.caret, ch);
                    self.sel = None;
                    self.scroll = 0.0;
                    self.resort();
                } else {
                    crate::edit_char(&mut self.text, &mut self.caret, ch);
                }
            }
        }
        self.invalidate();
    }

    /// Teclas especiais. Devolve true se tratou.
    fn key(&mut self, vk: u16, alt: bool) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        if alt {
            match vk {
                v if v == VK_LEFT.0 => self.go_back(),
                v if v == VK_RIGHT.0 => self.go_fwd(),
                v if v == VK_UP.0 => self.go_up(),
                v if v == VK_RETURN.0 => {
                    if let Some(e) = self.selected() {
                        shell::show_properties(self.hwnd, &e.path.clone());
                    }
                }
                _ => return false,
            }
            return true;
        }
        if let Some(edit) = self.edit {
            let target = match edit {
                Edit::Search => &mut self.search,
                _ => &mut self.text,
            };
            let n = target.chars().count();
            match vk {
                v if v == VK_LEFT.0 => self.caret = self.caret.saturating_sub(1),
                v if v == VK_RIGHT.0 => self.caret = (self.caret + 1).min(n),
                v if v == VK_HOME.0 => self.caret = 0,
                v if v == VK_END.0 => self.caret = n,
                v if v == VK_DELETE.0 => {
                    if self.caret < n {
                        let mut c: Vec<char> = target.chars().collect();
                        c.remove(self.caret);
                        *target = c.into_iter().collect();
                        if edit == Edit::Search {
                            self.resort();
                        }
                    }
                }
                _ => return false,
            }
            self.invalidate();
            return true;
        }
        let n = self.item_count();
        let page = (self.layout().list.h / (ROW_H * self.s)).floor().max(1.0) as usize;
        match vk {
            v if v == VK_DOWN.0 => self.select(Some(self.sel.map(|i| (i + 1).min(n.saturating_sub(1))).unwrap_or(0))),
            v if v == VK_UP.0 => self.select(Some(self.sel.map(|i| i.saturating_sub(1)).unwrap_or(0))),
            v if v == VK_NEXT.0 => self.select(Some(self.sel.map(|i| (i + page).min(n.saturating_sub(1))).unwrap_or(0))),
            v if v == VK_PRIOR.0 => self.select(Some(self.sel.map(|i| i.saturating_sub(page)).unwrap_or(0))),
            v if v == VK_HOME.0 && n > 0 => self.select(Some(0)),
            v if v == VK_END.0 && n > 0 => self.select(Some(n - 1)),
            v if v == VK_RETURN.0 => self.open_selected(),
            v if v == VK_BACK.0 => self.go_up(),
            v if v == VK_F5.0 => self.refresh(),
            v if v == VK_F2.0 => self.begin_rename(),
            v if v == VK_DELETE.0 => self.verb("delete", true),
            v if v == VK_ESCAPE.0 => self.select(None),
            v if v == VK_APPS.0 => {
                let l = self.layout();
                let y = self.sel.map(|i| l.list.y + i as f32 * ROW_H * self.s - self.scroll + ROW_H * self.s).unwrap_or(l.list.y);
                self.menu(self.sel.is_some(), (l.content.x + 40.0 * self.s) as i32, y as i32);
            }
            0x4C if ctrl => {
                // Ctrl+L: endereço
                self.text = self.path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                self.caret = self.text.chars().count();
                self.edit = Some(Edit::Address);
            }
            0x45 | 0x46 if ctrl => {
                // Ctrl+E / Ctrl+F: pesquisar
                if self.path.is_some() {
                    self.caret = self.search.chars().count();
                    self.edit = Some(Edit::Search);
                }
            }
            0x43 if ctrl => self.verb("copy", true),
            0x58 if ctrl => self.verb("cut", true),
            0x56 if ctrl => self.verb("paste", false),
            0x4E if ctrl && shift => self.new_folder(),
            0x48 if ctrl => {
                self.show_hidden = !self.show_hidden;
                self.resort();
            }
            0x50 if ctrl => {
                self.show_preview = !self.show_preview;
                self.update_preview(false);
            }
            0x57 if ctrl => unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            },
            _ => return false,
        }
        self.invalidate();
        true
    }

    fn resized(&mut self) {
        let mut rc = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut rc);
        }
        let _ = self.r.resize((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
        self.scroll = self.scroll.min(self.max_scroll());
        if let Some(p) = &self.preview {
            p.set_rect(self.preview_host_rect());
        }
        if self.layout().preview.w <= 0.0 && self.preview.is_some() {
            self.close_preview();
        }
        self.invalidate();
    }
}

impl Drop for Explorer {
    fn drop(&mut self) {
        self.preview = None;
        if self.watch_stop != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(self.watch_stop as _));
            }
        }
    }
}

struct Layout {
    tool: Rect,
    side: Rect,
    content: Rect,
    header: Rect,
    list: Rect,
    preview: Rect,
    status: Rect,
}

struct Cols {
    name_x: f32,
    name_w: f32,
    date_x: f32,
    date_w: f32,
    type_x: f32,
    type_w: f32,
    size_x: f32,
    size_w: f32,
}

fn icon_key(e: &Entry) -> String {
    // pastas personalizadas (somente leitura/sistema) e .exe/.lnk têm ícone próprio
    let custom_dir = e.is_dir && e.attrs & 0x5 != 0;
    if (custom_dir || shell::has_own_icon(&e.ext)) && e.cloud != Cloud::Online {
        format!("p:{}", e.path.display())
    } else if e.is_dir {
        "dir".into()
    } else {
        format!("e:{}", e.ext)
    }
}

fn normalize(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if s.len() == 2 && s.ends_with(':') {
        return PathBuf::from(format!("{s}\\"));
    }
    p.to_path_buf()
}

fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        if let Some(j) = after.find('%') {
            let var = &after[..j];
            out.push_str(&std::env::var(var).unwrap_or_else(|_| format!("%{var}%")));
            rest = &after[j + 1..];
        } else {
            out.push('%');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// "OneDrive › Documentos › Faturas" (ou caminho com ›).
fn breadcrumb(p: &Path, onedrive: &[PathBuf]) -> String {
    let labels = fs::onedrive_roots();
    for root in onedrive {
        if let Ok(rel) = p.strip_prefix(root) {
            let label = labels.iter().find(|(_, q)| q == root).map(|(l, _)| l.clone());
            let mut parts = vec![label.unwrap_or_else(|| root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "OneDrive".into()))];
            parts.extend(rel.iter().map(|c| c.to_string_lossy().to_string()));
            return parts.join("  ›  ");
        }
    }
    let mut parts: Vec<String> = Vec::new();
    for c in p.components() {
        let t = c.as_os_str().to_string_lossy().trim_end_matches('\\').to_string();
        if !t.is_empty() {
            parts.push(t);
        }
    }
    parts.join("  ›  ")
}

fn draw_edit(r: &mut Renderer, text: &str, caret: usize, rect: Rect, size: f32, fg: Color, accent: Color) {
    let s = r.scale;
    let before: String = text.chars().take(caret).collect();
    let tw = r.text_width(&before, size, false);
    let shift = (tw - rect.w + 4.0 * s).max(0.0);
    r.push_clip(rect);
    r.text_raw(text, rect.x - shift, rect.y, rect.h, size, fg, false);
    r.round_rect(Rect::new(rect.x - shift + tw, rect.y + rect.h * 0.25, 1.5 * s, rect.h * 0.5), 0.0, accent);
    r.pop_clip();
}

const TEXT_EXT: &[&str] = &[
    "txt", "md", "log", "csv", "json", "toml", "yaml", "yml", "xml", "ini", "cfg", "conf", "rs", "py", "js", "ts", "tsx", "jsx", "css", "scss", "html", "htm", "c", "h", "cpp", "hpp", "cs", "java", "go", "kt", "sh", "ps1", "bat", "cmd", "sql", "lua", "env", "gitignore",
];

fn text_preview(e: &Entry) -> Option<Vec<String>> {
    if !TEXT_EXT.contains(&e.ext.as_str()) || e.size > 4 * 1024 * 1024 {
        return None;
    }
    use std::io::Read;
    let mut f = std::fs::File::open(&e.path).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    let text = String::from_utf8_lossy(&buf);
    Some(text.lines().take(400).map(|l| l.replace('\t', "    ")).collect())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // submenus do menu de contexto do Windows (precisa vir antes de tudo)
    if let Some(r) = shell::forward_menu_msg(msg, wp, lp) {
        return r;
    }
    let xy = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            with_exp(|e| e.paint(hdc));
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            with_exp(|e| e.resized());
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: 640, y: 420 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            with_exp(|e| {
                e.s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
                e.r.set_scale(e.s);
                e.r.clear_images();
                e.resized();
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy();
            with_exp(|e| e.click(x, y));
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hwnd);
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = xy();
            with_exp(|e| e.double_click(x, y));
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            // o menu do Windows pode chamar a janela de volta: não segura o estado durante o menu
            let target = with_exp(|e| {
                let h = e.hit(x, y);
                if let Some(Hit::Row(i)) = h {
                    e.sel = Some(i);
                } else if h == Some(Hit::Content) {
                    e.sel = None;
                }
                e.invalidate();
                (e.path.clone(), e.selected().map(|x| x.path.clone()), h)
            });
            let _ = UpdateWindow(hwnd);
            if let Some((Some(folder), sel, h)) = target {
                let items = match h {
                    Some(Hit::Row(_)) => sel.into_iter().collect::<Vec<_>>(),
                    Some(Hit::Content) => Vec::new(),
                    _ => return LRESULT(0),
                };
                let mut pt = POINT { x: x as i32, y: y as i32 };
                let _ = ClientToScreen(hwnd, &mut pt);
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                match shell::context_menu(hwnd, &folder, &items, pt, shift) {
                    shell::MenuResult::Rename => {
                        with_exp(|e| e.begin_rename());
                    }
                    shell::MenuResult::Changed => {
                        SetTimer(hwnd, T_REFRESH, 300, None);
                    }
                    shell::MenuResult::None => {}
                }
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            with_exp(|e| e.mouse_move(x, y));
        }
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xffff) as u16 as i16;
            with_exp(|e| e.wheel(d));
        }
        WM_XBUTTONUP => {
            let b = ((wp.0 >> 16) & 0xffff) as u16;
            with_exp(|e| if b == 1 { e.go_back() } else { e.go_fwd() });
            return LRESULT(1);
        }
        WM_CHAR => {
            with_exp(|e| e.char_in(wp.0 as u32));
        }
        WM_KEYDOWN => {
            if with_exp(|e| e.key(wp.0 as u16, false)).unwrap_or(false) {
                return LRESULT(0);
            }
        }
        WM_SYSKEYDOWN => {
            if with_exp(|e| e.key(wp.0 as u16, true)).unwrap_or(false) {
                return LRESULT(0);
            }
        }
        WM_TIMER => {
            let _ = KillTimer(hwnd, wp.0);
            match wp.0 {
                T_REFRESH => {
                    with_exp(|e| e.refresh());
                }
                T_PREVIEW => {
                    with_exp(|e| e.update_preview(false));
                }
                _ => {}
            }
        }
        WM_DIRCHANGED => {
            let gen = wp.0 as u64;
            with_exp(|e| {
                if e.watch_gen == gen {
                    SetTimer(hwnd, T_REFRESH, 250, None);
                }
            });
        }
        WM_CLOSE => {
            // solta a prévia antes da janela sumir
            with_exp(|e| e.close_preview());
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            EXP.with(|x| {
                if let Ok(mut g) = x.try_borrow_mut() {
                    *g = None; // devolve memória (renderizador, ícones, prévia)
                }
            });
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crumbs() {
        let od = vec![PathBuf::from(r"C:\Users\x\OneDrive")];
        assert!(breadcrumb(Path::new(r"C:\Users\x\OneDrive\Docs\A"), &od).ends_with("Docs  ›  A"));
        assert_eq!(breadcrumb(Path::new(r"D:\Jogos"), &od), "D:  ›  Jogos");
    }

    #[test]
    fn env() {
        std::env::set_var("ILHOTA_T", "C:\\x");
        assert_eq!(expand_env("%ILHOTA_T%\\y"), "C:\\x\\y");
    }
}
