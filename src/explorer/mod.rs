//! Explorador de arquivos da Ilhota (Alt+X). Uma janela comum (aparece no
//! Alt+Tab), desenhada com o mesmo renderizador da ilha. Só existe enquanto
//! está aberta: fechar devolve toda a memória.

pub mod batch;
pub mod dnd;
pub mod fs;
mod grade;
mod pares;
pub mod shell;
pub mod sizes;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_ATTRIBUTES, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{RegisterDragDrop, RevokeDragDrop};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::render::{with_alpha, Align, Color, Rect, Renderer};
use fs::{Cloud, Entry, SortKey};

const WM_DIRCHANGED: u32 = WM_APP + 50;
const T_REFRESH: usize = 1;
const T_PREVIEW: usize = 2;
const T_THUMBS: usize = 3;
const WM_SEARCH: u32 = WM_APP + 51;
const WM_QUICK: u32 = WM_APP + 52;
const WM_SIZES: u32 = WM_APP + 53;
const WM_SORTMENU: u32 = WM_APP + 54;
/// Fica em UI::Controls no windows-rs (feature que não usamos).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Parou de digitar na busca: procura nas subpastas sozinho.
const T_DEEP: usize = 4;
const T_UNDO: usize = 5;
/// Relê a cesta e os celulares de tempos em tempos (a pintura só lê a cópia).
const T_CACHES: usize = 6;
const CACHES_MS: u32 = 3000;
/// A cesta mudou em outra janela: relê.
const WM_CACHES: u32 = WM_APP + 55;
/// Quanto tempo a barra "Desfazer" fica à mostra.
const UNDO_SECS: u64 = 10;

// medidas em px lógicos
const TABS_H: f32 = 38.0;
const TOOL_H: f32 = 48.0;
/// Barra de comandos (Nova pasta, recortar, copiar...).
const CMD_H: f32 = 44.0;
/// Espaço entre os cartões (lista, prévia) e a borda.
const GAP: f32 = 8.0;
const SIDE_W: f32 = 232.0;
const PREV_W: f32 = 380.0;
const PREV_HEAD: f32 = 40.0;
const HEAD_H: f32 = 32.0;
const ROW_H: f32 = 32.0;
const STATUS_H: f32 = 28.0;
const SIDE_ROW: f32 = 30.0;
const TILE_W: f32 = 124.0;
const TILE_H: f32 = 156.0;
const THUMB: f32 = 92.0;
const DRAG_START: f32 = 6.0;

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
const G_CLOSE: char = '\u{E711}';
const G_ADD: char = '\u{E710}';
const G_LIST: char = '\u{E8FD}';
const G_GRID: char = '\u{E80A}';
const G_EYE: char = '\u{E7B3}';

struct Pal {
    /// Barra de ferramentas/comandos e a aba ativa.
    bar: Color,
    /// Sombra/realce em cima dos cartões (barra "Desfazer").
    raised: Color,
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
        // camadas: fundo (abas e lateral) < barras < cartões (lista e prévia)
        Pal {
            bar: [0.118, 0.122, 0.138, 1.0],
            raised: [0.2, 0.205, 0.228, 1.0],
            bg: [0.137, 0.141, 0.16, 1.0],
            side: [0.078, 0.081, 0.093, 1.0],
            panel: [0.137, 0.141, 0.16, 1.0],
            fg: [0.94, 0.94, 0.96, 1.0],
            dim: [0.6, 0.61, 0.66, 1.0],
            line: [1.0, 1.0, 1.0, 0.065],
            hover: [1.0, 1.0, 1.0, 0.055],
            sel: [accent[0], accent[1], accent[2], 0.22],
            accent,
            field: [1.0, 1.0, 1.0, 0.055],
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
    ToggleView,
    ClosePreview,
    /// Fundo escurecido da visualização rápida (clicar fecha).
    LookBg,
    Tab(usize),
    TabClose(usize),
    NewTab,
    Side(usize),
    Header(SortKey),
    Row(usize),
    Drive(usize),
    Content,
    DownloadPreview,
    /// Item `i` da lista da prévia de pasta.
    PeekItem(usize),
    Undo,
    UndoClose,
    CleanNow,
    CleanShow,
    CleanLater,
    BasketMove,
    BasketCopy,
    BasketClear,
    /// Parte `i` do caminho na barra de endereço.
    Crumb(usize),
    /// Botão da barra de comandos.
    Cmd(u8),
    Sort,
    /// Botões da janela (a barra de título é a faixa das abas).
    WinMin,
    WinMax,
    WinClose,
}

/// O que a barra "Desfazer" sabe reverter.
enum UndoOp {
    /// (nome agora, nome antes)
    Renamed(Vec<(PathBuf, PathBuf)>),
    /// Foram para a Lixeira daqui.
    Trashed(Vec<PathBuf>),
    /// Criados (cópias, pasta nova, zip...): desfazer manda para a Lixeira.
    Created(Vec<PathBuf>),
    /// (onde está agora, onde estava)
    Moved(Vec<(PathBuf, PathBuf)>),
    /// Só um aviso (nada para desfazer).
    Info,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edit {
    Address,
    Search,
    /// Renomeando o item `view[i]`.
    Rename(usize),
    /// Nome base para renomear estes itens em lote (na barra de endereço).
    Batch,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ViewMode {
    List,
    Grid,
}

enum PreviewKind {
    Nothing,
    Handler,
    Thumb(String),
    Text(Vec<String>),
    /// Arquivo só na nuvem: precisa de um clique para baixar.
    Cloud,
    /// O que tem dentro da pasta selecionada.
    Folder(Box<FolderPeek>),
    Many,
    None,
}

struct FolderPeek {
    items: Vec<Entry>,
    dirs: usize,
    files: usize,
    bytes: u64,
    err: Option<String>,
}

/// Lê a pasta para a prévia: pastas primeiro, em ordem natural. Não abre os
/// arquivos (nada do OneDrive é baixado).
fn folder_peek(dir: &Path, onedrive: &[PathBuf], show_hidden: bool) -> FolderPeek {
    match fs::list(dir, onedrive) {
        Ok(mut items) => {
            items.retain(|e| show_hidden || !e.hidden());
            fs::sort(&mut items, fs::SortKey::Name, false, &|_| String::new());
            let dirs = items.iter().filter(|e| e.is_dir).count();
            let bytes = items.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
            FolderPeek { dirs, files: items.len() - dirs, bytes, items, err: None }
        }
        Err(e) => FolderPeek { items: Vec::new(), dirs: 0, files: 0, bytes: 0, err: Some(e) },
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Altura total dos itens da lateral (com as margens de cima e de baixo).
fn side_content_h(items: &[Side], s: f32) -> f32 {
    let rows: f32 = items
        .iter()
        .map(|it| match it {
            Side::Header(_) => 28.0 * s,
            Side::Item { usage, .. } => SIDE_ROW * s + if usage.is_some() { 10.0 * s } else { 0.0 },
        })
        .sum();
    rows + 16.0 * s
}

/// Rolagem válida: de 0 até o que sobra do conteúdo além da área visível.
fn clamp_scroll(scroll: f32, content_h: f32, view_h: f32) -> f32 {
    scroll.clamp(0.0, (content_h - view_h).max(0.0))
}

/// Parte de `r` que fica dentro de `area` (None se ficou toda fora).
fn clip_rect(r: Rect, area: Rect) -> Option<Rect> {
    if r.x >= area.x && r.y >= area.y && r.x + r.w <= area.x + area.w && r.y + r.h <= area.y + area.h {
        return Some(r); // inteiro dentro: o mesmo retângulo, sem arredondar
    }
    let (x0, y0) = (r.x.max(area.x), r.y.max(area.y));
    let (x1, y1) = ((r.x + r.w).min(area.x + area.w), (r.y + r.h).min(area.y + area.h));
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

#[derive(Clone)]
enum Side {
    Header(&'static str),
    Item { label: String, path: Option<PathBuf>, glyph: char, usage: Option<f32>, tag: Option<u8> },
}

/// O que cada aba lembra.
#[derive(Clone, Default)]
struct TabState {
    path: Option<PathBuf>,
    back: Vec<Option<PathBuf>>,
    fwd: Vec<Option<PathBuf>>,
    scroll: f32,
    focus: Option<PathBuf>,
}

struct Explorer {
    hwnd: HWND,
    r: Renderer,
    pal: Pal,
    s: f32,
    // aba atual
    path: Option<PathBuf>,
    back: Vec<Option<PathBuf>>,
    fwd: Vec<Option<PathBuf>>,
    tabs: Vec<TabState>,
    active: usize,
    // conteúdo
    all: Vec<Entry>,
    view: Vec<usize>,
    drives: Vec<fs::Drive>,
    sort: SortKey,
    desc: bool,
    show_hidden: bool,
    mode: ViewMode,
    types: HashMap<String, String>,
    // seleção: `sel` é o item com foco; `multi` todos os selecionados
    sel: Option<usize>,
    multi: BTreeSet<usize>,
    anchor: Option<usize>,
    scroll: f32,
    /// Rolagem da barra lateral (muitos favoritos/discos não cabem).
    side_scroll: f32,
    hover: Option<Hit>,
    hits: Vec<(Rect, Hit)>,
    press: Option<(f32, f32, usize)>,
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
    thumbs_pending: bool,
    /// Busca nas subpastas em andamento / concluída.
    deep: Option<Deep>,
    /// Acesso rápido do Windows (chega em segundo plano).
    pinned_quick: Vec<PathBuf>,
    quick_loading: bool,
    /// Visualização rápida (espaço): a prévia grande no meio da janela.
    look: bool,
    /// Lateral: o que já foi lido (OneDrive e discos).
    side_od: Vec<(String, PathBuf)>,
    side_drives: Vec<fs::Drive>,
    /// Arrastando a aba `i` para mudar de lugar.
    tab_drag: Option<usize>,
    /// Linha do tempo (ordem por data): onde começa cada grupo em `view`.
    groups: Vec<(usize, String)>,
    /// Conta do tamanho das pastas em andamento (para cancelar).
    sizes_job: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Última ação que dá para desfazer: (texto, ação, quando).
    undo: Option<(String, UndoOp, std::time::Instant)>,
    /// Downloads: o que dá para jogar fora (arquivos, bytes).
    cleanup: Option<(Vec<PathBuf>, u64)>,
    /// Pastas das partes do caminho desenhadas (para o clique).
    crumb_paths: Vec<Option<PathBuf>>,
    /// Onde está o botão "Ordenar" (o menu abre embaixo dele).
    sort_btn: Rect,
    /// Botão da janela apertado (age ao soltar).
    win_press: Option<Hit>,
    /// Cópia da cesta (só o que existe) e dos celulares prontos: a pintura lê
    /// daqui, sem disco nem trava (ver `refresh_caches`).
    basket: Vec<PathBuf>,
    phones_gen: u64,
    phones: Vec<(String, String)>,
}

/// Busca nas subpastas: uma thread anda pelas pastas e entrega lotes.
struct Deep {
    query: String,
    gen: u64,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    inbox: std::sync::Arc<std::sync::Mutex<(Vec<Entry>, usize, bool)>>, // (novos, pastas vistas, terminou)
    scanned: usize,
    done: bool,
    /// Lista que não é busca (marcador): o texto da barra de status.
    label: Option<String>,
}

thread_local! {
    /// Janelas abertas (pode haver duas lado a lado): (hwnd, explorador).
    static EXPS: RefCell<Vec<(isize, std::rc::Rc<RefCell<Explorer>>)>> = const { RefCell::new(Vec::new()) };
    /// A que esteve na frente por último.
    static FRONT: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static LAST_PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static LAST_MODE: RefCell<Option<ViewMode>> = const { RefCell::new(None) };
    static LAST_SORT: RefCell<Option<(SortKey, bool)>> = const { RefCell::new(None) };
    /// Desenho de teste (`--explorer-snapshot`): a janela nunca aparece nem pega o foco.
    static OFFSCREEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Explorador desta janela. `None` se ela já está ocupada (mensagem que chega
/// no meio de outra: menu do Windows, arrasto...).
fn with_win<R>(hwnd: HWND, f: impl FnOnce(&mut Explorer) -> R) -> Option<R> {
    let rc = EXPS.with(|v| v.try_borrow().ok().and_then(|v| v.iter().find(|(h, _)| *h == hwnd.0 as isize).map(|(_, e)| e.clone())))?;
    let mut g = rc.try_borrow_mut().ok()?;
    Some(f(&mut g))
}

/// O explorador desta janela existe mas está ocupado (`with_win` daria `None`).
fn busy(hwnd: HWND) -> bool {
    EXPS.with(|v| match v.try_borrow() {
        Ok(v) => v.iter().find(|(h, _)| *h == hwnd.0 as isize).is_some_and(|(_, e)| e.try_borrow_mut().is_err()),
        Err(_) => true,
    })
}

/// A janela da frente (ou a última aberta).
fn front_hwnd() -> Option<HWND> {
    let f = FRONT.with(|f| f.get());
    EXPS.with(|v| {
        let v = v.try_borrow().ok()?;
        v.iter().find(|(h, _)| *h == f).or(v.last()).map(|(h, _)| HWND(*h as _))
    })
}

fn all_hwnds() -> Vec<HWND> {
    EXPS.with(|v| v.try_borrow().map(|v| v.iter().map(|(h, _)| HWND(*h as _)).collect()).unwrap_or_default())
}

fn with_exp<R>(f: impl FnOnce(&mut Explorer) -> R) -> Option<R> {
    with_win(front_hwnd()?, f)
}

/// `ilhota --explorer-snapshot <png> [pasta] [nº do item, "N!" = só ele] [grid]`: desenha o explorador num PNG.
pub fn snapshot(out: &str, folder: Option<PathBuf>, select: Option<usize>, single: bool, grid: bool) -> windows::core::Result<()> {
    batch::QUIET.store(true, std::sync::atomic::Ordering::Relaxed);
    OFFSCREEN.with(|o| o.set(true));
    create([0.35, 0.78, 0.98, 1.0])?;
    with_exp(|e| {
        unsafe {
            let _ = ShowWindow(e.hwnd, SW_HIDE);
        }
        // testes da lateral: ILHOTA_SNAP_ALTURA muda a altura; ILHOTA_SNAP_LATERAL rola a lateral (px ou "fim")
        let alt = std::env::var("ILHOTA_SNAP_ALTURA").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(780.0);
        let _ = e.r.resize((1240.0 * e.s) as i32, (alt * e.s) as i32);
        e.side_scroll = match std::env::var("ILHOTA_SNAP_LATERAL").ok().as_deref() {
            Some("fim") => f32::MAX,
            Some(v) => v.parse::<f32>().unwrap_or(0.0) * e.s,
            None => 0.0,
        };
        if grid {
            e.mode = ViewMode::Grid;
        }
        if folder.is_some() {
            e.navigate(folder.clone(), true);
        }
        e.new_tab(None);
        e.switch_tab(0);
        // ILHOTA_SNAP_ORDEM=nome: sem a linha do tempo (a ordem padrão é por data)
        if std::env::var("ILHOTA_SNAP_ORDEM").is_ok_and(|v| v == "nome") {
            e.sort_by(SortKey::Name, false);
        }
        if let Some(i) = select {
            let i = i.min(e.item_count().saturating_sub(1));
            e.click_item(i, false, false);
            if !single && e.item_count() > i + 2 {
                e.click_item(i + 2, true, false); // mostra seleção múltipla
            }
            e.update_preview(false);
            e.preview = None; // a prévia do Windows é outra janela: fica fora do PNG
        }
        // ILHOTA_SNAP_ROLAGEM rola a lista (px ou "fim"), para ver o meio de pastas grandes
        if let Ok(v) = std::env::var("ILHOTA_SNAP_ROLAGEM") {
            let px = if v == "fim" { f32::MAX } else { v.parse::<f32>().unwrap_or(0.0) * e.s };
            e.scroll = px.clamp(0.0, e.max_scroll());
        }
        e.hover = None;
        for _ in 0..6 {
            e.draw();
            let _ = e.r.save_png(out); // os primeiros quadros carregam ícones/miniaturas
        }
        e.draw();
        if let Err(err) = e.r.save_png(out) {
            eprintln!("snapshot: {err:?}");
        }
    });
    EXPS.with(|x| x.borrow_mut().clear());
    Ok(())
}

/// Alt+X: abre; se já está na frente, fecha; se está atrás, traz para a frente.
pub fn toggle(accent: Color) {
    if let Some(hwnd) = front_hwnd() {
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
        crate::log(&format!("explorador não abriu: {e:?}"));
    }
}

/// Botão da dock: traz o explorador para a frente, ou abre na última pasta.
pub fn show() {
    match front_hwnd() {
        Some(hwnd) => unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        },
        None => {
            let accent = *ACCENT.lock().unwrap();
            if let Err(e) = create(accent) {
                crate::log(&format!("explorador não abriu: {e:?}"));
            }
        }
    }
}

/// A janela do explorador está aberta?
pub fn is_open() -> bool {
    front_hwnd().is_some()
}

/// Pastas abrem aqui (e não no Explorer do Windows)?
pub static OWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// O celular da ilha (para "Enviar para o celular").
static PHONE: std::sync::Mutex<Option<crate::phone::Handle>> = std::sync::Mutex::new(None);

/// Muda a cada `set_phone`: a janela confere ao desenhar e relê a lista só então.
static PHONE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn set_phone(h: Option<crate::phone::Handle>) {
    if let Ok(mut p) = PHONE.lock() {
        *p = h;
    }
    PHONE_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn phones() -> Vec<(String, String)> {
    PHONE.lock().ok().and_then(|p| p.as_ref().map(|h| h.ready())).unwrap_or_default()
}

/// A cesta: arquivos juntados de pastas diferentes para mover/copiar de uma vez.
/// Vale para todas as janelas do explorador.
static BASKET: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
/// "Marcador" especial na lateral que abre a cesta.
const BASKET_TAG: u8 = 99;

fn basket() -> Vec<PathBuf> {
    let mut b = BASKET.lock().map(|b| b.clone()).unwrap_or_default();
    b.retain(|p| p.exists());
    b
}

fn basket_add(items: &[PathBuf]) {
    if let Ok(mut b) = BASKET.lock() {
        for p in items {
            if !b.contains(p) {
                b.push(p.clone());
            }
        }
    }
    basket_notify();
}

fn basket_remove(items: &[PathBuf]) {
    if let Ok(mut b) = BASKET.lock() {
        b.retain(|p| !items.contains(p));
    }
    basket_notify();
}

fn basket_clear() {
    if let Ok(mut b) = BASKET.lock() {
        b.clear();
    }
    basket_notify();
}

/// As outras janelas abertas também mostram a cesta: avisa para relerem.
fn basket_notify() {
    for h in all_hwnds() {
        unsafe {
            let _ = PostMessageW(h, WM_CACHES, WPARAM(0), LPARAM(0));
        }
    }
}

/// Todos os selecionados são arquivos? Usa o que a listagem já sabe (sem ir ao disco).
fn only_files(multi: &BTreeSet<usize>, view: &[usize], all: &[Entry]) -> bool {
    !multi.is_empty() && multi.iter().filter_map(|&i| view.get(i)).all(|&k| all.get(k).is_some_and(|e| !e.is_dir))
}

static ACCENT: std::sync::Mutex<Color> = std::sync::Mutex::new([0.29, 0.62, 1.0, 1.0]);

/// A janela principal avisa a opção e a cor de destaque.
pub fn set_defaults(own: bool, accent: Color) {
    OWN.store(own, std::sync::atomic::Ordering::Relaxed);
    *ACCENT.lock().unwrap() = accent;
}

/// Abre a pasta (com o arquivo selecionado) no nosso explorador, ou no do
/// Windows se a opção estiver desligada.
pub fn open_folder(folder: &std::path::Path, select: Option<&std::path::Path>) {
    if !OWN.load(std::sync::atomic::Ordering::Relaxed) {
        match select {
            Some(f) => crate::launcher_sys::reveal(&f.display().to_string()),
            None => crate::launcher_sys::open(&folder.display().to_string()),
        }
        return;
    }
    let accent = *ACCENT.lock().unwrap();
    open_at(accent, folder, select);
}

/// Abre o explorador da Ilhota nesta pasta (e com este arquivo selecionado).
/// Já aberto: navega e traz para a frente.
pub fn open_at(accent: Color, folder: &std::path::Path, select: Option<&std::path::Path>) {
    let exists = front_hwnd().is_some();
    if !exists {
        LAST_PATH.with(|l| *l.borrow_mut() = Some(folder.to_path_buf()));
        if let Err(e) = create(accent) {
            crate::log(&format!("explorador não abriu: {e:?}"));
            return;
        }
    }
    let hwnd = with_exp(|x| {
        if exists {
            x.navigate(Some(folder.to_path_buf()), true);
        }
        if let Some(sel) = select {
            let want = sel.to_string_lossy().to_lowercase();
            if let Some(i) = x.view.iter().position(|&k| x.all.get(k).is_some_and(|en| en.path.to_string_lossy().to_lowercase() == want)) {
                x.sel = Some(i);
                x.multi.clear();
                x.multi.insert(i);
                x.anchor = Some(i);
            }
        }
        x.invalidate();
        x.hwnd
    });
    if let Some(h) = hwnd {
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        }
    }
}

/// F3: duas janelas lado a lado (abre a segunda na mesma pasta se precisar).
/// F3 de novo com as duas abertas: volta a arrumar lado a lado.
fn split(from: HWND) {
    let path = with_win(from, |e| e.path.clone()).flatten();
    if all_hwnds().len() < 2 {
        LAST_PATH.with(|l| *l.borrow_mut() = path);
        let accent = *ACCENT.lock().unwrap();
        if let Err(e) = create(accent) {
            crate::log(&format!("explorador: segunda janela não abriu: {e:?}"));
            return;
        }
    }
    let wins = all_hwnds();
    let other = wins.iter().copied().find(|h| *h != from);
    let Some(other) = other else { return };
    unsafe {
        let mon = MonitorFromWindow(from, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let w = mi.rcWork;
        let half = (w.right - w.left) / 2;
        place(from, RECT { left: w.left, top: w.top, right: w.left + half, bottom: w.bottom });
        place(other, RECT { left: w.left + half, top: w.top, right: w.right, bottom: w.bottom });
        let _ = SetForegroundWindow(from);
    }
}

/// Põe a janela exatamente neste retângulo (descontando a borda invisível).
unsafe fn place(h: HWND, want: RECT) {
    if IsIconic(h).as_bool() || IsZoomed(h).as_bool() {
        let _ = ShowWindow(h, SW_RESTORE);
    }
    let mut wr = RECT::default();
    let mut fr = RECT::default();
    let _ = GetWindowRect(h, &mut wr);
    let ok = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(h, windows::Win32::Graphics::Dwm::DWMWA_EXTENDED_FRAME_BOUNDS, &mut fr as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32).is_ok();
    let (l, t, r, b) = if ok { (fr.left - wr.left, fr.top - wr.top, wr.right - fr.right, wr.bottom - fr.bottom) } else { (0, 0, 0, 0) };
    let _ = SetWindowPos(h, None, want.left - l, want.top - t, want.right - want.left + l + r, want.bottom - want.top + t + b, SWP_NOZORDER | SWP_NOACTIVATE);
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
            hIcon: crate::icon::hicon(GetSystemMetrics(SM_CXICON).max(32)).unwrap_or_default(),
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
        let _ = RegisterDragDrop(hwnd, &dnd::Target::new(hwnd));
        // recalcula a moldura (tira a barra de título; ver WM_NCCALCSIZE)
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);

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
            tabs: vec![TabState::default()],
            active: 0,
            all: Vec::new(),
            view: Vec::new(),
            drives: Vec::new(),
            sort: LAST_SORT.with(|m| m.borrow().map_or(SortKey::Modified, |s| s.0)),
            desc: LAST_SORT.with(|m| m.borrow().map_or(true, |s| s.1)),
            show_hidden: false,
            mode: LAST_MODE.with(|m| m.borrow().unwrap_or(ViewMode::List)),
            types: HashMap::new(),
            sel: None,
            multi: BTreeSet::new(),
            anchor: None,
            scroll: 0.0,
            side_scroll: 0.0,
            hover: None,
            hits: Vec::new(),
            press: None,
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
            thumbs_pending: false,
            deep: None,
            pinned_quick: Vec::new(),
            quick_loading: false,
            look: false,
            side_od: Vec::new(),
            side_drives: Vec::new(),
            tab_drag: None,
            groups: Vec::new(),
            sizes_job: None,
            undo: None,
            cleanup: None,
            crumb_paths: Vec::new(),
            sort_btn: Rect::new(0.0, 0.0, 0.0, 0.0),
            win_press: None,
            basket: basket(),
            phones_gen: PHONE_GEN.load(std::sync::atomic::Ordering::Relaxed),
            phones: phones(),
        };
        e.build_side(&onedrive);
        e.load_quick_async();
        let start = LAST_PATH.with(|l| l.borrow().clone());
        e.navigate(start, false);
        EXPS.with(|x| x.borrow_mut().push((hwnd.0 as isize, std::rc::Rc::new(RefCell::new(e)))));
        FRONT.with(|f| f.set(hwnd.0 as isize));
        SetTimer(hwnd, T_CACHES, CACHES_MS, None);
        if !OFFSCREEN.with(|o| o.get()) {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
    }
    Ok(())
}

impl Explorer {
    /// Lê o Acesso rápido do Windows numa thread: no Windows 11 a consulta pode
    /// demorar (recomendações do OneDrive/Office) e travaria a abertura da janela.
    fn load_quick_async(&mut self) {
        if self.quick_loading {
            return;
        }
        self.quick_loading = true;
        let hwnd = self.hwnd.0 as isize;
        let _ = std::thread::Builder::new().name("explorer-quick".into()).spawn(move || unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            let list = fs::windows_quick_access();
            let ptr = Box::into_raw(Box::new(list));
            if PostMessageW(HWND(hwnd as _), WM_QUICK, WPARAM(0), LPARAM(ptr as isize)).is_err() {
                drop(Box::from_raw(ptr)); // janela já fechou
            }
        });
    }

    fn quick_arrived(&mut self, list: Vec<PathBuf>) {
        self.quick_loading = false;
        if list != self.pinned_quick {
            self.pinned_quick = list;
            let od = fs::onedrive_roots();
            self.build_side(&od);
            self.invalidate();
        }
    }

    fn build_side(&mut self, onedrive: &[(String, PathBuf)]) {
        self.side_od = onedrive.to_vec();
        self.side_drives = fs::drives();
        self.build_side_with(onedrive);
    }

    fn build_side_with(&mut self, onedrive: &[(String, PathBuf)]) {
        let mut v = vec![Side::Header("Acesso rápido")];
        let known = fs::quick_access();
        let pinned = self.pinned_quick.clone();
        if pinned.is_empty() {
            for (label, path, g) in known {
                v.push(Side::Item { label, path: Some(path), glyph: g, usage: None, tag: None });
            }
        } else {
            // o mesmo Acesso rápido do Windows: fixar/desafixar lá aparece aqui
            for p in pinned {
                let (label, glyph) = match known.iter().find(|(_, k, _)| *k == p) {
                    Some((l, _, g)) => (l.clone(), *g),
                    None => (p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string()), '\u{E8B7}'),
                };
                v.push(Side::Item { label, path: Some(p), glyph, usage: None, tag: None });
            }
        }
        // pastas abertas há pouco aqui (as que não estão no acesso rápido)
        let shown: Vec<PathBuf> = v.iter().filter_map(|x| if let Side::Item { path: Some(p), .. } = x { Some(p.clone()) } else { None }).collect();
        let recent: Vec<PathBuf> = batch::recent_folders().into_iter().filter(|p| !shown.contains(p) && p.parent().is_some()).take(4).collect();
        if !recent.is_empty() {
            v.push(Side::Header("Recentes"));
            for p in recent {
                let label = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string());
                v.push(Side::Item { label, path: Some(p), glyph: '\u{E81C}', usage: None, tag: None });
            }
        }
        if !onedrive.is_empty() {
            v.push(Side::Header("OneDrive"));
            for (label, path) in onedrive {
                v.push(Side::Item { label: label.clone(), path: Some(path.clone()), glyph: G_CLOUD, usage: None, tag: None });
            }
        }
        v.push(Side::Header("Este Computador"));
        v.push(Side::Item { label: "Este Computador".into(), path: None, glyph: G_PC, usage: None, tag: None });
        for d in &self.side_drives {
            let usage = (d.total > 0).then(|| 1.0 - d.free as f32 / d.total as f32);
            v.push(Side::Item { label: d.label.clone(), path: Some(d.root.clone()), glyph: G_DRIVE, usage, tag: None });
        }
        let tags = batch::tags_in_use();
        let in_basket = self.basket.len();
        if !tags.is_empty() || in_basket > 0 {
            v.push(Side::Header("Marcadores"));
            if in_basket > 0 {
                v.push(Side::Item { label: format!("Cesta ({in_basket})"), path: None, glyph: '\u{E7BF}', usage: None, tag: Some(BASKET_TAG) });
            }
            for c in tags {
                v.push(Side::Item { label: batch::TAGS[c as usize].0.to_string(), path: None, glyph: ' ', usage: None, tag: Some(c) });
            }
        }
        self.side = v;
    }

    /// Lateral de novo com o que já foi lido (sem consultar discos).
    fn rebuild_side(&mut self) {
        let od = self.side_od.clone();
        self.build_side_with(&od);
    }

    /// Relê a cesta (um acesso ao disco por item) e os celulares. Roda ao
    /// navegar, ao ativar a janela, quando a cesta muda e no timer; a pintura
    /// só lê a cópia.
    fn refresh_caches(&mut self) {
        self.phones_gen = PHONE_GEN.load(std::sync::atomic::Ordering::Relaxed);
        let phones = phones();
        let basket = basket();
        if phones == self.phones && basket == self.basket {
            return;
        }
        let side = basket.len() != self.basket.len();
        self.phones = phones;
        self.basket = basket;
        if side {
            self.rebuild_side();
        }
        self.invalidate();
    }

    fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    // ---------- abas ----------

    fn save_tab(&mut self) {
        let focus = self.focused().map(|e| e.path.clone());
        self.tabs[self.active] = TabState { path: self.path.clone(), back: self.back.clone(), fwd: self.fwd.clone(), scroll: self.scroll, focus };
    }

    fn switch_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.save_tab();
        self.active = i;
        let t = self.tabs[i].clone();
        self.back = t.back;
        self.fwd = t.fwd;
        self.navigate(t.path, false);
        if let Some(f) = t.focus {
            if let Some(i) = self.view.iter().position(|&k| self.all[k].path == f) {
                self.set_single(i);
            }
        }
        self.scroll = t.scroll.min(self.max_scroll());
        self.invalidate();
    }

    fn new_tab(&mut self, path: Option<PathBuf>) {
        self.save_tab();
        self.tabs.push(TabState { path, ..Default::default() });
        let n = self.tabs.len() - 1;
        self.active = n; // sem salvar de novo: a aba nova ainda está vazia
        self.back.clear();
        self.fwd.clear();
        let p = self.tabs[n].path.clone();
        self.navigate(p, false);
    }

    fn close_tab(&mut self, i: usize) {
        if self.tabs.len() <= 1 {
            unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }
        self.save_tab();
        self.tabs.remove(i);
        let next = if i < self.active || self.active >= self.tabs.len() { self.active.saturating_sub(1) } else { self.active };
        self.active = next.min(self.tabs.len() - 1);
        let t = self.tabs[self.active].clone();
        self.back = t.back;
        self.fwd = t.fwd;
        self.navigate(t.path, false);
        self.scroll = t.scroll.min(self.max_scroll());
    }

    fn tab_title(t: &Option<PathBuf>) -> String {
        match t {
            Some(p) => shell::display_name(p),
            None => "Este Computador".into(),
        }
    }

    // ---------- navegação ----------

    /// Partes do caminho para a barra de endereço: (nome, pasta). Pasta do
    /// usuário e OneDrive aparecem pelo nome (como no Explorer).
    fn crumbs(&self) -> Vec<(String, Option<PathBuf>)> {
        let Some(p) = &self.path else { return vec![("Este Computador".into(), None)] };
        let mut out: Vec<(String, Option<PathBuf>)> = Vec::new();
        let mut rest: Option<(PathBuf, &Path)> = None;
        for (label, root) in &self.side_od {
            if let Ok(rel) = p.strip_prefix(root) {
                out.push((label.clone(), Some(root.clone())));
                rest = Some((root.clone(), rel));
                break;
            }
        }
        if rest.is_none() {
            if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
                if let Ok(rel) = p.strip_prefix(&home) {
                    let name = home.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Usuário".into());
                    out.push((name, Some(home.clone())));
                    rest = Some((home.clone(), rel));
                }
            }
        }
        match rest {
            Some((mut cur, rel)) => {
                for c in rel.iter() {
                    cur = cur.join(c);
                    out.push((shell::display_name(&cur), Some(cur.clone())));
                }
            }
            None => {
                let mut cur = PathBuf::new();
                for c in p.components() {
                    cur.push(c.as_os_str());
                    let t = c.as_os_str().to_string_lossy().trim_end_matches('\\').to_string();
                    if t.is_empty() {
                        continue;
                    }
                    let mut at = cur.clone();
                    if t.ends_with(':') {
                        at = PathBuf::from(format!("{t}\\"));
                    }
                    out.push((shell::display_name(&at), Some(at)));
                }
            }
        }
        out
    }

    /// Para o WM_NCHITTEST (ponto na área do cliente): ver `caption_ht`.
    fn nc_hit(&self, x: f32, y: f32, border: f32) -> u32 {
        let on_tab = matches!(self.hit(x, y), Some(Hit::Tab(_) | Hit::TabClose(_) | Hit::NewTab));
        caption_ht(x, y, self.r.width as f32, self.s, border, on_tab)
    }

    /// Mouse andou na área "não cliente": só o maximizar acende ali.
    fn nc_hover(&mut self, over_max: bool) {
        let h = over_max.then_some(Hit::WinMax);
        if self.hover != h {
            self.hover = h;
            self.invalidate();
        }
    }

    /// O mouse saiu da área `nc` (não cliente) ou do cliente: apaga só o
    /// realce daquela área (as mensagens de saída chegam depois da entrada na outra).
    fn leave(&mut self, nc: bool) {
        if self.hover.is_some() && (self.hover == Some(Hit::WinMax)) == nc {
            self.hover = None;
            self.invalidate();
        }
    }

    /// Apertou o maximizar (área não cliente): age ao soltar, como os outros.
    fn press_max(&mut self) {
        self.win_press = Some(Hit::WinMax);
        self.hover = Some(Hit::WinMax);
        self.invalidate();
    }

    /// Minimizar, maximizar/restaurar ou fechar a janela.
    fn win_action(&mut self, h: Hit) {
        unsafe {
            match h {
                Hit::WinMin => {
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                }
                Hit::WinMax => {
                    let _ = ShowWindow(self.hwnd, if IsZoomed(self.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                }
                Hit::WinClose => {
                    let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                _ => return,
            }
        }
        // o botão mudou de lugar: o próximo movimento do mouse acende de novo
        self.hover = None;
        self.invalidate();
    }

    fn sort_by(&mut self, key: SortKey, desc: bool) {
        self.sort = key;
        self.desc = desc;
        LAST_SORT.with(|m| *m.borrow_mut() = Some((self.sort, self.desc)));
        let keep = self.selected_paths();
        let focus = self.focused().map(|e| e.path.clone());
        self.resort();
        self.multi = self.view.iter().enumerate().filter(|(_, &k)| keep.contains(&self.all[k].path)).map(|(i, _)| i).collect();
        self.sel = focus.and_then(|p| self.view.iter().position(|&k| self.all[k].path == p));
        self.invalidate();
    }

    fn navigate(&mut self, to: Option<PathBuf>, push: bool) {
        self.stop_deep();
        self.look = false;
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
        self.clear_sel();
        self.scroll = 0.0;
        self.r_clear_thumbs();
        self.resort();
        self.start_sizes();
        self.check_cleanup();
        self.watch();
        self.close_preview();
        LAST_PATH.with(|l| *l.borrow_mut() = self.path.clone());
        self.refresh_caches();
        if let Some(p) = &self.path {
            batch::remember_folder(p);
            self.rebuild_side();
        }
        self.tabs[self.active].path = self.path.clone();
        self.set_title();
        self.invalidate();
    }

    fn set_title(&self) {
        let name = Self::tab_title(&self.path);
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
            Some(Some(p)) => {
                let from = self.path.clone();
                self.navigate(Some(p), true);
                // seleciona a pasta de onde viemos, como o Explorer
                if let Some(i) = from.and_then(|f| self.view.iter().position(|&k| self.all[k].path == f)) {
                    self.set_single(i);
                }
            }
            Some(None) => self.navigate(None, true), // raiz do disco → Este Computador
            None => {}
        }
    }

    fn refresh(&mut self) {
        self.refresh_caches();
        if self.deep.is_some() {
            self.invalidate(); // resultados de busca não são a pasta: não recarrega
            return;
        }
        let keep: Vec<PathBuf> = self.selected_paths();
        let focus = self.focused().map(|e| e.path.clone());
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
        self.multi = self.view.iter().enumerate().filter(|(_, &k)| keep.contains(&self.all[k].path)).map(|(i, _)| i).collect();
        self.sel = focus.and_then(|f| self.view.iter().position(|&k| self.all[k].path == f));
        if self.sel.is_none() {
            self.sel = self.multi.iter().next().copied();
        }
        self.start_sizes();
        self.check_cleanup();
        self.invalidate();
    }

    /// Na pasta Downloads: instaladores velhos e zips já extraídos.
    fn check_cleanup(&mut self) {
        self.cleanup = None;
        let Some(p) = &self.path else { return };
        if self.deep.is_some() || batch::cleanup_snoozed() {
            return;
        }
        let downloads = fs::known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads);
        if downloads.as_ref().is_none_or(|d| !d.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())) {
            return;
        }
        let list = batch::cleanup_candidates(&self.all, fs::now_ft());
        let bytes: u64 = list.iter().map(|e| e.size).sum();
        if list.len() >= 3 || bytes >= 300 << 20 {
            self.cleanup = Some((list.into_iter().map(|e| e.path.clone()).collect(), bytes));
        }
    }

    fn cleanup_now(&mut self) {
        let Some((items, bytes)) = self.cleanup.take() else { return };
        match shell::recycle(self.hwnd, &items) {
            Ok(()) => {
                let gone: Vec<PathBuf> = items.into_iter().filter(|p| !p.exists()).collect();
                if !gone.is_empty() {
                    self.offer_undo(format!("{} foram para a Lixeira ({} liberados)", plural(gone.len(), "item", "itens"), fs::size_text(bytes)), UndoOp::Trashed(gone));
                }
            }
            Err(e) if e == "Cancelado" => {}
            Err(e) => self.error = Some(format!("Não deu para limpar: {e}")),
        }
        self.refresh();
    }

    /// Começa a somar as pastas da lista (as que aparecem primeiro, antes).
    fn start_sizes(&mut self) {
        if let Some(c) = self.sizes_job.take() {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        if self.path.is_none() || self.deep.is_some() {
            return;
        }
        let dirs: Vec<PathBuf> = self.view.iter().map(|&k| &self.all[k]).filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
        if dirs.is_empty() {
            return;
        }
        let hwnd = self.hwnd.0 as isize;
        self.sizes_job = Some(sizes::start(dirs, move || unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_SIZES, WPARAM(0), LPARAM(0));
        }));
    }

    // ---------- busca nas subpastas ----------

    fn start_deep(&mut self) {
        let q = self.search.trim().to_lowercase();
        let Some(root) = self.path.clone() else { return };
        if q.is_empty() {
            return;
        }
        self.stop_deep();
        self.watch_gen += 1;
        let gen = self.watch_gen;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let inbox = std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), 0usize, false)));
        let (c2, i2, roots) = (cancel.clone(), inbox.clone(), self.onedrive_roots.clone());
        let (hwnd, q2) = (self.hwnd.0 as isize, q.clone());
        let _ = std::thread::Builder::new().name("explorer-search".into()).spawn(move || {
            use std::sync::atomic::Ordering;
            let mut stack = vec![root];
            let mut found = 0usize;
            let mut last_post = std::time::Instant::now();
            let mut batch: Vec<Entry> = Vec::new();
            let mut scanned = 0usize;
            while let Some(dir) = stack.pop() {
                if c2.load(Ordering::Relaxed) {
                    return;
                }
                scanned += 1;
                if let Ok(list) = fs::list(&dir, &roots) {
                    for e in list {
                        // não segue atalhos de pasta (junções) para não andar em círculo
                        if e.is_dir && e.attrs & 0x400 == 0 {
                            stack.push(e.path.clone());
                        }
                        if e.name.to_lowercase().contains(&q2) && found < 5000 {
                            found += 1;
                            batch.push(e);
                        }
                    }
                }
                if last_post.elapsed().as_millis() > 120 {
                    let mut g = i2.lock().unwrap();
                    g.0.append(&mut batch);
                    g.1 = scanned;
                    drop(g);
                    unsafe {
                        let _ = PostMessageW(HWND(hwnd as _), WM_SEARCH, WPARAM(gen as usize), LPARAM(0));
                    }
                    last_post = std::time::Instant::now();
                }
            }
            let mut g = i2.lock().unwrap();
            g.0.append(&mut batch);
            g.1 = scanned;
            g.2 = true;
            drop(g);
            unsafe {
                let _ = PostMessageW(HWND(hwnd as _), WM_SEARCH, WPARAM(gen as usize), LPARAM(0));
            }
        });
        self.all.clear();
        self.clear_sel();
        self.scroll = 0.0;
        self.close_preview();
        self.deep = Some(Deep { query: q, gen, cancel, inbox, scanned: 0, done: false, label: None });
        self.resort();
        self.invalidate();
    }

    fn stop_deep(&mut self) {
        if let Some(d) = self.deep.take() {
            d.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Sai da busca nas subpastas e volta para a pasta.
    fn end_deep(&mut self) {
        if self.deep.is_some() {
            self.stop_deep();
            self.refresh();
        }
    }

    fn deep_arrived(&mut self, gen: u64) {
        let Some(d) = self.deep.as_mut().filter(|d| d.gen == gen) else { return };
        let (mut new, scanned, done) = {
            let mut g = d.inbox.lock().unwrap();
            (std::mem::take(&mut g.0), g.1, g.2)
        };
        d.scanned = scanned;
        d.done = done;
        let focus = self.focused().map(|e| e.path.clone());
        self.all.append(&mut new);
        self.resort();
        self.sel = focus.and_then(|f| self.view.iter().position(|&k| self.all[k].path == f));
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
        self.groups.clear();
        if self.sort == SortKey::Modified && self.path.is_some() {
            let st = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
            let today = (st.wYear as i32, st.wMonth as u32, st.wDay as u32);
            for (i, &k) in self.view.iter().enumerate() {
                let g = fs::local_ymd(self.all[k].modified).map(|d| fs::date_group(d, today)).unwrap_or_else(|| "Sem data".into());
                if self.groups.last().is_none_or(|(_, l)| *l != g) {
                    self.groups.push((i, g));
                }
            }
        }
        let n = self.view.len();
        self.multi.retain(|&i| i < n);
        if self.sel.is_some_and(|s| s >= n) {
            self.sel = None;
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

    // ---------- seleção ----------

    fn focused(&self) -> Option<&Entry> {
        self.sel.and_then(|i| self.view.get(i)).map(|&k| &self.all[k])
    }

    fn selected_paths(&self) -> Vec<PathBuf> {
        self.multi.iter().filter_map(|&i| self.view.get(i)).map(|&k| self.all[k].path.clone()).collect()
    }

    fn clear_sel(&mut self) {
        self.sel = None;
        self.multi.clear();
        self.anchor = None;
    }

    fn set_single(&mut self, i: usize) {
        self.multi.clear();
        self.multi.insert(i);
        self.sel = Some(i);
        self.anchor = Some(i);
        self.ensure_visible();
        unsafe { SetTimer(self.hwnd, T_PREVIEW, 140, None) };
        self.invalidate();
    }

    /// Clique num item: sozinho, Ctrl (alterna) ou Shift (intervalo).
    fn click_item(&mut self, i: usize, ctrl: bool, shift: bool) {
        if self.path.is_none() {
            self.set_single(i);
            return;
        }
        if shift {
            let a = self.anchor.unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            if !ctrl {
                self.multi.clear();
            }
            self.multi.extend(lo..=hi);
            self.sel = Some(i);
        } else if ctrl {
            if !self.multi.remove(&i) {
                self.multi.insert(i);
            }
            self.sel = Some(i);
            self.anchor = Some(i);
        } else {
            self.set_single(i);
            return;
        }
        self.ensure_visible();
        unsafe { SetTimer(self.hwnd, T_PREVIEW, 140, None) };
        self.invalidate();
    }

    /// Setas: move o foco; com Shift estende a seleção.
    fn move_focus(&mut self, to: usize, shift: bool) {
        if shift && self.path.is_some() {
            self.click_item(to, false, true);
        } else {
            self.set_single(to);
        }
    }

    fn select_all(&mut self) {
        if self.path.is_none() {
            return;
        }
        self.multi = (0..self.view.len()).collect();
        if self.sel.is_none() && !self.view.is_empty() {
            self.sel = Some(0);
        }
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
        let Some(e) = self.focused().cloned() else { return };
        if e.is_dir {
            self.navigate(Some(e.path), true);
        } else {
            // vários selecionados: abre todos os arquivos (como o Explorer)
            let files: Vec<PathBuf> = self.multi.iter().filter_map(|&i| self.view.get(i)).map(|&k| &self.all[k]).filter(|x| !x.is_dir).map(|x| x.path.clone()).collect();
            if files.len() > 1 && files.len() <= 15 {
                for f in files {
                    shell::open(&f);
                }
            } else {
                shell::open(&e.path);
            }
        }
    }

    fn item_count(&self) -> usize {
        if self.path.is_none() {
            self.drives.len()
        } else {
            self.view.len()
        }
    }

    fn grid(&self) -> bool {
        self.mode == ViewMode::Grid && self.path.is_some()
    }

    fn grid_cols(&self, l: &Layout) -> usize {
        ((l.list.w - 12.0 * self.s) / (TILE_W * self.s)).floor().max(1.0) as usize
    }

    /// Altura de uma "linha" da rolagem e quantos itens cabem nela.
    fn row_metrics(&self, l: &Layout) -> (f32, usize) {
        if self.path.is_none() {
            // Este Computador: cartões de disco
            let per = ((l.list.w - 16.0 * self.s) / (280.0 * self.s)).floor().max(1.0) as usize;
            (96.0 * self.s, per)
        } else if self.grid() {
            (TILE_H * self.s, self.grid_cols(l))
        } else {
            (ROW_H * self.s, 1)
        }
    }

    /// Linha do tempo à mostra (lista, ordem por data).
    fn grouped(&self) -> bool {
        !self.grid() && self.path.is_some() && !self.groups.is_empty()
    }

    fn group_h(&self) -> f32 {
        34.0 * self.s
    }

    /// Linha do tempo na grade (ordem por data): título de cada data na largura
    /// toda e os cartões do grupo começando numa linha nova. None = grade de sempre.
    fn grid_groups(&self, l: &Layout) -> Option<grade::GradeGrupos> {
        if !self.grid() || self.groups.is_empty() {
            return None;
        }
        let starts: Vec<usize> = self.groups.iter().map(|g| g.0).collect();
        let sizes = grade::GradeGrupos::sizes(&starts, self.view.len());
        Some(grade::GradeGrupos::new(&sizes, self.grid_cols(l), TILE_H * self.s, self.group_h(), 6.0 * self.s))
    }

    /// Topo do item `i` na lista (sem a rolagem).
    fn row_top(&self, i: usize, rh: f32, per: usize) -> f32 {
        if self.grouped() {
            let g = self.groups.partition_point(|(start, _)| *start <= i);
            i as f32 * rh + g as f32 * self.group_h()
        } else {
            (i / per) as f32 * rh
        }
    }

    fn content_h(&self, l: &Layout, rh: f32, per: usize) -> f32 {
        let n = self.item_count();
        if let Some(gg) = self.grid_groups(l) {
            gg.height()
        } else if self.grouped() {
            n as f32 * rh + self.groups.len() as f32 * self.group_h()
        } else {
            n.div_ceil(per) as f32 * rh
        }
    }

    fn ensure_visible(&mut self) {
        let Some(i) = self.sel else { return };
        let l = self.layout();
        let (rh, per) = self.row_metrics(&l);
        if let Some(gg) = self.grid_groups(&l) {
            // na primeira linha do grupo mostra o título junto
            let (Some(top), Some((y, _))) = (gg.reveal_top(i), gg.pos(i)) else { return };
            if top < self.scroll {
                self.scroll = top;
            } else if y + rh > self.scroll + l.list.h {
                self.scroll = y + rh - l.list.h;
            }
            return;
        }
        let top = self.row_top(i, rh, per);
        if top < self.scroll {
            self.scroll = top;
        } else if top + rh > self.scroll + l.list.h {
            self.scroll = top + rh - l.list.h;
        }
    }

    fn max_scroll(&self) -> f32 {
        let l = self.layout();
        let (rh, per) = self.row_metrics(&l);
        (self.content_h(&l, rh, per) + 8.0 * self.s - l.list.h).max(0.0)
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
        if (!self.show_preview && !self.look) || self.layout().preview.w <= 0.0 {
            self.close_preview();
            return;
        }
        if self.multi.len() > 1 {
            self.close_preview();
            self.preview_kind = PreviewKind::Many;
            self.invalidate();
            return;
        }
        let Some(e) = self.focused().cloned() else {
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
            self.preview_kind = PreviewKind::Folder(Box::new(folder_peek(&e.path, &self.onedrive_roots, self.show_hidden)));
        } else if e.cloud == Cloud::Online && !allow_download {
            self.preview_kind = PreviewKind::Cloud;
        } else if let Some(p) = shell::Preview::open(self.hwnd, &e.path, &e.ext, self.preview_host_rect()) {
            self.preview = Some(p);
            self.preview_kind = PreviewKind::Handler;
        } else if let Some(lines) = text_preview(&e) {
            self.preview_kind = PreviewKind::Text(lines);
        } else if let Some(bmp) = shell::thumbnail(&e.path, if self.look { self.layout().preview.w as i32 } else { (PREV_W * self.s) as i32 }, false) {
            let key = format!("t:{}", e.path.display());
            self.preview_kind = if self.r.add_hbitmap(&key, bmp) { PreviewKind::Thumb(key) } else { PreviewKind::None };
        } else {
            self.preview_kind = PreviewKind::None;
        }
        self.invalidate();
    }

    /// Área (em px do cliente) onde o manipulador de prévia do Windows desenha.
    fn preview_host_rect(&self) -> RECT {
        let p = self.layout().preview;
        let pad = 12.0 * self.s;
        RECT {
            left: (p.x + pad) as i32,
            top: (p.y + PREV_HEAD * self.s) as i32,
            right: (p.x + p.w - pad) as i32,
            bottom: (p.y + p.h - 120.0 * self.s).max(p.y + PREV_HEAD * self.s + 10.0) as i32,
        }
    }

    /// Liga/desliga a visualização rápida (reabre a prévia no tamanho novo).
    fn set_look(&mut self, on: bool) {
        if self.look == on {
            return;
        }
        if on && self.focused().is_none() {
            return;
        }
        self.look = on;
        self.close_preview();
        self.preview_path = None;
        self.update_preview(false);
        self.invalidate();
    }

    fn set_preview_visible(&mut self, on: bool) {
        self.show_preview = on;
        if on {
            self.preview_path = None;
            self.update_preview(false);
        } else {
            self.close_preview();
        }
        self.invalidate();
    }

    // ---------- comandos do shell ----------

    fn verb(&mut self, verb: &str, on_selection: bool) {
        let Some(folder) = self.path.clone() else { return };
        let items: Vec<PathBuf> = if on_selection {
            let v = self.selected_paths();
            if v.is_empty() {
                return;
            }
            v
        } else {
            Vec::new()
        };
        if shell::invoke_verb(self.hwnd, &folder, &items, verb) {
            unsafe { SetTimer(self.hwnd, T_REFRESH, 300, None) };
        }
    }

    fn begin_rename(&mut self) {
        let Some(i) = self.sel else { return };
        let Some(e) = self.focused().cloned() else { return };
        self.set_single(i);
        self.text = e.name.clone();
        // cursor antes da extensão (como o Windows)
        self.caret = if e.is_dir { self.text.chars().count() } else { e.name.rfind('.').filter(|p| *p > 0).map(|p| e.name[..p].chars().count()).unwrap_or(self.text.chars().count()) };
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
                self.offer_undo(format!("\"{}\" virou \"{new}\"", e.name), UndoOp::Renamed(vec![(e.path.with_file_name(&new), e.path.clone())]));
                self.refresh();
                if let Some(i) = self.view.iter().position(|&k| self.all[k].name == new) {
                    self.set_single(i);
                }
            }
            Err(msg) => self.error = Some(msg),
        }
        self.invalidate();
    }

    /// Lista o que tem o marcador `c` (como uma busca: Esc ou digitar volta à pasta).
    fn show_tag(&mut self, c: u8) {
        let name = batch::TAGS[c as usize].0.to_lowercase();
        self.show_list(batch::tagged(c), format!("com o marcador {name}"), name);
    }

    fn show_basket(&mut self) {
        self.show_list(basket(), "na cesta (escolha uma pasta e use \"Mover para cá\")".into(), "cesta".into());
    }

    fn basket_drop(&mut self, mv: bool) {
        let Some(dest) = self.path.clone() else { return };
        let items: Vec<PathBuf> = basket().into_iter().filter(|p| p.parent() != Some(dest.as_path())).collect();
        if items.is_empty() {
            return;
        }
        self.paste_files(&items, &dest, mv);
        if mv {
            basket_remove(&items);
        } else {
            basket_clear();
        }
        self.refresh_caches();
        self.invalidate();
    }

    /// Mostra estes arquivos (de pastas quaisquer) como uma lista à parte;
    /// `what` completa a barra de status ("12 itens {what}").
    fn show_list(&mut self, paths: Vec<PathBuf>, what: String, query: String) {
        if self.path.is_none() {
            let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
            self.navigate(home, true);
        }
        self.stop_deep();
        let mut entries: Vec<Entry> = Vec::new();
        let mut by_dir: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        for p in paths {
            if let Some(d) = p.parent() {
                by_dir.entry(d.to_path_buf()).or_default().push(p);
            }
        }
        for (dir, want) in by_dir {
            if let Ok(list) = fs::list(&dir, &self.onedrive_roots) {
                entries.extend(list.into_iter().filter(|e| want.iter().any(|w| w.to_string_lossy().eq_ignore_ascii_case(&e.path.to_string_lossy()))));
            }
        }
        self.watch_gen += 1;
        self.deep = Some(Deep {
            query,
            gen: self.watch_gen,
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            inbox: std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), 0, true))),
            scanned: 0,
            done: true,
            label: Some(what),
        });
        self.search.clear();
        self.all = entries;
        self.clear_sel();
        self.scroll = 0.0;
        self.close_preview();
        self.resort();
        self.invalidate();
    }

    /// Começa a renomear os selecionados em lote (o nome vai na barra de endereço).
    fn begin_batch(&mut self) {
        let items = self.selected_paths();
        if items.len() < 2 {
            return;
        }
        self.text = items[0].file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        self.caret = self.text.chars().count();
        self.edit = Some(Edit::Batch);
        self.invalidate();
    }

    fn commit_batch(&mut self) {
        self.edit = None;
        let mut items = self.selected_paths();
        items.sort_by(|a, b| fs::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
        match batch::batch_rename(&items, &self.text) {
            Ok(done) => {
                self.error = None;
                crate::log(&format!("explorador: {} itens renomeados em lote", done.len()));
                let n = done.len();
                self.offer_undo(format!("{} renomeados", plural(n, "item", "itens")), UndoOp::Renamed(done.into_iter().map(|(a, b)| (b, a)).collect()));
            }
            Err(e) => self.error = Some(e),
        }
        self.refresh();
    }

    /// Nossos itens do clique direito.
    fn menu_extras(&self, items: &[PathBuf]) -> Vec<shell::MenuExtra> {
        use shell::{MenuExtra, EXTRA_FIRST};
        let mut v = Vec::new();
        if items.is_empty() {
            return v;
        }
        let mut tags: Vec<(u32, String)> = batch::TAGS.iter().enumerate().map(|(k, (n, _))| (EXTRA_FIRST + k as u32, format!("●  {n}"))).collect();
        if items.iter().any(|p| batch::tag_of(p).is_some()) {
            tags.push((EXTRA_FIRST + 9, "Sem marcador".into()));
        }
        v.push(MenuExtra::Sub("Marcador".into(), tags));
        let b = basket();
        if items.iter().all(|p| b.contains(p)) {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x41, "Tirar da cesta".into()));
        } else {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x40, "Pôr na cesta (Ctrl+B)".into()));
        }
        if items.len() >= 2 {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x10, format!("Renomear {} itens em lote…", items.len())));
        }
        if items.len() == 1 && batch::is_zip(&items[0]) {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x12, "Extrair aqui".into()));
        } else {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x11, "Compactar em .zip".into()));
        }
        if items.iter().all(|p| p.is_file()) {
            for (k, (_, name)) in phones().iter().take(4).enumerate() {
                v.push(MenuExtra::Item(EXTRA_FIRST + 0x30 + k as u32, format!("Enviar para {name}")));
            }
        }
        if items.iter().any(|p| batch::is_image(p)) {
            v.push(MenuExtra::Sub("Converter imagem".into(), vec![(EXTRA_FIRST + 0x20, "Para PNG".into()), (EXTRA_FIRST + 0x21, "Para JPG".into())]));
        }
        v
    }

    fn menu_action(&mut self, id: u32, folder: &Path, items: &[PathBuf]) {
        let k = id - shell::EXTRA_FIRST;
        match k {
            0..=5 => batch::set_tag(items, Some(k as u8)),
            9 => batch::set_tag(items, None),
            0x10 => {
                self.begin_batch();
                return;
            }
            0x11 => match batch::zip(folder, items) {
                Ok(z) => {
                    crate::log(&format!("explorador: compactado em {}", z.display()));
                    let name = z.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    self.offer_undo(format!("Criado {name}"), UndoOp::Created(vec![z]));
                }
                Err(e) => self.error = Some(format!("Não deu para compactar: {e}")),
            },
            0x12 => match batch::unzip(&items[0]) {
                Ok(d) => {
                    crate::log(&format!("explorador: extraído em {}", d.display()));
                    self.offer_undo("Extraído".into(), UndoOp::Created(vec![d]));
                }
                Err(e) => self.error = Some(format!("Não deu para extrair: {e}")),
            },
            0x40 => {
                basket_add(items);
                self.refresh_caches();
                self.invalidate();
                return;
            }
            0x41 => {
                basket_remove(items);
                self.refresh_caches();
                if self.deep.as_ref().is_some_and(|d| d.query == "cesta") {
                    self.show_basket();
                }
                self.invalidate();
                return;
            }
            0x30..=0x33 => {
                let list = phones();
                let h = PHONE.lock().ok().and_then(|p| p.clone());
                if let (Some((id, name)), Some(h)) = (list.get((k - 0x30) as usize), h) {
                    for p in items {
                        h.send(crate::phone::Cmd::Share { device: id.clone(), path: p.clone() });
                    }
                    let what = if items.len() == 1 { items[0].file_name().map(|n| format!("\"{}\"", n.to_string_lossy())).unwrap_or_default() } else { plural(items.len(), "arquivo", "arquivos") };
                    self.offer_undo(format!("Enviando {what} para {name}…"), UndoOp::Info);
                }
                return;
            }
            0x20 | 0x21 => {
                let mut bad = None;
                for p in items.iter().filter(|p| batch::is_image(p)) {
                    if let Err(e) = batch::convert_image(p, k == 0x20) {
                        bad = Some(e);
                    }
                }
                self.error = bad;
            }
            _ => {}
        }
        self.rebuild_side();
        self.refresh();
    }

    // ---------- excluir, colar e desfazer ----------

    fn offer_undo(&mut self, text: String, op: UndoOp) {
        self.undo = Some((text, op, std::time::Instant::now()));
        unsafe { SetTimer(self.hwnd, T_UNDO, 500, None) };
        self.invalidate();
    }

    /// Delete: vai para a Lixeira e dá para desfazer.
    fn delete_selected(&mut self) {
        let items = self.selected_paths();
        if items.is_empty() {
            return;
        }
        match shell::recycle(self.hwnd, &items) {
            Ok(()) => {
                let still: Vec<PathBuf> = items.iter().filter(|p| !p.exists()).cloned().collect();
                if !still.is_empty() {
                    let text = if still.len() == 1 {
                        format!("\"{}\" foi para a Lixeira", still[0].file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
                    } else {
                        format!("{} foram para a Lixeira", plural(still.len(), "item", "itens"))
                    };
                    self.offer_undo(text, UndoOp::Trashed(still));
                }
            }
            Err(e) if e == "Cancelado" => {}
            Err(e) => self.error = Some(format!("Não deu para excluir: {e}")),
        }
        self.refresh();
    }

    /// Ctrl+V: cola o que foi copiado/recortado (no Explorer também) e dá para desfazer.
    fn paste(&mut self) {
        let Some(dest) = self.path.clone() else { return };
        let Some((files, mv)) = shell::clipboard_files(self.hwnd) else {
            self.verb("paste", false); // outra coisa (imagem, texto): o Windows decide
            return;
        };
        self.paste_files(&files, &dest, mv);
    }

    fn paste_files(&mut self, files: &[PathBuf], dest: &Path, mv: bool) {
        let before: std::collections::HashSet<PathBuf> = pares::listing(dest).unwrap_or_default().into_iter().collect();
        // como eram as origens (para casar pelo conteúdo se o shell não contar nada)
        let mut srcs: Vec<pares::Src> = files.iter().filter_map(|f| pares::Src::new(f.clone())).collect();
        let t = shell::transfer(self.hwnd, files, dest, mv);
        if let Err(e) = &t.result {
            if e != "Cancelado" {
                self.error = Some(format!("Não deu para colar: {e}"));
            }
        }
        let outcome = if !t.done.is_empty() {
            Some(if mv { pares::Outcome::Moved(t.done.into_iter().map(|(a, b)| (b, a)).collect()) } else { pares::Outcome::Copied(t.done.into_iter().map(|(_, b)| b).collect()) })
        } else {
            // o shell não contou: compara a pasta antes e depois
            let new: Vec<(PathBuf, pares::Meta)> = pares::new_items(&before, &pares::listing(dest).unwrap_or_default()).into_iter().filter_map(|p| pares::Meta::of(&p).map(|m| (p, m))).collect();
            srcs.iter_mut().for_each(|s| s.recheck());
            pares::decide(&srcs, &pares::pair(&srcs, &new))
        };
        if let Some(o) = outcome {
            self.offer_transfer_undo(o, None);
        }
        self.refresh();
    }

    /// Barra "Desfazer" para o que foi copiado/movido. `to`: nome da pasta,
    /// quando não é a que está aberta.
    fn offer_transfer_undo(&mut self, o: pares::Outcome, to: Option<String>) {
        let place = to.map(|n| format!("para {n}")).unwrap_or_else(|| "para cá".into());
        match o {
            pares::Outcome::Moved(pairs) => self.offer_undo(format!("{} {place}", plural(pairs.len(), "item movido", "itens movidos")), UndoOp::Moved(pairs)),
            pares::Outcome::Copied(made) => self.offer_undo(format!("{} {place}", plural(made.len(), "item copiado", "itens copiados")), UndoOp::Created(made)),
        }
    }

    /// Algo foi solto aqui (arrastado de fora ou de outra pasta) e já terminou.
    fn dropped(&mut self, o: pares::Outcome, dest: &Path) {
        let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
        let here = self.path.as_deref().is_some_and(|p| norm(p) == norm(dest));
        let to = (!here).then(|| shell::display_name(dest));
        self.offer_transfer_undo(o, to);
    }

    fn do_undo(&mut self) {
        let Some((_, op, _)) = self.undo.take() else { return };
        unsafe {
            let _ = KillTimer(self.hwnd, T_UNDO);
        }
        let ok = match op {
            UndoOp::Renamed(pairs) => batch::rename_pairs(&pairs).len() == pairs.len(),
            UndoOp::Trashed(paths) => shell::restore(self.hwnd, &paths) == paths.len(),
            UndoOp::Created(paths) => shell::recycle(self.hwnd, &paths).is_ok(),
            UndoOp::Info => true,
            UndoOp::Moved(pairs) => {
                // o que sumiu de onde foi parar não volta (e não mexe em mais nada)
                let here: Vec<(PathBuf, PathBuf)> = pairs.iter().filter(|(now, _)| now.exists()).cloned().collect();
                let t = shell::move_back(self.hwnd, &here);
                t.result.is_ok() && t.done.len() == pairs.len()
            }
        };
        if !ok {
            self.error = Some("Não deu para desfazer tudo".into());
        }
        self.refresh();
    }

    fn undo_tick(&mut self) {
        if self.undo.as_ref().is_none_or(|(_, _, t)| t.elapsed().as_secs() >= UNDO_SECS) {
            self.undo = None;
            unsafe {
                let _ = KillTimer(self.hwnd, T_UNDO);
            }
        } else {
            unsafe { SetTimer(self.hwnd, T_UNDO, 250, None) };
        }
        self.invalidate(); // a barrinha do tempo anda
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
            self.offer_undo("Pasta nova criada".into(), UndoOp::Created(vec![dir.join(&name)]));
            self.refresh();
            if let Some(i) = self.view.iter().position(|&k| self.all[k].name == name) {
                self.set_single(i);
                self.begin_rename();
            }
        }
    }

    // ---------- layout ----------

    fn layout(&self) -> Layout {
        let s = self.s;
        let (w, h) = (self.r.width as f32, self.r.height as f32);
        let tabs = Rect::new(0.0, 0.0, w, TABS_H * s);
        let tool = Rect::new(0.0, tabs.h, w, TOOL_H * s);
        let cmd = Rect::new(0.0, tool.y + tool.h, w, CMD_H * s);
        let top = cmd.y + cmd.h;
        let gap = GAP * s;
        let side = Rect::new(0.0, top, SIDE_W * s, h - top);
        let prev_w = if self.show_preview && w > 860.0 * s { PREV_W * s } else { 0.0 };
        // a lista (com cabeçalho e barra de status) é um cartão; a prévia, outro
        let card = Rect::new(side.w, top + gap, w - side.w - gap - if prev_w > 0.0 { prev_w + gap } else { 0.0 }, h - top - gap * 2.0);
        let status = Rect::new(card.x, card.y + card.h - STATUS_H * s, card.w, STATUS_H * s);
        let content = Rect::new(card.x, card.y, card.w, card.h - status.h);
        let preview = if self.look {
            // no meio da janela, por cima da lista
            let lw = (w * 0.72).min(1100.0 * s).max(360.0 * s).min(w - 40.0 * s);
            let lh = (h - top - status.h - 48.0 * s).max(200.0 * s);
            Rect::new((w - lw) / 2.0, top + 24.0 * s, lw, lh)
        } else {
            Rect::new(card.x + card.w + gap, card.y, prev_w, card.h)
        };
        let banner_h = if self.cleanup.is_some() { 64.0 * s } else { 0.0 };
        let banner = Rect::new(content.x, content.y, content.w, banner_h);
        let head_h = if self.grid() || self.path.is_none() { 0.0 } else { HEAD_H * s };
        let header = Rect::new(content.x, content.y + banner_h, content.w, head_h);
        let list = Rect::new(content.x, header.y + head_h, content.w, content.h - head_h - banner_h);
        Layout { tabs, tool, cmd, side, card, content, banner, header, list, preview, status }
    }

    fn columns(&self, l: &Layout) -> Cols {
        let s = self.s;
        let x0 = l.content.x + 12.0 * s;
        let right = l.content.x + l.content.w - 12.0 * s;
        let wide = l.content.w > 760.0 * s;
        let size_w = 90.0 * s;
        let type_w = if wide { 170.0 * s } else if l.content.w > 560.0 * s { 120.0 * s } else { 0.0 };
        let date_w = if wide { 150.0 * s } else if l.content.w > 440.0 * s { 128.0 * s } else { 0.0 };
        let size_x = right - size_w;
        let type_x = size_x - type_w;
        let date_x = type_x - date_w;
        Cols { name_x: x0, name_w: date_x - x0 - 12.0 * s, date_x, date_w, type_x, type_w, size_x, size_w }
    }

    fn r_clear_thumbs(&mut self) {
        self.r.remove_prefix("g:");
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
        let (bar_c, raised_c) = (p.bar, p.raised);
        let mut hits: Vec<(Rect, Hit)> = Vec::new();
        let mut drop_map: Vec<(Rect, PathBuf)> = Vec::new();
        let drop_hover = dnd::DROP_HOVER.with(|h| h.borrow().clone());
        // pastas com milhares de tipos: limita o cache de ícones
        if self.r.image_count() > 900 {
            self.r.clear_images();
            self.preview_kind = match std::mem::replace(&mut self.preview_kind, PreviewKind::Nothing) {
                PreviewKind::Thumb(_) => PreviewKind::None,
                k => k,
            };
        }
        self.r.begin();
        self.r.fill(side_c);

        // ----- abas -----
        self.r.round_rect(l.tabs, 0.0, side_c);
        let n = self.tabs.len();
        let plus_w = 34.0 * s;
        // botões da janela (minimizar, maximizar, fechar) no canto
        let cap_w = 46.0 * s;
        let zoomed = unsafe { IsZoomed(self.hwnd).as_bool() };
        let glyphs = ['\u{E921}', if zoomed { '\u{E923}' } else { '\u{E922}' }, '\u{E8BB}'];
        for ((r, h), g) in caption_buttons(l.tabs.w, s).iter().zip(glyphs.iter()) {
            let r = *r;
            if self.hover == Some(*h) {
                self.r.round_rect(r, 0.0, if *h == Hit::WinClose { [0.77, 0.17, 0.11, 1.0] } else { hover_c });
            }
            self.r.icon(*g, r, 9.0 * s, fg);
            hits.push((r, *h));
        }
        let tab_w = ((l.tabs.w - 16.0 * s - plus_w - cap_w * 3.0 - 40.0 * s) / n as f32).min(220.0 * s);
        for i in 0..n {
            let tr = Rect::new(8.0 * s + i as f32 * tab_w, 6.0 * s, tab_w - 4.0 * s, l.tabs.h - 6.0 * s);
            let active = i == self.active;
            let title = if active { Self::tab_title(&self.path) } else { Self::tab_title(&self.tabs[i].path) };
            if active {
                self.r.round_rect(tr, 8.0 * s, bar_c);
                self.r.round_rect(Rect::new(tr.x, tr.y + tr.h - 8.0 * s, tr.w, 8.0 * s), 0.0, bar_c);
                self.r.round_rect(Rect::new(tr.x + 10.0 * s, tr.y, tr.w - 20.0 * s, 2.0 * s), 1.0 * s, with_alpha(accent, 0.9));
            } else if self.hover == Some(Hit::Tab(i)) {
                self.r.round_rect(tr, 8.0 * s, hover_c);
            }
            let close_w = if n > 1 { 22.0 * s } else { 0.0 };
            self.r.text(&title, Rect::new(tr.x + 12.0 * s, tr.y, tr.w - 20.0 * s - close_w, tr.h), 12.0 * s, if active { fg } else { dim }, Align::Left, active);
            hits.push((tr, Hit::Tab(i)));
            if n > 1 {
                let cr = Rect::new(tr.x + tr.w - close_w - 4.0 * s, tr.y + (tr.h - 22.0 * s) / 2.0, 22.0 * s, 22.0 * s);
                if self.hover == Some(Hit::TabClose(i)) {
                    self.r.round_rect(cr, 6.0 * s, hover_c);
                }
                self.r.icon(G_CLOSE, cr, 8.0 * s, dim);
                hits.push((cr, Hit::TabClose(i)));
            }
        }
        let pr = Rect::new(8.0 * s + n as f32 * tab_w, 8.0 * s, plus_w - 6.0 * s, l.tabs.h - 12.0 * s);
        if self.hover == Some(Hit::NewTab) {
            self.r.round_rect(pr, 8.0 * s, hover_c);
        }
        self.r.icon(G_ADD, pr, 10.0 * s, dim);
        hits.push((pr, Hit::NewTab));

        // ----- barra de ferramentas -----
        self.r.round_rect(Rect::new(0.0, l.tool.y, l.tool.w, l.tool.h + l.cmd.h), 0.0, bar_c);
        let bsz = 32.0 * s;
        let by = l.tool.y + (l.tool.h - bsz) / 2.0;
        let mut x = 10.0 * s;
        let buttons = [(Hit::Back, G_BACK, !self.back.is_empty()), (Hit::Fwd, G_FWD, !self.fwd.is_empty()), (Hit::Up, G_UP, self.path.is_some()), (Hit::Refresh, G_REFRESH, true)];
        for (hit, g, enabled) in buttons {
            let br = Rect::new(x, by, bsz, bsz);
            if enabled && self.hover == Some(hit) {
                self.r.round_rect(br, 8.0 * s, hover_c);
            }
            self.r.icon(g, br, 11.5 * s, if enabled { fg } else { with_alpha(dim, 0.35) });
            if enabled {
                hits.push((br, hit));
            }
            x += bsz + 2.0 * s;
        }
        x += 6.0 * s;
        let search_w = (280.0 * s).min((l.tool.w - x) * 0.34);
        let addr = Rect::new(x, by, l.tool.w - x - search_w - 18.0 * s, bsz);
        let search = Rect::new(addr.x + addr.w + 8.0 * s, by, search_w, bsz);
        let editing_addr = matches!(self.edit, Some(Edit::Address | Edit::Batch));
        self.r.round_rect(addr, 8.0 * s, field);
        if editing_addr {
            self.r.round_rect(Rect::new(addr.x + 1.0 * s, addr.y + addr.h - 2.0 * s, addr.w - 2.0 * s, 2.0 * s), 1.0 * s, accent);
        }
        hits.push((addr, Hit::Address));
        let ai = Rect::new(addr.x + 10.0 * s, addr.y, addr.w - 20.0 * s, addr.h);
        self.crumb_paths.clear();
        if editing_addr {
            draw_edit(&mut self.r, &self.text, self.caret, ai, 12.5 * s, fg, accent);
        } else {
            // ícone + partes do caminho (cada uma leva para aquela pasta)
            let crumbs = self.crumbs();
            let glyph = if self.path.is_none() { G_PC } else { '\u{E8B7}' };
            self.r.icon(glyph, Rect::new(ai.x, ai.y, 20.0 * s, ai.h), 12.0 * s, accent);
            let x0 = ai.x + 26.0 * s;
            let sep_w = 16.0 * s;
            let widths: Vec<f32> = crumbs.iter().map(|(t, _)| self.r.text_width(t, 12.5 * s, false) + 14.0 * s).collect();
            let n = crumbs.len();
            let ell_w = 26.0 * s;
            let avail = ai.x + ai.w - x0;
            let need = |from: usize| widths[from..].iter().sum::<f32>() + sep_w * (n - from).saturating_sub(1) as f32 + if from > 0 { ell_w + sep_w } else { 0.0 };
            let mut start = 0;
            while start + 1 < n && need(start) > avail {
                start += 1;
            }
            let mut cx = x0;
            if start > 0 {
                self.r.text("…", Rect::new(cx, ai.y, ell_w, ai.h), 12.5 * s, dim, Align::Center, false);
                cx += ell_w;
                self.r.icon('\u{E76C}', Rect::new(cx, ai.y, sep_w, ai.h), 7.0 * s, dim);
                cx += sep_w;
            }
            for (k, (t, p)) in crumbs.iter().enumerate().skip(start) {
                let last = k + 1 == n;
                let w = widths[k].min(ai.x + ai.w - cx);
                let r = Rect::new(cx, addr.y + 4.0 * s, w, addr.h - 8.0 * s);
                if self.hover == Some(Hit::Crumb(k)) {
                    self.r.round_rect(r, 6.0 * s, hover_c);
                }
                self.r.text(t, Rect::new(r.x + 7.0 * s, ai.y, r.w - 8.0 * s, ai.h), 12.5 * s, if last { fg } else { with_alpha(fg, 0.72) }, Align::Left, false);
                hits.push((r, Hit::Crumb(k)));
                cx += w;
                if !last {
                    self.r.icon('\u{E76C}', Rect::new(cx, ai.y, sep_w, ai.h), 7.0 * s, dim);
                    cx += sep_w;
                }
                self.crumb_paths.push(p.clone());
            }
            // as partes que ficaram de fora também contam no índice
            for _ in 0..start {
                self.crumb_paths.insert(0, None);
            }
        }
        let editing_search = self.edit == Some(Edit::Search);
        self.r.round_rect(search, bsz / 2.0, field);
        if editing_search {
            self.r.round_rect(Rect::new(search.x + 12.0 * s, search.y + search.h - 2.0 * s, search.w - 24.0 * s, 2.0 * s), 1.0 * s, accent);
        }
        self.r.icon(G_SEARCH, Rect::new(search.x + 8.0 * s, search.y, 24.0 * s, search.h), 11.0 * s, dim);
        let si = Rect::new(search.x + 34.0 * s, search.y, search.w - 44.0 * s, search.h);
        if editing_search {
            draw_edit(&mut self.r, &self.search, self.caret, si, 12.5 * s, fg, accent);
        } else if self.search.is_empty() {
            let place = self.path.as_ref().map(|p| format!("Pesquisar em {}", shell::display_name(p))).unwrap_or_else(|| "Pesquisar".into());
            self.r.text(&place, si, 12.0 * s, dim, Align::Left, false);
        } else {
            self.r.text(&self.search, si, 12.5 * s, fg, Align::Left, false);
        }
        if self.path.is_some() {
            hits.push((search, Hit::Search));
        }

        // ----- barra de comandos -----
        let computer_view = self.path.is_none();
        let has_sel = !self.multi.is_empty() && !computer_view;
        let only_files = has_sel && only_files(&self.multi, &self.view, &self.all);
        // o celular ligou/desligou: relê a lista (a trava só aqui, uma vez por mudança)
        if PHONE_GEN.load(std::sync::atomic::Ordering::Relaxed) != self.phones_gen {
            self.phones_gen = PHONE_GEN.load(std::sync::atomic::Ordering::Relaxed);
            self.phones = phones();
        }
        let can_paste = !computer_view && unsafe { windows::Win32::System::DataExchange::IsClipboardFormatAvailable(15).is_ok() };
        let ch = 32.0 * s;
        let cy = l.cmd.y + (l.cmd.h - ch) / 2.0 - 2.0 * s;
        let mut x = 10.0 * s;
        let mut tip: Option<(Rect, &str)> = None;
        {
            let label = "Nova pasta";
            let w = self.r.text_width(label, 12.5 * s, false) + 40.0 * s;
            let r = Rect::new(x, cy, w, ch);
            let on = !computer_view;
            if on && self.hover == Some(Hit::Cmd(0)) {
                self.r.round_rect(r, 8.0 * s, hover_c);
            }
            self.r.icon(G_ADD, Rect::new(r.x + 8.0 * s, r.y, 18.0 * s, r.h), 11.0 * s, if on { accent } else { with_alpha(dim, 0.35) });
            self.r.text(label, Rect::new(r.x + 30.0 * s, r.y, w - 34.0 * s, r.h), 12.5 * s, if on { fg } else { with_alpha(dim, 0.5) }, Align::Left, false);
            if on {
                hits.push((r, Hit::Cmd(0)));
            }
            x += w + 8.0 * s;
        }
        self.r.vline(x, cy + 7.0 * s, ch - 14.0 * s, line);
        x += 9.0 * s;
        let mut cmds: Vec<(u8, char, &str, bool)> = vec![(1, '\u{E8C6}', "Recortar (Ctrl+X)", has_sel), (2, '\u{E8C8}', "Copiar (Ctrl+C)", has_sel), (3, '\u{E77F}', "Colar (Ctrl+V)", can_paste), (4, '\u{E8AC}', "Renomear (F2)", self.multi.len() == 1 && !computer_view)];
        if !self.phones.is_empty() {
            cmds.push((5, '\u{E8EA}', "Enviar para o celular", only_files));
        }
        cmds.push((6, '\u{E74D}', "Excluir (Delete)", has_sel));
        cmds.push((7, '\u{E7BF}', "Pôr na cesta (Ctrl+B)", has_sel));
        for (id, g, label, on) in cmds {
            let r = Rect::new(x, cy, 36.0 * s, ch);
            if on && self.hover == Some(Hit::Cmd(id)) {
                self.r.round_rect(r, 8.0 * s, hover_c);
                tip = Some((r, label));
            }
            let col = if !on { with_alpha(dim, 0.3) } else if id == 6 { [0.98, 0.5, 0.48, 1.0] } else { fg };
            self.r.icon(g, r, 12.0 * s, col);
            if on {
                hits.push((r, Hit::Cmd(id)));
            }
            x += 36.0 * s + 2.0 * s;
        }
        // à direita: ordenar e modos de exibição
        let mut rx = l.cmd.w - 10.0 * s;
        let toggles = [
            (Hit::TogglePreview, '\u{E8A1}', self.show_preview, "Painel de prévia (Alt+P)"),
            (Hit::ToggleHidden, G_EYE, self.show_hidden, "Itens ocultos (Ctrl+H)"),
            (Hit::ToggleView, if self.mode == ViewMode::Grid { G_LIST } else { G_GRID }, false, if self.mode == ViewMode::Grid { "Ver em lista" } else { "Ver em grade" }),
        ];
        for (hit, g, on, label) in toggles {
            rx -= 36.0 * s;
            let rr = Rect::new(rx, cy, 36.0 * s, ch);
            if on {
                self.r.round_rect(rr, 8.0 * s, with_alpha(accent, 0.22));
            } else if self.hover == Some(hit) {
                self.r.round_rect(rr, 8.0 * s, hover_c);
            }
            if self.hover == Some(hit) {
                tip = Some((rr, label));
            }
            self.r.icon(g, rr, 12.0 * s, if on { accent } else { fg });
            hits.push((rr, hit));
            rx -= 2.0 * s;
        }
        rx -= 7.0 * s;
        self.r.vline(rx, cy + 7.0 * s, ch - 14.0 * s, line);
        rx -= 9.0 * s;
        if !computer_view {
            let key_name = match self.sort {
                SortKey::Name => "Nome",
                SortKey::Modified => "Data",
                SortKey::Type => "Tipo",
                SortKey::Size => "Tamanho",
            };
            let label = format!("Ordenar: {key_name}");
            let w = self.r.text_width(&label, 12.5 * s, false) + 58.0 * s;
            rx -= w;
            let r = Rect::new(rx, cy, w, ch);
            if self.hover == Some(Hit::Sort) {
                self.r.round_rect(r, 8.0 * s, hover_c);
            }
            self.r.icon(if self.desc { G_SORT_DOWN } else { G_SORT_UP }, Rect::new(r.x + 8.0 * s, r.y, 18.0 * s, r.h), 10.0 * s, accent);
            self.r.text(&label, Rect::new(r.x + 30.0 * s, r.y, w - 48.0 * s, r.h), 12.5 * s, fg, Align::Left, false);
            self.r.icon('\u{E70D}', Rect::new(r.x + w - 20.0 * s, r.y, 14.0 * s, r.h), 7.0 * s, dim);
            hits.push((r, Hit::Sort));
            self.sort_btn = r;
        }

        // ----- barra lateral -----
        self.r.round_rect(l.side, 0.0, side_c);
        // corrige a rolagem aqui: cobre o redimensionar e a lista que mudou
        let side_h = side_content_h(&self.side, s);
        self.side_scroll = clamp_scroll(self.side_scroll, side_h, l.side.h);
        let side_over = side_h > l.side.h;
        if side_over {
            self.r.push_clip(l.side);
        }
        let mut y = l.side.y + 8.0 * s - self.side_scroll;
        let side = self.side.clone();
        for (i, item) in side.iter().enumerate() {
            match item {
                Side::Header(t) => {
                    y += 6.0 * s;
                    self.r.text(t, Rect::new(l.side.x + 18.0 * s, y, l.side.w - 24.0 * s, 20.0 * s), 11.0 * s, dim, Align::Left, true);
                    y += 22.0 * s;
                }
                Side::Item { label, path, glyph, usage, tag } => {
                    let tall = if usage.is_some() { 10.0 * s } else { 0.0 };
                    let rr = Rect::new(l.side.x + 8.0 * s, y, l.side.w - 16.0 * s, SIDE_ROW * s - 2.0 * s + tall);
                    let active = tag.is_none() && &self.path == path && self.deep.as_ref().is_none_or(|d| d.label.is_none());
                    let dropping = drop_hover.is_some() && path.as_ref() == drop_hover.as_ref();
                    if active || dropping {
                        self.r.round_rect(rr, 8.0 * s, sel_c);
                        if active {
                            self.r.round_rect(Rect::new(rr.x, rr.y + 8.0 * s, 3.0 * s, rr.h - 16.0 * s), 1.5 * s, accent);
                        }
                    } else if self.hover == Some(Hit::Side(i)) {
                        self.r.round_rect(rr, 8.0 * s, hover_c);
                    }
                    let line_h = SIDE_ROW * s - 2.0 * s;
                    if *tag == Some(BASKET_TAG) {
                        self.r.icon(*glyph, Rect::new(rr.x + 8.0 * s, rr.y, 22.0 * s, line_h), 12.0 * s, accent);
                    } else if let Some(c) = tag {
                        self.r.circle(rr.x + 19.0 * s, rr.y + line_h / 2.0, 5.5 * s, batch::TAGS[*c as usize].1);
                    } else {
                        self.r.icon(*glyph, Rect::new(rr.x + 8.0 * s, rr.y, 22.0 * s, line_h), 12.0 * s, if active { accent } else { dim });
                    }
                    self.r.text(label, Rect::new(rr.x + 36.0 * s, rr.y, rr.w - 40.0 * s, line_h), 12.5 * s, fg, Align::Left, active);
                    // disco: barra de espaço usado (vermelha quando quase cheio)
                    if let Some(u) = usage {
                        let br = Rect::new(rr.x + 36.0 * s, rr.y + line_h - 2.0 * s, rr.w - 48.0 * s, 4.0 * s);
                        self.r.round_rect(br, 2.0 * s, with_alpha(dim, 0.25));
                        let col = if *u > 0.9 { [0.94, 0.33, 0.31, 1.0] } else { accent };
                        self.r.round_rect(Rect::new(br.x, br.y, br.w * u.clamp(0.02, 1.0), br.h), 2.0 * s, col);
                    }
                    // só a parte visível clica e recebe arrastos (não invade a barra de cima)
                    if let Some(vis) = clip_rect(rr, l.side) {
                        hits.push((vis, Hit::Side(i)));
                        if let (Some(pth), None) = (path, tag) {
                            drop_map.push((vis, pth.clone()));
                        }
                    }
                    y += SIDE_ROW * s + tall;
                }
            }
        }
        if side_over {
            self.r.pop_clip();
            // barra de rolagem fina, igual à da lista
            let bh = (l.side.h * l.side.h / side_h).max(30.0 * s);
            let byy = l.side.y + (l.side.h - bh) * (self.side_scroll / (side_h - l.side.h).max(1.0)).clamp(0.0, 1.0);
            self.r.round_rect(Rect::new(l.side.x + l.side.w - 6.0 * s, byy, 3.0 * s, bh), 1.5 * s, with_alpha(fg, 0.25));
        }

        // ----- conteúdo (cartão) -----
        self.r.round_rect(Rect::new(l.card.x - 1.0, l.card.y - 1.0, l.card.w + 2.0, l.card.h + 2.0), 11.0 * s, line);
        self.r.round_rect(l.card, 10.0 * s, bg);
        hits.push((l.content, Hit::Content));
        let computer = self.path.is_none();
        let cols = self.columns(&l);
        if !self.grid() {
            let heads: Vec<(SortKey, &str, f32, f32, Align)> = if computer {
                vec![(SortKey::Name, "Nome", cols.name_x, cols.name_w, Align::Left)]
            } else {
                vec![
                    (SortKey::Name, "Nome", cols.name_x, cols.name_w, Align::Left),
                    (SortKey::Modified, "Data de modificação", cols.date_x, cols.date_w, Align::Left),
                    (SortKey::Type, if self.deep.is_some() { "Local" } else { "Tipo" }, cols.type_x, cols.type_w, Align::Left),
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
        }

        if let Some((items, bytes)) = &self.cleanup {
            let b = Rect::new(l.banner.x + 12.0 * s, l.banner.y + 10.0 * s, l.banner.w - 24.0 * s, l.banner.h - 16.0 * s);
            self.r.round_rect(b, 10.0 * s, with_alpha(accent, 0.12));
            self.r.round_rect(Rect::new(b.x, b.y + 10.0 * s, 3.0 * s, b.h - 20.0 * s), 1.5 * s, accent);
            self.r.icon('\u{E74D}', Rect::new(b.x + 10.0 * s, b.y, 28.0 * s, b.h), 14.0 * s, accent);
            let msg = format!("{} para limpar · {}", plural(items.len(), "item", "itens"), fs::size_text(*bytes));
            let btns = [(Hit::CleanNow, "Limpar", 84.0), (Hit::CleanShow, "Ver", 56.0), (Hit::CleanLater, "Agora não", 92.0)];
            let mut bx = b.x + b.w - 8.0 * s;
            for (h, t, w) in btns.iter().rev() {
                let w = w * s;
                bx -= w;
                let r = Rect::new(bx, b.y + (b.h - 30.0 * s) / 2.0, w, 30.0 * s);
                let main = *h == Hit::CleanNow;
                let base = if main { with_alpha(accent, 0.55) } else { with_alpha(fg, 0.08) };
                self.r.round_rect(r, 8.0 * s, if self.hover == Some(*h) { with_alpha(accent, if main { 0.75 } else { 0.25 }) } else { base });
                self.r.text(t, r, 12.0 * s, fg, Align::Center, main);
                hits.push((r, *h));
                bx -= 6.0 * s;
            }
            self.r.text(&msg, Rect::new(b.x + 44.0 * s, b.y + 6.0 * s, bx - b.x - 50.0 * s, 20.0 * s), 12.5 * s, fg, Align::Left, true);
            self.r.text("Instaladores velhos e zips já extraídos", Rect::new(b.x + 44.0 * s, b.y + 25.0 * s, bx - b.x - 50.0 * s, 18.0 * s), 11.5 * s, dim, Align::Left, false);
        }
        let (rh, per) = self.row_metrics(&l);
        let count = self.item_count();
        let gg = self.grid_groups(&l);
        let (first, last) = if let Some(gg) = &gg {
            let r = gg.visible(self.scroll, self.scroll + l.list.h);
            (r.start.min(count), r.end.min(count))
        } else if self.grouped() {
            // primeiro item que aparece e o primeiro depois da tela
            let (mut lo, mut hi) = (0usize, count);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if self.row_top(mid, rh, per) + rh <= self.scroll {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            let mut last = lo;
            while last < count && self.row_top(last, rh, per) < self.scroll + l.list.h {
                last += 1;
            }
            (lo, last)
        } else {
            let first_row = (self.scroll / rh).floor().max(0.0) as usize;
            let rows_vis = (l.list.h / rh).ceil() as usize + 1;
            ((first_row * per).min(count), ((first_row + rows_vis) * per).min(count))
        };
        if self.grouped() {
            let gh = self.group_h();
            for (start, label) in self.groups.clone() {
                if start < first || start > last {
                    continue;
                }
                let gy = l.list.y + self.row_top(start, rh, per) - gh - self.scroll;
                let tr = Rect::new(cols.name_x, gy + 8.0 * s, l.content.w, gh - 8.0 * s);
                self.r.text(&label, tr, 12.5 * s, fg, Align::Left, true);
                let n = self.groups.iter().find(|g| g.0 > start).map(|g| g.0).unwrap_or(count) - start;
                let lw = self.r.text_width(&label, 12.5 * s, true);
                self.r.text(&n.to_string(), Rect::new(cols.name_x + lw + 8.0 * s, gy + 8.0 * s, 60.0 * s, gh - 8.0 * s), 11.5 * s, dim, Align::Left, false);
                self.r.hline(cols.name_x + lw + 34.0 * s, gy + 8.0 * s + (gh - 8.0 * s) / 2.0, l.content.x + l.content.w - 18.0 * s - (cols.name_x + lw + 34.0 * s), line);
            }
        }
        let mut thumbs_made = 0;
        self.thumbs_pending = false;
        self.r.push_clip(l.list);
        if let Some(gg) = &gg {
            // títulos da linha do tempo na grade: o mesmo visual da lista, na largura toda
            let gh = self.group_h();
            for ((_, n, hy), (_, label)) in gg.heads().zip(self.groups.clone()) {
                let gy = l.list.y + hy - self.scroll;
                if gy + gh <= l.list.y || gy >= l.list.y + l.list.h {
                    continue;
                }
                let tr = Rect::new(cols.name_x, gy + 8.0 * s, l.content.w, gh - 8.0 * s);
                self.r.text(&label, tr, 12.5 * s, fg, Align::Left, true);
                let lw = self.r.text_width(&label, 12.5 * s, true);
                self.r.text(&n.to_string(), Rect::new(cols.name_x + lw + 8.0 * s, gy + 8.0 * s, 60.0 * s, gh - 8.0 * s), 11.5 * s, dim, Align::Left, false);
                self.r.hline(cols.name_x + lw + 34.0 * s, gy + 8.0 * s + (gh - 8.0 * s) / 2.0, l.content.x + l.content.w - 18.0 * s - (cols.name_x + lw + 34.0 * s), line);
            }
        }
        for i in first..last {
            if computer {
                // cada disco é um cartão: ícone, nome, barra de espaço e quanto sobra
                let cw = (l.list.w - 16.0 * s) / per as f32;
                let cx = l.list.x + 8.0 * s + (i % per) as f32 * cw;
                let ry = l.list.y + 8.0 * s + (i / per) as f32 * rh - self.scroll;
                let card = Rect::new(cx + 4.0 * s, ry + 4.0 * s, cw - 8.0 * s, rh - 8.0 * s);
                let base = if self.sel == Some(i) { sel_c } else if self.hover == Some(Hit::Drive(i)) { with_alpha(fg, 0.075) } else { field };
                self.r.round_rect(card, 10.0 * s, base);
                let d = self.drives[i].clone();
                let key = format!("d:{}", d.root.display());
                if !self.r.has_image(&key) {
                    if let (Some(h), _) = shell::icon_and_type(&d.root, true, true) {
                        self.r.add_hicon(&key, h);
                        shell::destroy_icon(h);
                    }
                }
                self.r.draw_image(&key, Rect::new(card.x + 16.0 * s, card.y + (card.h - 36.0 * s) / 2.0, 36.0 * s, 36.0 * s), 1.0);
                let tx = card.x + 66.0 * s;
                let tw = card.w - 66.0 * s - 16.0 * s;
                self.r.text(&d.label, Rect::new(tx, card.y + 12.0 * s, tw, 22.0 * s), 13.5 * s, fg, Align::Left, true);
                if d.total > 0 {
                    let used = 1.0 - d.free as f32 / d.total as f32;
                    let bh = 6.0 * s;
                    let byy = card.y + 40.0 * s;
                    self.r.round_rect(Rect::new(tx, byy, tw, bh), bh / 2.0, with_alpha(fg, 0.1));
                    let col = if used > 0.9 { [1.0, 0.36, 0.33, 1.0] } else { accent };
                    self.r.round_rect(Rect::new(tx, byy, (tw * used).max(bh), bh), bh / 2.0, col);
                    let txt = format!("{} livres de {}", fs::size_text(d.free), fs::size_text(d.total));
                    self.r.text(&txt, Rect::new(tx, byy + 10.0 * s, tw, 18.0 * s), 11.5 * s, dim, Align::Left, false);
                }
                hits.push((card, Hit::Drive(i)));
                drop_map.push((card, d.root.clone()));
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
            let selected = self.multi.contains(&i);
            let dropping = e.is_dir && drop_hover.as_ref() == Some(&e.path);
            let cloud = match e.cloud {
                Cloud::Online => Some((G_CLOUD, dim)),
                Cloud::Local => Some((G_CHECK, [0.4, 0.8, 0.5, 1.0])),
                Cloud::Pinned => Some((G_CHECK, accent)),
                Cloud::None => None,
            };
            if self.grid() {
                // ---- grade ----
                // com a linha do tempo cada grupo começa numa linha nova
                let (ry, gj) = match gg.as_ref().and_then(|gg| gg.pos(i)) {
                    Some((y, c)) => (y, c),
                    None => (6.0 * s + (i / per) as f32 * rh, i % per),
                };
                // as colunas se espalham pela largura toda
                let tw = (l.list.w - 16.0 * s) / per as f32;
                let tx = l.list.x + 8.0 * s + gj as f32 * tw;
                let ty = l.list.y + ry - self.scroll;
                let tile = Rect::new(tx + 2.0 * s, ty + 2.0 * s, tw - 4.0 * s, rh - 6.0 * s);
                if selected || dropping {
                    self.r.round_rect(tile, 10.0 * s, sel_c);
                } else if self.hover == Some(Hit::Row(i)) {
                    self.r.round_rect(tile, 10.0 * s, hover_c);
                }
                if self.sel == Some(i) && self.multi.len() > 1 {
                    self.r.round_rect(Rect::new(tile.x, tile.y + tile.h - 3.0 * s, tile.w, 3.0 * s), 1.5 * s, accent);
                }
                let thumb_r = Rect::new(tile.x + (tile.w - THUMB * s) / 2.0, tile.y + 8.0 * s, THUMB * s, THUMB * s);
                let gkey = format!("g:{}", e.path.display());
                let mut drawn = false;
                if !e.is_dir {
                    if self.r.has_image(&gkey) {
                        self.r.draw_image(&gkey, thumb_r, 1.0);
                        drawn = true;
                    } else if wants_thumb(&e.ext) {
                        if thumbs_made < 6 {
                            thumbs_made += 1;
                            // só na nuvem: usa só a miniatura que já existe, sem baixar
                            if let Some(bmp) = shell::thumbnail(&e.path, (THUMB * s) as i32, e.cloud == Cloud::Online) {
                                if self.r.add_hbitmap(&gkey, bmp) {
                                    self.r.draw_image(&gkey, thumb_r, 1.0);
                                    drawn = true;
                                }
                            } else {
                                self.r.add_marker(&gkey); // não tem miniatura: não tenta de novo
                            }
                        } else {
                            self.thumbs_pending = true;
                        }
                    }
                }
                if !drawn {
                    let icon_r = Rect::new(tile.x + (tile.w - 56.0 * s) / 2.0, tile.y + 8.0 * s + (THUMB - 56.0) * s / 2.0, 56.0 * s, 56.0 * s);
                    self.r.draw_image(&key, icon_r, if e.hidden() { 0.5 } else { 1.0 });
                }
                if let Some((g, c)) = cloud {
                    self.r.icon(g, Rect::new(tile.x + tile.w - 22.0 * s, tile.y + 6.0 * s, 16.0 * s, 16.0 * s), 9.0 * s, c);
                }
                let name_y = tile.y + 8.0 * s + THUMB * s + 4.0 * s;
                if self.edit == Some(Edit::Rename(i)) {
                    let name_r = Rect::new(tile.x + 6.0 * s, name_y, tile.w - 12.0 * s, 20.0 * s);
                    self.r.round_rect(name_r, 5.0 * s, [0.0, 0.0, 0.0, 0.7]);
                    draw_edit(&mut self.r, &self.text, self.caret, name_r, 12.0 * s, fg, accent);
                } else {
                    // até duas linhas, como no Explorer
                    let name_r = Rect::new(tile.x + 4.0 * s, name_y, tile.w - 8.0 * s, 34.0 * s);
                    self.r.text_wrap(&e.name, name_r, 12.0 * s, if e.hidden() { dim } else { fg }, false);
                }
                if let Some(c) = batch::tag_of(&e.path) {
                    self.r.circle(tile.x + 12.0 * s, tile.y + 12.0 * s, 5.0 * s, batch::TAGS[c as usize].1);
                }
                hits.push((tile, Hit::Row(i)));
                if e.is_dir {
                    drop_map.push((tile, e.path.clone()));
                }
                continue;
            }
            // ---- lista ----
            let ry = l.list.y + self.row_top(i, rh, per) - self.scroll;
            let row = Rect::new(l.content.x + 6.0 * s, ry + 1.0 * s, l.content.w - 12.0 * s, rh - 2.0 * s);
            if selected || dropping {
                self.r.round_rect(row, 6.0 * s, sel_c);
            } else if self.hover == Some(Hit::Row(i)) {
                self.r.round_rect(row, 6.0 * s, hover_c);
            }
            if self.sel == Some(i) && self.multi.len() > 1 {
                self.r.round_rect(Rect::new(row.x, row.y + 6.0 * s, 3.0 * s, row.h - 12.0 * s), 1.5 * s, accent);
            }
            self.r.draw_image(&key, Rect::new(cols.name_x, ry + (rh - 20.0 * s) / 2.0, 20.0 * s, 20.0 * s), if e.hidden() { 0.5 } else { 1.0 });
            let name_rect = Rect::new(cols.name_x + 30.0 * s, ry, cols.name_w - 52.0 * s, rh);
            if self.edit == Some(Edit::Rename(i)) {
                let box_r = Rect::new(name_rect.x - 4.0 * s, ry + 3.0 * s, name_rect.w + 8.0 * s, rh - 6.0 * s);
                self.r.round_rect(box_r, 5.0 * s, [0.0, 0.0, 0.0, 0.7]);
                self.r.round_rect(Rect::new(box_r.x, box_r.y + box_r.h - 2.0 * s, box_r.w, 2.0 * s), 1.0 * s, accent);
                draw_edit(&mut self.r, &self.text, self.caret, Rect::new(name_rect.x, ry, name_rect.w, rh), 12.5 * s, fg, accent);
            } else {
                let tag = batch::tag_of(&e.path);
                let nr = if tag.is_some() { Rect::new(name_rect.x + 14.0 * s, name_rect.y, name_rect.w - 14.0 * s, name_rect.h) } else { name_rect };
                if let Some(c) = tag {
                    self.r.circle(name_rect.x + 4.0 * s, ry + rh / 2.0, 4.5 * s, batch::TAGS[c as usize].1);
                }
                self.r.text(&e.name, nr, 12.5 * s, if e.hidden() { dim } else { fg }, Align::Left, false);
            }
            if let Some((g, c)) = cloud {
                self.r.icon(g, Rect::new(cols.name_x + cols.name_w - 18.0 * s, ry, 18.0 * s, rh), 10.0 * s, c);
            }
            if cols.date_w > 0.0 {
                self.r.text(&fs::date_text(e.modified), Rect::new(cols.date_x, ry, cols.date_w - 8.0 * s, rh), 12.0 * s, dim, Align::Left, false);
            }
            if cols.type_w > 0.0 && self.deep.is_some() {
                let loc = e.path.parent().and_then(|p| self.path.as_ref().and_then(|root| p.strip_prefix(root).ok())).map(|r| r.display().to_string()).unwrap_or_default();
                let loc = if loc.is_empty() { ".".to_string() } else { loc };
                self.r.text(&loc, Rect::new(cols.type_x, ry, cols.type_w - 8.0 * s, rh), 12.0 * s, dim, Align::Left, false);
            } else if cols.type_w > 0.0 {
                let ty = self.type_of(k);
                self.r.text(&ty, Rect::new(cols.type_x, ry, cols.type_w - 8.0 * s, rh), 12.0 * s, dim, Align::Left, false);
            }
            if !e.is_dir {
                self.r.text(&fs::size_text(e.size), Rect::new(cols.size_x, ry, cols.size_w, rh), 12.0 * s, dim, Align::Right, false);
            } else if self.deep.is_none() {
                let t = match sizes::get(&e.path) {
                    Some(z) if z.complete => fs::size_text(z.bytes),
                    Some(z) => format!("+{}", fs::size_text(z.bytes)),
                    None => "…".into(),
                };
                self.r.text(&t, Rect::new(cols.size_x, ry, cols.size_w, rh), 12.0 * s, with_alpha(dim, 0.8), Align::Right, false);
            }
            hits.push((row, Hit::Row(i)));
            if e.is_dir {
                drop_map.push((row, e.path.clone()));
            }
        }
        if count == 0 {
            let msg = match &self.error {
                Some(e) => e.clone(),
                None if self.deep.as_ref().is_some_and(|d| !d.done) => "Procurando nas subpastas…".into(),
                None if !self.search.is_empty() => "Nenhum item corresponde à pesquisa".into(),
                None => "Esta pasta está vazia".into(),
            };
            self.r.text(&msg, Rect::new(l.list.x, l.list.y + 40.0 * s, l.list.w, 30.0 * s), 13.0 * s, dim, Align::Center, false);
        }
        self.r.pop_clip();
        if self.thumbs_pending {
            unsafe { SetTimer(self.hwnd, T_THUMBS, 15, None) };
        }
        // barra de rolagem
        let total = self.content_h(&l, rh, per);
        if total > l.list.h {
            let bh = (l.list.h * l.list.h / total).max(30.0 * s);
            let byy = l.list.y + (l.list.h - bh) * (self.scroll / self.max_scroll().max(1.0)).clamp(0.0, 1.0);
            self.r.round_rect(Rect::new(l.content.x + l.content.w - 6.0 * s, byy, 3.0 * s, bh), 1.5 * s, with_alpha(fg, 0.25));
        }

        // ----- barra de status -----
        self.r.hline(l.status.x + 10.0 * s, l.status.y, l.status.w - 20.0 * s, line);
        let mut st = format!("{count} {}", if count == 1 { "item" } else { "itens" });
        if let Some(d) = &self.deep {
            st = if let Some(lb) = &d.label {
                format!("{count} {} {lb}", if count == 1 { "item" } else { "itens" })
            } else if d.done {
                format!("{count} resultado(s) para \"{}\" nas subpastas ({} pastas)", d.query, d.scanned)
            } else {
                format!("Procurando \"{}\"…  {count} até agora, {} pastas vistas", d.query, d.scanned)
            };
        }
        let ns = self.multi.len();
        if ns > 0 && !computer {
            let size: u64 = self.multi.iter().filter_map(|&i| self.view.get(i)).map(|&k| &self.all[k]).filter(|e| !e.is_dir).map(|e| e.size).sum();
            st.push_str(&format!("   ·   {ns} {}", if ns == 1 { "item selecionado" } else { "itens selecionados" }));
            if size > 0 {
                st.push_str(&format!("   ·   {}", fs::size_text(size)));
            }
        }
        if let (Some(err), true) = (&self.error, count > 0) {
            st.push_str(&format!("   ·   {err}"));
        }
        if self.edit == Some(Edit::Batch) {
            let base = self.text.trim();
            st = format!("Renomear {} itens: \"{base} (1)\", \"{base} (2)\"…   Enter confirma, Esc cancela", self.multi.len());
        }
        // cesta com coisas: ações à direita da barra de status
        let mut st_right = l.status.x + l.status.w - 10.0 * s;
        let nb = self.basket.len();
        if nb > 0 && !computer {
            let here = self.deep.is_none();
            let acts: Vec<(Hit, String)> = if here {
                vec![(Hit::BasketMove, "Mover para cá".into()), (Hit::BasketCopy, "Copiar para cá".into()), (Hit::BasketClear, "Esvaziar".into())]
            } else {
                vec![(Hit::BasketClear, "Esvaziar".into())]
            };
            for (h, t) in acts.iter().rev() {
                let w = self.r.text_width(t, 11.5 * s, true) + 18.0 * s;
                st_right -= w;
                let r = Rect::new(st_right, l.status.y + 3.0 * s, w, l.status.h - 6.0 * s);
                if self.hover == Some(*h) {
                    self.r.round_rect(r, 6.0 * s, hover_c);
                }
                self.r.text(t, r, 11.5 * s, if *h == Hit::BasketClear { dim } else { accent }, Align::Center, true);
                hits.push((r, *h));
                st_right -= 4.0 * s;
            }
            let label = format!("Cesta: {}", plural(nb, "item", "itens"));
            let w = self.r.text_width(&label, 11.5 * s, false) + 12.0 * s;
            st_right -= w;
            self.r.text(&label, Rect::new(st_right, l.status.y, w, l.status.h), 11.5 * s, fg, Align::Left, false);
        }
        self.r.text(&st, Rect::new(l.status.x + 14.0 * s, l.status.y, st_right - l.status.x - 28.0 * s, l.status.h), 11.5 * s, dim, Align::Left, false);

        // ----- painel de prévia -----
        if self.look {
            let all = Rect::new(0.0, l.cmd.y + l.cmd.h, self.r.width as f32, self.r.height as f32);
            self.r.round_rect(all, 0.0, [0.0, 0.0, 0.0, 0.55]);
            hits.push((all, Hit::LookBg));
        }
        if l.preview.w > 0.0 && (self.show_preview || self.look) {
            if self.look {
                self.r.round_rect(Rect::new(l.preview.x - 1.0, l.preview.y - 1.0, l.preview.w + 2.0, l.preview.h + 2.0), 14.0 * s, line);
                self.r.round_rect(l.preview, 14.0 * s, panel_c);
            } else {
                self.r.round_rect(Rect::new(l.preview.x - 1.0, l.preview.y - 1.0, l.preview.w + 2.0, l.preview.h + 2.0), 11.0 * s, line);
                self.r.round_rect(l.preview, 10.0 * s, panel_c);
            }
            let pad = 14.0 * s;
            // cabeçalho com X (sempre visível, acima da área do Windows)
            let head = if self.look { "Visualização rápida  ·  espaço fecha, setas trocam" } else { "Prévia" };
            self.r.text(head, Rect::new(l.preview.x + pad, l.preview.y, l.preview.w - pad * 2.0 - 30.0 * s, PREV_HEAD * s), 11.5 * s, dim, Align::Left, true);
            let xr = Rect::new(l.preview.x + l.preview.w - pad - 26.0 * s, l.preview.y + (PREV_HEAD * s - 26.0 * s) / 2.0, 26.0 * s, 26.0 * s);
            if self.hover == Some(Hit::ClosePreview) {
                self.r.round_rect(xr, 6.0 * s, hover_c);
            }
            self.r.icon(G_CLOSE, xr, 9.0 * s, dim);
            hits.push((xr, Hit::ClosePreview));
            let hr = self.preview_host_rect();
            let area = Rect::new(hr.left as f32, hr.top as f32, (hr.right - hr.left) as f32, (hr.bottom - hr.top) as f32);
            let info_y = l.preview.y + l.preview.h - 110.0 * s;
            match &self.preview_kind {
                PreviewKind::Nothing => {
                    let my = area.y + area.h * 0.38;
                    self.r.circle(area.x + area.w / 2.0, my, 34.0 * s, with_alpha(accent, 0.12));
                    self.r.icon('\u{E8A1}', Rect::new(area.x, my - 30.0 * s, area.w, 60.0 * s), 22.0 * s, accent);
                    self.r.text("Selecione um arquivo", Rect::new(area.x, my + 46.0 * s, area.w, 22.0 * s), 13.5 * s, fg, Align::Center, true);
                    self.r.text("A prévia aparece aqui (espaço abre grande)", Rect::new(area.x, my + 70.0 * s, area.w, 20.0 * s), 11.5 * s, dim, Align::Center, false);
                }
                PreviewKind::Handler => {} // o Windows desenha na caixa da prévia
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
                PreviewKind::Folder(peek) => {
                    let lh = 24.0 * s;
                    let mut y = area.y + 2.0 * s;
                    // resumo: "3 pastas · 12 arquivos · 45 MB"
                    let mut parts = Vec::new();
                    if peek.dirs > 0 {
                        parts.push(plural(peek.dirs, "pasta", "pastas"));
                    }
                    if peek.files > 0 {
                        parts.push(plural(peek.files, "arquivo", "arquivos"));
                        parts.push(fs::size_text(peek.bytes));
                    }
                    let summary = match (&peek.err, parts.is_empty()) {
                        (Some(e), _) => e.clone(),
                        (None, true) => "Pasta vazia".to_string(),
                        (None, false) => parts.join(" · "),
                    };
                    self.r.text(&summary, Rect::new(area.x, y, area.w, 20.0 * s), 11.5 * s, dim, Align::Left, false);
                    y += 26.0 * s;
                    let fits = (((area.y + area.h - y) / lh).floor().max(0.0)) as usize;
                    let n = peek.items.len();
                    let shown = if n > fits { fits.saturating_sub(1) } else { n };
                    let items: Vec<Entry> = peek.items[..shown].to_vec();
                    self.r.push_clip(area);
                    for (j, e) in items.iter().enumerate() {
                        let row = Rect::new(area.x - 6.0 * s, y, area.w + 12.0 * s, lh);
                        if self.hover == Some(Hit::PeekItem(j)) {
                            self.r.round_rect(row, 6.0 * s, hover_c);
                        }
                        hits.push((row, Hit::PeekItem(j)));
                        let key = icon_key(e);
                        if !self.r.has_image(&key) {
                            let (icon, _) = shell::icon_and_type(&e.path, e.is_dir, key.starts_with("p:"));
                            if let Some(h) = icon {
                                self.r.add_hicon(&key, h);
                                shell::destroy_icon(h);
                            }
                        }
                        let alpha = if e.hidden() { 0.5 } else { 1.0 };
                        self.r.draw_image(&key, Rect::new(area.x, y + (lh - 16.0 * s) / 2.0, 16.0 * s, 16.0 * s), alpha);
                        let size_w = if e.is_dir { 0.0 } else { 70.0 * s };
                        self.r.text(&e.name, Rect::new(area.x + 24.0 * s, y, area.w - 24.0 * s - size_w, lh), 12.0 * s, with_alpha(fg, alpha), Align::Left, false);
                        if !e.is_dir {
                            self.r.text(&fs::size_text(e.size), Rect::new(area.x + area.w - size_w, y, size_w, lh), 11.0 * s, dim, Align::Right, false);
                        }
                        y += lh;
                    }
                    if shown < n {
                        self.r.text(&format!("+ {}", plural(n - shown, "item", "itens")), Rect::new(area.x + 24.0 * s, y, area.w - 24.0 * s, lh), 11.5 * s, dim, Align::Left, false);
                    }
                    self.r.pop_clip();
                }
                PreviewKind::None => {
                    if let Some(e) = self.focused() {
                        let key = icon_key(e);
                        self.r.draw_image(&key, Rect::new(area.x + area.w / 2.0 - 32.0 * s, area.y + area.h * 0.3, 64.0 * s, 64.0 * s), 1.0);
                    }
                    if matches!(self.preview_kind, PreviewKind::None) {
                        self.r.text("Sem prévia para este tipo de arquivo", Rect::new(area.x, area.y + area.h * 0.3 + 76.0 * s, area.w, 20.0 * s), 12.0 * s, dim, Align::Center, false);
                    }
                }
                PreviewKind::Many => {
                    self.r.text(&format!("{} itens selecionados", self.multi.len()), Rect::new(area.x, area.y + area.h * 0.35, area.w, 24.0 * s), 14.0 * s, fg, Align::Center, true);
                }
            }
            if self.multi.len() <= 1 {
                if let Some(e) = self.focused().cloned() {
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
        }

        // dica do botão da barra de comandos
        if let Some((r, t)) = tip {
            let tw = self.r.text_width(t, 11.5 * s, false) + 20.0 * s;
            let tx = (r.x + r.w / 2.0 - tw / 2.0).clamp(4.0 * s, self.r.width as f32 - tw - 4.0 * s);
            let tr = Rect::new(tx, r.y + r.h + 8.0 * s, tw, 26.0 * s);
            self.r.round_rect(Rect::new(tr.x - 1.0 * s, tr.y - 1.0 * s, tr.w + 2.0 * s, tr.h + 2.0 * s), 7.0 * s, line);
            self.r.round_rect(tr, 6.0 * s, raised_c);
            self.r.text(t, tr, 11.5 * s, fg, Align::Center, false);
        }

        // ----- barra "Desfazer" (flutua em cima da lista) -----
        if let Some((text, op, since)) = &self.undo {
            let info = matches!(op, UndoOp::Info);
            let bw = (l.list.w - 40.0 * s).min(560.0 * s);
            let bh = 44.0 * s;
            let br = Rect::new(l.list.x + (l.list.w - bw) / 2.0, l.list.y + l.list.h - bh - 14.0 * s, bw, bh);
            self.r.round_rect(Rect::new(br.x - 1.0 * s, br.y - 1.0 * s, br.w + 2.0 * s, br.h + 2.0 * s), 12.0 * s, line);
            self.r.round_rect(br, 11.0 * s, raised_c);
            self.r.icon('\u{E73E}', Rect::new(br.x + 8.0 * s, br.y, 28.0 * s, bh), 11.0 * s, accent);
            let close = Rect::new(br.x + br.w - 38.0 * s, br.y + 7.0 * s, 30.0 * s, 30.0 * s);
            let ur = Rect::new(close.x - 100.0 * s, br.y + 7.0 * s, 94.0 * s, 30.0 * s);
            let text = text.clone();
            let text_end = if info { close.x } else { ur.x };
            self.r.text(&text, Rect::new(br.x + 40.0 * s, br.y, text_end - br.x - 48.0 * s, bh), 12.5 * s, fg, Align::Left, false);
            if !info {
                self.r.round_rect(ur, 8.0 * s, if self.hover == Some(Hit::Undo) { with_alpha(accent, 0.45) } else { with_alpha(accent, 0.25) });
                self.r.text("Desfazer", ur, 12.5 * s, fg, Align::Center, true);
            }
            if self.hover == Some(Hit::UndoClose) {
                self.r.round_rect(close, 8.0 * s, hover_c);
            }
            self.r.icon(G_CLOSE, close, 8.0 * s, dim);
            // quanto tempo falta
            let left = 1.0 - (since.elapsed().as_secs_f32() / UNDO_SECS as f32).clamp(0.0, 1.0);
            self.r.round_rect(Rect::new(br.x + 12.0 * s, br.y + bh - 3.0 * s, (br.w - 24.0 * s) * left, 2.0 * s), 1.0 * s, with_alpha(accent, 0.6));
            if !info {
                hits.push((ur, Hit::Undo));
            }
            hits.push((close, Hit::UndoClose));
        }

        dnd::publish(self.hwnd, drop_map, self.path.clone().map(|p| (l.content, p)));
        self.hits = hits;
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        // o último que cabe ganha: os itens específicos vêm depois de "Content"
        self.hits
            .iter()
            .rev()
            .find(|(r, h)| r.contains(x, y) && *h != Hit::Content)
            .map(|(_, h)| *h)
            .or_else(|| self.hits.iter().find(|(r, h)| r.contains(x, y) && *h == Hit::Content).map(|(_, h)| *h))
    }

    // ---------- entrada ----------

    fn mouse_down(&mut self, x: f32, y: f32) {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let hit = self.hit(x, y);
        if let Some(Edit::Rename(_)) = self.edit {
            if !matches!(hit, Some(Hit::Row(i)) if Some(Edit::Rename(i)) == self.edit) {
                self.commit_rename();
            }
        } else if self.edit.is_some() && !matches!(hit, Some(Hit::Address) | Some(Hit::Search)) {
            self.edit = None;
        }
        // um botão da janela apertado antes e solto fora não age mais
        self.win_press = None;
        match hit {
            Some(h @ (Hit::WinMin | Hit::WinMax | Hit::WinClose)) => self.win_press = Some(h),
            Some(Hit::Undo) => self.do_undo(),
            Some(Hit::Crumb(k)) => {
                if let Some(Some(p)) = self.crumb_paths.get(k).cloned() {
                    if Some(&p) != self.path.as_ref() {
                        self.navigate(Some(p), true);
                    }
                } else if self.path.is_some() && self.crumb_paths.get(k).is_some_and(|p| p.is_none()) && k == 0 && self.crumbs().first().is_some_and(|c| c.1.is_none()) {
                    self.navigate(None, true);
                }
            }
            Some(Hit::Cmd(c)) => match c {
                0 => self.new_folder(),
                1 => self.verb("cut", true),
                2 => self.verb("copy", true),
                3 => self.paste(),
                4 => self.begin_rename(),
                5 => {
                    if let Some(folder) = self.path.clone() {
                        let items = self.selected_paths();
                        self.menu_action(shell::EXTRA_FIRST + 0x30, &folder, &items);
                    }
                }
                6 => self.delete_selected(),
                7 => {
                    let sel = self.selected_paths();
                    basket_add(&sel);
                    self.refresh_caches();
                }
                _ => {}
            },
            Some(Hit::Sort) => unsafe {
                let _ = PostMessageW(self.hwnd, WM_SORTMENU, WPARAM(0), LPARAM(0));
            },
            Some(Hit::CleanNow) => self.cleanup_now(),
            Some(Hit::BasketMove) => self.basket_drop(true),
            Some(Hit::BasketCopy) => self.basket_drop(false),
            Some(Hit::BasketClear) => {
                basket_clear();
                self.refresh_caches();
                if self.deep.as_ref().is_some_and(|d| d.query == "cesta") {
                    self.end_deep();
                }
                self.invalidate();
            }
            Some(Hit::CleanShow) => {
                if let Some((items, _)) = self.cleanup.take() {
                    self.show_list(items, "para limpar (Delete manda para a Lixeira)".into(), "limpeza".into());
                }
            }
            Some(Hit::CleanLater) => {
                batch::snooze_cleanup();
                self.cleanup = None;
                self.invalidate();
            }
            Some(Hit::UndoClose) => {
                self.undo = None;
                self.invalidate();
            }
            Some(Hit::Back) => self.go_back(),
            Some(Hit::Fwd) => self.go_fwd(),
            Some(Hit::Up) => self.go_up(),
            Some(Hit::Refresh) => {
                self.refresh();
                self.preview_path = None;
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
            Some(Hit::ToggleView) => self.toggle_view(),
            Some(Hit::TogglePreview) => self.set_preview_visible(!self.show_preview),
            Some(Hit::ClosePreview) if self.look => self.set_look(false),
            Some(Hit::LookBg) => self.set_look(false),
            Some(Hit::ClosePreview) => self.set_preview_visible(false),
            Some(Hit::Tab(i)) => {
                if i != self.active {
                    self.switch_tab(i);
                }
                self.tab_drag = Some(i);
            }
            Some(Hit::TabClose(i)) => self.close_tab(i),
            Some(Hit::NewTab) => self.new_tab(self.path.clone()),
            Some(Hit::Side(i)) => match self.side.get(i).cloned() {
                Some(Side::Item { tag: Some(BASKET_TAG), .. }) => self.show_basket(),
                Some(Side::Item { tag: Some(c), .. }) => self.show_tag(c),
                Some(Side::Item { path, .. }) => self.navigate(path, true),
                _ => {}
            },
            Some(Hit::Header(k)) => {
                if self.sort == k {
                    self.desc = !self.desc;
                } else {
                    self.sort = k;
                    self.desc = matches!(k, SortKey::Modified | SortKey::Size);
                }
                LAST_SORT.with(|m| *m.borrow_mut() = Some((self.sort, self.desc)));
                let keep = self.selected_paths();
                let focus = self.focused().map(|e| e.path.clone());
                self.resort();
                self.multi = self.view.iter().enumerate().filter(|(_, &k)| keep.contains(&self.all[k].path)).map(|(i, _)| i).collect();
                self.sel = focus.and_then(|p| self.view.iter().position(|&k| self.all[k].path == p));
            }
            Some(Hit::Row(i)) => {
                // clicar num item já selecionado (sem Ctrl/Shift) pode ser o começo de um arrasto
                if self.multi.contains(&i) && !ctrl && !shift {
                    self.sel = Some(i);
                } else {
                    self.click_item(i, ctrl, shift);
                }
                self.press = Some((x, y, i));
            }
            Some(Hit::Drive(i)) => self.set_single(i),
            Some(Hit::Content) => {
                if !ctrl {
                    self.clear_sel();
                    unsafe { SetTimer(self.hwnd, T_PREVIEW, 60, None) };
                }
            }
            Some(Hit::DownloadPreview) => self.update_preview(true),
            Some(Hit::PeekItem(j)) => {
                // pasta: entra nela; arquivo: abre no app padrão
                if let PreviewKind::Folder(peek) = &self.preview_kind {
                    if let Some(e) = peek.items.get(j).cloned() {
                        if e.is_dir {
                            self.navigate(Some(e.path), true);
                        } else {
                            shell::open(&e.path);
                        }
                    }
                }
            }
            None => {}
        }
        self.invalidate();
    }

    fn mouse_up(&mut self, x: f32, y: f32) {
        self.tab_drag = None;
        // botões da janela: age ao soltar em cima (como os do Windows)
        let pressed = self.win_press.take();
        if let (Some(h), Some(now)) = (pressed, self.hit(x, y)) {
            if h == now {
                self.win_action(h);
            }
        }
        // clique simples num item que já fazia parte da seleção: fica só ele
        if let Some((px, py, i)) = self.press.take() {
            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
            let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            if !ctrl && !shift && (x - px).abs() < DRAG_START * self.s && (y - py).abs() < DRAG_START * self.s && self.multi.len() > 1 && self.multi.contains(&i) {
                self.set_single(i);
            }
        }
    }

    /// Devolve os arquivos a arrastar quando o mouse andou o bastante com o botão apertado.
    fn drag_check(&mut self, x: f32, y: f32) -> Option<(PathBuf, Vec<PathBuf>)> {
        // arrastando uma aba: troca de lugar com a que está embaixo
        if let Some(i) = self.tab_drag {
            if let Some(Hit::Tab(j)) = self.hit(x, y) {
                if j != i && j < self.tabs.len() {
                    self.save_tab();
                    self.tabs.swap(i, j);
                    if self.active == i {
                        self.active = j;
                    } else if self.active == j {
                        self.active = i;
                    }
                    self.tab_drag = Some(j);
                    self.invalidate();
                }
            }
            return None;
        }
        let (px, py, _) = self.press?;
        if (x - px).abs() < DRAG_START * self.s && (y - py).abs() < DRAG_START * self.s {
            return None;
        }
        self.press = None;
        let folder = self.path.clone()?;
        let items = self.selected_paths();
        (!items.is_empty()).then_some((folder, items))
    }

    fn toggle_view(&mut self) {
        self.mode = if self.mode == ViewMode::List { ViewMode::Grid } else { ViewMode::List };
        LAST_MODE.with(|m| *m.borrow_mut() = Some(self.mode));
        self.scroll = 0.0;
        self.ensure_visible();
        self.invalidate();
    }

    fn double_click(&mut self, x: f32, y: f32) {
        if let Some(Hit::Row(i)) | Some(Hit::Drive(i)) = self.hit(x, y) {
            self.set_single(i);
            self.open_selected();
        } else if self.hit(x, y).is_none() || matches!(self.hit(x, y), Some(Hit::Tab(_))) {
            // duplo clique no vazio da barra de abas: nova aba
            if y < TABS_H * self.s {
                self.new_tab(self.path.clone());
            }
        }
    }

    fn middle_click(&mut self, x: f32, y: f32) {
        match self.hit(x, y) {
            Some(Hit::Row(i)) => {
                if let Some(e) = self.view.get(i).map(|&k| self.all[k].clone()) {
                    if e.is_dir {
                        let keep = self.active;
                        self.new_tab(Some(e.path));
                        self.switch_tab(keep); // abre em segundo plano
                    }
                }
            }
            Some(Hit::Side(i)) => {
                if let Some(Side::Item { path, tag: None, .. }) = self.side.get(i).cloned() {
                    let keep = self.active;
                    self.new_tab(path);
                    self.switch_tab(keep);
                }
            }
            Some(Hit::Tab(i)) => self.close_tab(i),
            _ => {}
        }
    }

    fn wheel(&mut self, delta: i16, x: f32, y: f32) {
        let l = self.layout();
        // em cima da lateral rola a lateral; se ela cabe inteira, segue rolando a lista como antes
        let side_h = side_content_h(&self.side, self.s);
        let on_look = self.look && l.preview.contains(x, y);
        if l.side.contains(x, y) && !on_look && side_h > l.side.h {
            let step = SIDE_ROW * self.s * 3.0 * (delta as f32 / 120.0);
            self.side_scroll = clamp_scroll(self.side_scroll - step, side_h, l.side.h);
            self.invalidate();
            return;
        }
        let (rh, _) = self.row_metrics(&l);
        let step = rh * if self.grid() { 1.0 } else { 3.0 } * (delta as f32 / 120.0);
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
            // (o espaço é da visualização rápida)
            if let Some(c) = char::from_u32(ch).filter(|c| !c.is_control() && *c != ' ') {
                let c = c.to_lowercase().next().unwrap_or(c);
                if self.path.is_some() && !self.view.is_empty() {
                    let start = self.sel.map(|i| i + 1).unwrap_or(0);
                    let n = self.view.len();
                    if let Some(i) = (0..n).map(|j| (start + j) % n).find(|&i| self.all[self.view[i]].name.to_lowercase().starts_with(c)) {
                        self.set_single(i);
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
                Edit::Search => {
                    // Enter: procura também em todas as subpastas
                    self.edit = None;
                    self.start_deep();
                }
                Edit::Rename(_) => self.commit_rename(),
                Edit::Batch => self.commit_batch(),
            },
            0x1B => {
                if edit == Edit::Search {
                    self.search.clear();
                    if self.deep.is_some() {
                        self.end_deep();
                    }
                    self.resort();
                }
                self.edit = None;
            }
            _ => {
                if edit == Edit::Search {
                    crate::edit_char(&mut self.search, &mut self.caret, ch);
                    if self.deep.is_some() {
                        self.end_deep(); // voltou a digitar: filtra a pasta de novo
                    }
                    self.clear_sel();
                    self.scroll = 0.0;
                    self.resort();
                    // parou de digitar: procura nas subpastas também
                    unsafe {
                        let _ = KillTimer(self.hwnd, T_DEEP);
                        if self.search.trim().chars().count() >= 2 {
                            SetTimer(self.hwnd, T_DEEP, 600, None);
                        }
                    }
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
                    if let Some(e) = self.focused() {
                        shell::show_properties(self.hwnd, &e.path.clone());
                    }
                }
                v if v == 0x50 => self.set_preview_visible(!self.show_preview), // Alt+P (como o Explorer)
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
                0x41 if ctrl => self.caret = n, // Ctrl+A no campo: vai para o fim
                _ => return false,
            }
            self.invalidate();
            return true;
        }
        let n = self.item_count();
        let l = self.layout();
        let (rh, per) = self.row_metrics(&l);
        let page = ((l.list.h / rh).floor().max(1.0) as usize) * per;
        let cur = self.sel;
        let last = n.saturating_sub(1);
        // grade com a linha do tempo: as linhas mudam de tamanho a cada grupo
        if let Some(gg) = self.grid_groups(&l).filter(|_| n > 0) {
            let rows = (l.list.h / rh).floor().max(1.0) as usize;
            let to = match vk {
                v if v == VK_DOWN.0 => Some(cur.map(|i| gg.down(i).unwrap_or(i)).unwrap_or(0)),
                v if v == VK_UP.0 => Some(cur.map(|i| gg.up(i).unwrap_or(i)).unwrap_or(0)),
                v if v == VK_NEXT.0 => Some(cur.map(|i| gg.page(i, rows, true)).unwrap_or(0)),
                v if v == VK_PRIOR.0 => Some(cur.map(|i| gg.page(i, rows, false)).unwrap_or(0)),
                _ => None,
            };
            if let Some(to) = to {
                self.move_focus(to.min(last), shift);
                self.invalidate();
                return true;
            }
        }
        match vk {
            v if v == VK_DOWN.0 && n > 0 => self.move_focus(cur.map(|i| (i + per).min(last)).unwrap_or(0), shift),
            v if v == VK_UP.0 && n > 0 => self.move_focus(cur.map(|i| i.saturating_sub(per)).unwrap_or(0), shift),
            v if v == VK_RIGHT.0 && n > 0 && self.grid() => self.move_focus(cur.map(|i| (i + 1).min(last)).unwrap_or(0), shift),
            v if v == VK_LEFT.0 && n > 0 && self.grid() => self.move_focus(cur.map(|i| i.saturating_sub(1)).unwrap_or(0), shift),
            v if v == VK_NEXT.0 && n > 0 => self.move_focus(cur.map(|i| (i + page).min(last)).unwrap_or(0), shift),
            v if v == VK_PRIOR.0 && n > 0 => self.move_focus(cur.map(|i| i.saturating_sub(page)).unwrap_or(0), shift),
            v if v == VK_HOME.0 && n > 0 => self.move_focus(0, shift),
            v if v == VK_END.0 && n > 0 => self.move_focus(last, shift),
            v if v == VK_RETURN.0 => self.open_selected(),
            v if v == VK_BACK.0 => self.go_up(),
            v if v == VK_F5.0 => self.refresh(),
            v if v == VK_F2.0 => self.begin_rename(),
            v if v == VK_DELETE.0 && shift => self.verb("delete", true),
            v if v == VK_DELETE.0 => self.delete_selected(),
            v if v == VK_SPACE.0 => {
                let on = !self.look;
                self.set_look(on);
            }
            v if v == VK_ESCAPE.0 && self.look => self.set_look(false),
            v if v == VK_ESCAPE.0 => {
                if self.preview.is_some() {
                    self.close_preview(); // tira uma prévia que travou
                } else {
                    self.clear_sel();
                }
            }
            v if v == VK_TAB.0 && ctrl => {
                let n = self.tabs.len();
                let next = if shift { (self.active + n - 1) % n } else { (self.active + 1) % n };
                self.switch_tab(next);
            }
            0x41 if ctrl => self.select_all(),
            0x4C if ctrl => {
                self.text = self.path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
                self.caret = self.text.chars().count();
                self.edit = Some(Edit::Address);
            }
            0x45 | 0x46 if ctrl => {
                if self.path.is_some() {
                    self.caret = self.search.chars().count();
                    self.edit = Some(Edit::Search);
                }
            }
            0x43 if ctrl => self.verb("copy", true),
            0x58 if ctrl => self.verb("cut", true),
            0x56 if ctrl => self.paste(),
            0x5A if ctrl => self.do_undo(),
            0x42 if ctrl => {
                let sel = self.selected_paths();
                basket_add(&sel);
                self.refresh_caches();
            }
            0x4E if ctrl && shift => self.new_folder(),
            0x48 if ctrl => {
                self.show_hidden = !self.show_hidden;
                self.resort();
            }
            0x50 if ctrl => self.set_preview_visible(!self.show_preview),
            0x54 if ctrl => self.new_tab(self.path.clone()),
            0x57 if ctrl => self.close_tab(self.active),
            0x31 if ctrl && shift => {
                if self.mode != ViewMode::Grid {
                    self.toggle_view();
                }
            }
            0x36 if ctrl && shift => {
                if self.mode != ViewMode::List {
                    self.toggle_view();
                }
            }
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
        if self.layout().preview.w <= 0.0 {
            if self.preview.is_some() {
                self.close_preview();
            }
        } else if let Some(p) = &self.preview {
            p.set_rect(self.preview_host_rect());
        }
        self.invalidate();
    }
}

impl Drop for Explorer {
    fn drop(&mut self) {
        if let Some(c) = self.sizes_job.take() {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.stop_deep();
        self.preview = None;
        if self.watch_stop != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(self.watch_stop as _));
            }
        }
    }
}

struct Layout {
    tabs: Rect,
    tool: Rect,
    cmd: Rect,
    /// Cartão da lista: conteúdo + barra de status.
    card: Rect,
    side: Rect,
    content: Rect,
    /// Aviso em cima da lista (limpeza de Downloads); altura 0 sem aviso.
    banner: Rect,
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

/// Tipos que costumam ter miniatura de verdade (os outros ficam com o ícone).
fn wants_thumb(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "png" | "gif" | "bmp" | "webp" | "heic" | "heif" | "tif" | "tiff" | "ico" | "svg" | "avif" | "jfif" | "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" | "pdf" | "psd" | "docx" | "xlsx" | "pptx" | "mp3" | "flac" | "m4a"
    )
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

/// "OneDrive - Pessoal › Documentos › Faturas" (ou caminho com ›).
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
    let ext = if e.ext.is_empty() { e.name.trim_start_matches('.').to_lowercase() } else { e.ext.clone() };
    if !TEXT_EXT.contains(&ext.as_str()) || e.size > 4 * 1024 * 1024 {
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

/// Espessura da borda de redimensionar (em pixels da janela).
unsafe fn frame_thickness(hwnd: HWND) -> i32 {
    let dpi = GetDpiForWindow(hwnd);
    windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CYFRAME, dpi) + windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
}

/// Botões da janela (minimizar, maximizar, fechar) no canto da faixa das abas,
/// para uma janela de `w` px de largura na escala `s`.
fn caption_buttons(w: f32, s: f32) -> [(Rect, Hit); 3] {
    let cap_w = 46.0 * s;
    let h = (TABS_H - 4.0) * s;
    let at = |k: usize| Rect::new(w - cap_w * (3 - k) as f32, 0.0, cap_w, h);
    [(at(0), Hit::WinMin), (at(1), Hit::WinMax), (at(2), Hit::WinClose)]
}

/// O que o WM_NCHITTEST devolve num ponto (x, y) da área do cliente. `border` é
/// a faixa de redimensionar em cima (0 com a janela maximizada); `on_tab` diz se
/// ali há aba, "x" de aba ou "+". O maximizar responde HTMAXBUTTON para o
/// Windows 11 mostrar os layouts de ajuste (Snap Layouts) ao parar o mouse nele.
fn caption_ht(x: f32, y: f32, w: f32, s: f32, border: f32, on_tab: bool) -> u32 {
    if y < border {
        return HTTOP;
    }
    if y >= TABS_H * s {
        return HTCLIENT;
    }
    match caption_buttons(w, s).iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h) {
        Some(Hit::WinMax) => HTMAXBUTTON,
        Some(_) => HTCLIENT,
        None if on_tab => HTCLIENT,
        None => HTCAPTION,
    }
}

/// Pede um WM_MOUSELEAVE (ou WM_NCMOUSELEAVE, se `nc`) quando o mouse sair dessa área.
unsafe fn track_leave(hwnd: HWND, nc: bool) {
    let flags = if nc { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE };
    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: hwnd, dwHoverTime: 0 };
    let _ = TrackMouseEvent(&mut tme);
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
            with_win(hwnd, |e| e.paint(hdc));
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            with_win(hwnd, |e| e.resized());
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: 640, y: 420 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            with_win(hwnd, |e| {
                e.s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
                e.r.set_scale(e.s);
                e.r.clear_images();
                e.resized();
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy();
            let _ = SetFocus(hwnd);
            SetCapture(hwnd);
            with_win(hwnd, |e| e.mouse_down(x, y));
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            let _ = ReleaseCapture();
            with_win(hwnd, |e| e.mouse_up(x, y));
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = xy();
            with_win(hwnd, |e| e.double_click(x, y));
        }
        WM_MBUTTONUP => {
            let (x, y) = xy();
            with_win(hwnd, |e| e.middle_click(x, y));
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            // o menu do Windows pode chamar a janela de volta: não segura o estado durante o menu
            let target = with_win(hwnd, |e| {
                let h = e.hit(x, y);
                match h {
                    Some(Hit::Row(i)) if !e.multi.contains(&i) => e.set_single(i),
                    Some(Hit::Row(i)) => e.sel = Some(i),
                    Some(Hit::Content) => e.clear_sel(),
                    _ => {}
                }
                e.invalidate();
                (e.path.clone(), e.selected_paths(), h)
            });
            let _ = UpdateWindow(hwnd);
            if let Some((Some(folder), sel, h)) = target {
                let items = match h {
                    Some(Hit::Row(_)) => sel,
                    Some(Hit::Content) => Vec::new(),
                    _ => return LRESULT(0),
                };
                let mut pt = POINT { x: x as i32, y: y as i32 };
                let _ = ClientToScreen(hwnd, &mut pt);
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let extras = with_win(hwnd, |e| e.menu_extras(&items)).unwrap_or_default();
                match shell::context_menu(hwnd, &folder, &items, pt, shift, &extras) {
                    shell::MenuResult::Custom(id) => {
                        with_win(hwnd, |e| e.menu_action(id, &folder, &items));
                    }
                    shell::MenuResult::Rename => {
                        with_win(hwnd, |e| e.begin_rename());
                    }
                    shell::MenuResult::Changed => {
                        SetTimer(hwnd, T_REFRESH, 300, None);
                    }
                    shell::MenuResult::Delete => {
                        with_win(hwnd, |e| e.delete_selected());
                    }
                    shell::MenuResult::Paste => {
                        with_win(hwnd, |e| e.paste());
                    }
                    shell::MenuResult::None => {}
                }
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            let left_down = wp.0 & 0x0001 != 0;
            let drag = if left_down { with_win(hwnd, |e| e.drag_check(x, y)).flatten() } else { None };
            if let Some((folder, items)) = drag {
                // fora do empréstimo: o Windows roda o laço do arrasto e chama a gente de volta
                let _ = ReleaseCapture();
                dnd::drag_out(hwnd, &folder, &items);
                SetTimer(hwnd, T_REFRESH, 400, None);
            } else {
                with_win(hwnd, |e| e.mouse_move(x, y));
                // sair da janela direto de um botão não deixa o realce aceso
                track_leave(hwnd, false);
            }
        }
        WM_MOUSELEAVE => {
            with_win(hwnd, |e| e.leave(false));
        }
        // o maximizar é área "não cliente" (Snap Layouts): realce e clique ficam por nossa conta
        WM_NCMOUSEMOVE => {
            let over_max = wp.0 as u32 == HTMAXBUTTON;
            with_win(hwnd, |e| e.nc_hover(over_max));
            track_leave(hwnd, true);
            // segue para o DefWindowProc: é ele que leva aos layouts de ajuste
        }
        WM_NCMOUSELEAVE => {
            // apertando o botão a captura é nossa e o WM_MOUSEMOVE cuida do realce
            if GetCapture() != hwnd {
                with_win(hwnd, |e| e.leave(true));
            }
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTMAXBUTTON => {
            // o DefWindowProc desenharia o botão antigo do Windows por cima e rodaria o próprio laço;
            // com a captura, o WM_LBUTTONUP chega mesmo soltando fora e o mouse_up decide
            with_win(hwnd, |e| e.press_max());
            SetCapture(hwnd);
            return LRESULT(0);
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            with_win(hwnd, |e| e.win_press = None);
        }
        WM_NCLBUTTONUP => {
            let pressed = with_win(hwnd, |e| e.win_press.take()).flatten();
            if wp.0 as u32 == HTMAXBUTTON {
                // só chega aqui sem a captura (perdida no meio do clique)
                if pressed == Some(Hit::WinMax) {
                    with_win(hwnd, |e| e.win_action(Hit::WinMax));
                }
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xffff) as u16 as i16;
            // a roda vem em coordenadas de tela
            let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut pt);
            with_win(hwnd, |e| e.wheel(d, pt.x as f32, pt.y as f32));
        }
        WM_XBUTTONUP => {
            let b = ((wp.0 >> 16) & 0xffff) as u16;
            with_win(hwnd, |e| if b == 1 { e.go_back() } else { e.go_fwd() });
            return LRESULT(1);
        }
        WM_CHAR => {
            with_win(hwnd, |e| e.char_in(wp.0 as u32));
        }
        WM_KEYDOWN => {
            if wp.0 as u16 == VK_F3.0 {
                split(hwnd);
                return LRESULT(0);
            }
            if with_win(hwnd, |e| e.key(wp.0 as u16, false)).unwrap_or(false) {
                return LRESULT(0);
            }
        }
        WM_SYSKEYDOWN => {
            if with_win(hwnd, |e| e.key(wp.0 as u16, true)).unwrap_or(false) {
                return LRESULT(0);
            }
        }
        WM_TIMER => {
            let _ = KillTimer(hwnd, wp.0);
            match wp.0 {
                T_REFRESH => {
                    with_win(hwnd, |e| e.refresh());
                }
                T_PREVIEW => {
                    with_win(hwnd, |e| e.update_preview(false));
                }
                T_THUMBS => {
                    with_win(hwnd, |e| e.invalidate());
                }
                T_UNDO => {
                    with_win(hwnd, |e| e.undo_tick());
                }
                // no meio de colar/desfazer (janela do Windows aberta): confere depois,
                // senão o resultado do soltar se perderia com a janela ocupada
                dnd::T_DROP if busy(hwnd) => {
                    SetTimer(hwnd, dnd::T_DROP, dnd::WATCH_MS, None);
                }
                dnd::T_DROP => match dnd::watch_tick(hwnd) {
                    dnd::Watch::Wait => {
                        SetTimer(hwnd, dnd::T_DROP, dnd::WATCH_MS, None);
                    }
                    dnd::Watch::Done(Some((o, dest))) => {
                        with_win(hwnd, |e| e.dropped(o, &dest));
                    }
                    dnd::Watch::Done(None) => {}
                },
                T_CACHES => {
                    SetTimer(hwnd, T_CACHES, CACHES_MS, None);
                    with_win(hwnd, |e| e.refresh_caches());
                }
                T_DEEP => {
                    let _ = KillTimer(hwnd, T_DEEP);
                    with_win(hwnd, |e| {
                        if e.edit == Some(Edit::Search) && e.deep.is_none() && e.search.trim().chars().count() >= 2 {
                            e.start_deep();
                        }
                    });
                }
                _ => {}
            }
        }
        WM_SEARCH => {
            let gen = wp.0 as u64;
            with_win(hwnd, |e| e.deep_arrived(gen));
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) != 0 {
                FRONT.with(|f| f.set(hwnd.0 as isize));
                // o Acesso rápido pode ter mudado em outro lugar (fixar no Explorer)
                with_win(hwnd, |e| {
                    e.load_quick_async();
                    e.refresh_caches();
                });
            }
        }
        WM_NCCALCSIZE if wp.0 != 0 => {
            // sem a barra de título do Windows: as abas ficam no lugar dela
            let params = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
            let top = params.rgrc[0].top;
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            params.rgrc[0].top = top;
            if IsZoomed(hwnd).as_bool() {
                // maximizada, a janela passa da tela pela espessura da borda
                params.rgrc[0].top += frame_thickness(hwnd);
            }
            return r;
        }
        WM_NCHITTEST => {
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            if r.0 as u32 != HTCLIENT {
                return r;
            }
            let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut pt);
            // maximizada não tem borda em cima: o topo da tela é dos botões e das abas
            let border = if IsZoomed(hwnd).as_bool() { 0 } else { frame_thickness(hwnd) };
            if pt.y < border {
                return LRESULT(HTTOP as isize);
            }
            if let Some(ht) = with_win(hwnd, |e| e.nc_hit(pt.x as f32, pt.y as f32, border as f32)) {
                return LRESULT(ht as isize);
            }
            return r;
        }
        WM_SORTMENU => {
            // fora do empréstimo: o menu roda o próprio laço de mensagens
            if let Some((key, desc, r)) = with_win(hwnd, |e| (e.sort, e.desc, e.sort_btn)) {
                let menu = CreatePopupMenu().unwrap_or_default();
                let keys = [(SortKey::Name, "Nome"), (SortKey::Modified, "Data de modificação"), (SortKey::Type, "Tipo"), (SortKey::Size, "Tamanho")];
                for (k, (sk, t)) in keys.iter().enumerate() {
                    let flags = if *sk == key { MF_STRING | MF_CHECKED } else { MF_STRING };
                    let _ = AppendMenuW(menu, flags, k + 1, &HSTRING::from(*t));
                }
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(menu, if !desc { MF_STRING | MF_CHECKED } else { MF_STRING }, 10, w!("Crescente"));
                let _ = AppendMenuW(menu, if desc { MF_STRING | MF_CHECKED } else { MF_STRING }, 11, w!("Decrescente"));
                let mut pt = POINT { x: r.x as i32, y: (r.y + r.h) as i32 + 4 };
                let _ = ClientToScreen(hwnd, &mut pt);
                let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_LEFTBUTTON).0, pt.x, pt.y, hwnd, None).0 as usize;
                let _ = DestroyMenu(menu);
                match cmd {
                    1..=4 => {
                        let k = keys[cmd - 1].0;
                        let d = matches!(k, SortKey::Modified | SortKey::Size);
                        with_win(hwnd, |e| e.sort_by(k, d));
                    }
                    10 | 11 => {
                        with_win(hwnd, |e| e.sort_by(e.sort, cmd == 11));
                    }
                    _ => {}
                }
            }
        }
        WM_SIZES => {
            with_win(hwnd, |e| e.invalidate());
        }
        WM_CACHES => {
            with_win(hwnd, |e| e.refresh_caches());
        }
        WM_QUICK => {
            let list = *Box::from_raw(lp.0 as *mut Vec<PathBuf>);
            with_win(hwnd, |e| e.quick_arrived(list));
            return LRESULT(0);
        }
        WM_DIRCHANGED => {
            let gen = wp.0 as u64;
            with_win(hwnd, |e| {
                if e.watch_gen == gen {
                    SetTimer(hwnd, T_REFRESH, 250, None);
                }
            });
        }
        WM_CLOSE => {
            // solta a prévia antes da janela sumir
            with_win(hwnd, |e| e.close_preview());
            let _ = RevokeDragDrop(hwnd);
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            // devolve memória (renderizador, ícones, prévia)
            let gone = EXPS.with(|x| x.try_borrow_mut().ok().and_then(|mut v| v.iter().position(|(h, _)| *h == hwnd.0 as isize).map(|i| v.remove(i))));
            drop(gone);
            dnd::forget(hwnd);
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
    fn rolagem_da_lateral() {
        let item = |usage: Option<f32>| Side::Item { label: String::new(), path: None, glyph: ' ', usage, tag: None };
        let v = vec![Side::Header("Favoritos"), item(None), item(None), Side::Header("Discos"), item(Some(0.5))];
        // 2 títulos (28) + 2 linhas (30) + disco (40) + margens (16)
        assert_eq!(side_content_h(&v, 1.0), 56.0 + 60.0 + 40.0 + 16.0);
        assert_eq!(side_content_h(&v, 2.0), 2.0 * 172.0);
        assert_eq!(side_content_h(&[], 1.0), 16.0);
        // cabe inteira: nunca rola
        assert_eq!(clamp_scroll(50.0, 172.0, 400.0), 0.0);
        // não cabe: vai de 0 até o que sobra
        assert_eq!(clamp_scroll(-10.0, 500.0, 300.0), 0.0);
        assert_eq!(clamp_scroll(120.0, 500.0, 300.0), 120.0);
        assert_eq!(clamp_scroll(f32::MAX, 500.0, 300.0), 200.0);
        // a janela cresceu: a rolagem antiga encolhe
        assert_eq!(clamp_scroll(200.0, 500.0, 450.0), 50.0);
    }

    #[test]
    fn recorte_dos_itens_da_lateral() {
        let area = Rect::new(0.0, 100.0, 200.0, 300.0);
        // dentro: igual
        assert_eq!(clip_rect(Rect::new(8.0, 120.0, 184.0, 28.0), area), Some(Rect::new(8.0, 120.0, 184.0, 28.0)));
        // metade acima da lateral: só a parte de baixo
        assert_eq!(clip_rect(Rect::new(8.0, 90.0, 184.0, 28.0), area), Some(Rect::new(8.0, 100.0, 184.0, 18.0)));
        // passou do fim: só a parte de cima
        assert_eq!(clip_rect(Rect::new(8.0, 390.0, 184.0, 28.0), area), Some(Rect::new(8.0, 390.0, 184.0, 10.0)));
        // toda fora
        assert_eq!(clip_rect(Rect::new(8.0, 40.0, 184.0, 28.0), area), None);
        assert_eq!(clip_rect(Rect::new(8.0, 400.0, 184.0, 28.0), area), None);
    }

    #[test]
    fn env() {
        std::env::set_var("ILHOTA_T", "C:\\x");
        assert_eq!(expand_env("%ILHOTA_T%\\y"), "C:\\x\\y");
    }

    #[test]
    fn so_arquivos_usa_a_listagem() {
        let e = |name: &str, is_dir: bool| Entry { name: name.into(), path: PathBuf::from("Z:/nao-existe").join(name), is_dir, size: 0, modified: 0, attrs: 0, ext: String::new(), cloud: Cloud::None };
        // os caminhos não existem: a resposta vem só de `is_dir`
        let all = vec![e("pasta", true), e("a.txt", false), e("b.txt", false)];
        let view = vec![2, 0, 1]; // ordem exibida: b.txt, pasta, a.txt
        let sel = |v: &[usize]| v.iter().copied().collect::<BTreeSet<usize>>();
        assert!(only_files(&sel(&[0, 2]), &view, &all));
        assert!(!only_files(&sel(&[0, 1]), &view, &all));
        assert!(!only_files(&sel(&[]), &view, &all));
        // índice fora da vista (lista mudou) é ignorado
        assert!(only_files(&sel(&[0, 9]), &view, &all));
    }

    #[test]
    fn botoes_da_janela_no_canto() {
        for s in [1.0, 1.5] {
            let b = caption_buttons(1000.0, s);
            assert_eq!(b.map(|(_, h)| h), [Hit::WinMin, Hit::WinMax, Hit::WinClose]);
            // encostados um no outro, o fechar termina na borda direita
            assert!((b[2].0.x + b[2].0.w - 1000.0).abs() < 0.01);
            assert!((b[0].0.x + b[0].0.w - b[1].0.x).abs() < 0.01);
            assert!((b[1].0.x + b[1].0.w - b[2].0.x).abs() < 0.01);
            assert_eq!(b[1].0.y, 0.0);
            assert!(b[1].0.h < TABS_H * s);
        }
    }

    #[test]
    fn hit_test_da_barra_de_titulo() {
        let (w, s) = (1000.0, 1.0);
        let max = caption_buttons(w, s)[1].0;
        let (mx, my) = (max.x + max.w / 2.0, max.y + max.h / 2.0);
        // maximizar: HTMAXBUTTON (Snap Layouts); a borda de cima continua redimensionando
        assert_eq!(caption_ht(mx, my, w, s, 8.0, false), HTMAXBUTTON);
        assert_eq!(caption_ht(mx, 3.0, w, s, 8.0, false), HTTOP);
        // maximizada (sem borda) o topo da tela também é o botão
        assert_eq!(caption_ht(mx, 0.0, w, s, 0.0, false), HTMAXBUTTON);
        // minimizar e fechar seguem na área do cliente
        let min = caption_buttons(w, s)[0].0;
        let close = caption_buttons(w, s)[2].0;
        assert_eq!(caption_ht(min.x + 1.0, my, w, s, 8.0, false), HTCLIENT);
        assert_eq!(caption_ht(close.x + close.w - 1.0, my, w, s, 8.0, false), HTCLIENT);
        // vazio da faixa das abas: arrasta; aba e "+" são cliente
        assert_eq!(caption_ht(500.0, 20.0, w, s, 8.0, false), HTCAPTION);
        assert_eq!(caption_ht(500.0, 20.0, w, s, 8.0, true), HTCLIENT);
        // embaixo dos botões (faixa de 4 px) ainda é barra de título
        assert_eq!(caption_ht(mx, max.h + 1.0, w, s, 8.0, false), HTCAPTION);
        // abaixo da faixa das abas: cliente
        assert_eq!(caption_ht(mx, TABS_H * s, w, s, 8.0, false), HTCLIENT);
        // escala 150%: o botão acompanha
        let max15 = caption_buttons(w, 1.5)[1].0;
        assert_eq!(caption_ht(max15.x + 2.0, 40.0, w, 1.5, 12.0, false), HTMAXBUTTON);
        assert_eq!(caption_ht(max.x - 1.0 - 46.0, my, w, s, 8.0, false), HTCAPTION);
    }
}
