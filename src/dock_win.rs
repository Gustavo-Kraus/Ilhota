//! Janela da dock no Windows: apps fixados e abertos, lupa no hover, cliques
//! (abrir, trazer para frente, minimizar, alternar janelas), menu do botão
//! direito, reservar o espaço embaixo (como a barra de tarefas) e esconder
//! sozinha / em tela cheia. Também: miniaturas das janelas, pilhas de pastas,
//! arrastar para reordenar, soltar arquivos num app, desfoque acrílico atrás,
//! capa da música girando, selos de notificação, barras de progresso e Win+1…9.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::core::{implement, s, w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Ole::{IDropTarget, IDropTarget_Impl, RegisterDragDrop, RevokeDragDrop, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, GetAsyncKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, KEYEVENTF_KEYUP, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON, VK_MENU, VK_RBUTTON};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::config::Config;
use crate::dock::{self, Kind, Metrics, ViewItem};
use crate::launcher::fold;
use crate::render::{Align, Color, Rect, Renderer};

/// Para a janela principal: wp 1 = abrir o lançador, 2 = configurações da dock,
/// 3 = a dock salvou os fixados (recarregue `dock_apps`).
pub const WM_DOCK: u32 = WM_APP + 77;
const WM_APPBAR: u32 = WM_APP + 1;
const WM_MOUSELEAVE: u32 = 0x02A3;
/// A lixeira mudou (olhe de novo).
const WM_TRASH: u32 = WM_APP + 2;

const T_ANIM: usize = 1;
const T_REFRESH: usize = 2;
const T_EDGE: usize = 3;
/// Logo depois de uma janela abrir/fechar/ganhar foco (junta várias).
const T_SOON: usize = 4;
/// Mouse parado em cima de um app: mostra as miniaturas.
const T_PEEK: usize = 5;
/// Capa girando / barra sem total andando.
const T_SPIN: usize = 6;
/// Animação "gênio" abrindo/minimizando.
const T_GENIE: usize = 7;
/// Mouse parado numa miniatura: mostra só aquela janela (prévia ao vivo).
const T_LIVE: usize = 8;
/// Animação de abrir/fechar a bandeja.
const T_FADE: usize = 9;
/// Arrastando parado em cima de um ícone: acende o alvo da pasta.
const T_MERGE: usize = 10;
/// A lista inteira de janelas é relida a cada tantos tiques de 1 s: abrir, fechar, foco e
/// título já chegam na hora pelo gancho do shell (T_SOON); isto só pega o que escapar.
const WINDOWS_EVERY: u64 = 3;
/// Em tela cheia, a cada tantos tiques confere se a barra do Windows continua escondida.
const FS_TASKBAR_EVERY: u64 = 5;
/// Quanto tempo lembra como um fixado se resolve (atalho, pasta nova de versão).
const PIN_TTL_SECS: u64 = 30;
const FADE_IN_MS: f32 = 170.0;
const FADE_OUT_MS: f32 = 130.0;
const SLIDE_MS: f32 = 150.0;

/// Arrastando um arquivo para fora da pilha (o painel não fecha no meio).
static DRAG_OUT: AtomicBool = AtomicBool::new(false);

/// Lixeira do Windows (para o ícone e para abrir).
const RECYCLE: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";

/// Roda do mouse em cima de um app: o app (a janela principal muda o volume dele).
pub static WHEEL_APP: Mutex<String> = Mutex::new(String::new());
/// Mostrando a barra do Windows de volta por um tempo (bandeja).
static TRAY_PEEK: Mutex<Option<Instant>> = Mutex::new(None);

/// Win+1…9 ligado (lido pelo gancho de teclado da janela principal).
pub static HOTKEYS: AtomicBool = AtomicBool::new(false);
static SHELL_MSG: AtomicU32 = AtomicU32::new(0);

struct App {
    /// Caminho em minúsculas (ou "uwp:título").
    key: String,
    /// O que abrir (exe, atalho ou pasta); vazio = não dá para abrir de novo.
    path: String,
    name: String,
    pinned: bool,
    /// Pasta fixada: abre a pilha de arquivos recentes.
    folder: bool,
    wins: Vec<HWND>,
    launched: Option<Instant>,
    /// Pediu atenção (janela piscando, download pronto): pula algumas vezes.
    attention: Option<Instant>,
    focused: bool,
    /// Tamanho da lupa (anima até o alvo).
    cur: f32,
    /// 0..1 entrando; com `leaving`, encolhe até sumir.
    appear: f32,
    leaving: bool,
    /// Grupo: o que abre junto (caminhos ou nomes de apps).
    group: Vec<String>,
    /// Pilha: o arquivo mais novo da pasta.
    newest: Option<PathBuf>,
    /// Número no título da janela ("(3) WhatsApp").
    title_badge: u32,
    /// Alguma janela não responde.
    hung: bool,
    /// CPU (0..1 da máquina) e memória (MB).
    cpu: f32,
    ram: u32,
    /// O .exe de verdade (minúsculas), para CPU e nomes; vazio = não sei.
    exe: String,
}

impl App {
    /// Pasta de apps (como no celular): o clique mostra os apps dela.
    fn appfolder(&self) -> bool {
        self.path.starts_with('@')
    }

    fn new(key: String, path: String, name: String, pinned: bool) -> App {
        let folder = pinned && Path::new(&path).is_dir();
        App { key, path, name, pinned, folder, wins: Vec::new(), launched: None, attention: None, focused: false, cur: 1.0, appear: 1.0, leaving: false, group: Vec::new(), newest: None, title_badge: 0, hung: false, cpu: 0.0, ram: 0, exe: String::new() }
    }

    /// Parte do nome para casar com avisos e mídia ("spotify", "chrome").
    fn stem(&self) -> String {
        if !self.exe.is_empty() {
            return Path::new(&self.exe).file_stem().map(|s| fold(&s.to_string_lossy())).unwrap_or_default();
        }
        if let Some(f) = self.key.strip_prefix("appx:") {
            // "spotifyab.spotifymusic_zpdn..." → "spotifymusic"
            let name = f.split('_').next().unwrap_or(f);
            return fold(name.rsplit('.').next().unwrap_or(name));
        }
        match self.key.strip_prefix("uwp:") {
            Some(t) => fold(t),
            None => Path::new(&self.key).file_stem().map(|s| fold(&s.to_string_lossy())).unwrap_or_default(),
        }
    }

    /// Espaçador (posto pelo usuário entre os fixados).
    fn spacer(&self) -> bool {
        self.path == "-"
    }

    /// Peso para o anel: 0 = normal.
    fn load(&self) -> f32 {
        let ram = self.ram as f32 / 8192.0;
        if self.cpu >= 0.25 || self.ram >= 3072 { self.cpu.max(ram).min(1.0) } else { 0.0 }
    }

    fn media_playing(&self, m: Option<&Media>) -> bool {
        m.is_some_and(|m| m.playing && self.matches(&m.app))
    }

    /// `hint` (nome do app de um aviso, da mídia...) é deste app?
    fn matches(&self, hint: &str) -> bool {
        app_matches(&self.stem(), &fold(&self.name), &fold(hint))
    }
}

/// Casa um nome solto ("Spotify.exe", "WhatsApp", "Google Chrome") com o app.
fn app_matches(stem: &str, name: &str, hint: &str) -> bool {
    if hint.trim().is_empty() {
        return false;
    }
    (stem.len() >= 3 && hint.contains(stem)) || (name.len() >= 3 && (hint.contains(name) || name.contains(hint)))
}

/// O que a ilha manda: notificações por app e barras de progresso.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// (nome do app da notificação, quantas)
    pub badges: Vec<(String, u32)>,
    /// (quem mostra — chave do app ou nome do exe, em ordem de preferência —, fração; `None` = sem total)
    pub progress: Vec<(Vec<String>, Option<f32>)>,
    /// Apps usando câmera / microfone agora.
    pub cam: Vec<String>,
    pub mic: Vec<String>,
}

/// "(3) WhatsApp", "[12] Caixa de entrada" → o número.
pub fn title_count(t: &str) -> u32 {
    let t = t.trim_start();
    let close = match t.chars().next() {
        Some('(') => ')',
        Some('[') => ']',
        _ => return 0,
    };
    let Some(end) = t[1..].find(close) else { return 0 };
    let inner = t[1..1 + end].trim().trim_end_matches('+');
    if inner.is_empty() || inner.len() > 4 || !inner.chars().all(|c| c.is_ascii_digit()) {
        return 0;
    }
    inner.parse().unwrap_or(0)
}

#[derive(Clone)]
struct Media {
    app: String,
    title: String,
    art: Option<Arc<Vec<u8>>>,
    art_id: u64,
    playing: bool,
}

/// Grupos da config: "Trabalho = code, chrome; Jogos = steam, discord".
pub fn groups(s: &str) -> Vec<(String, Vec<String>)> {
    s.split([';', '\n'])
        .filter_map(|g| {
            let (name, list) = g.split_once('=')?;
            let name = name.trim();
            let items: Vec<String> = list.split([',', '|']).map(|x| x.trim().trim_matches('"').to_string()).filter(|x| !x.is_empty()).collect();
            (!name.is_empty() && !items.is_empty()).then(|| (name.to_string(), items))
        })
        .collect()
}

/// Um evento da agenda para o calendário do relógio.
#[derive(Clone, Debug, PartialEq)]
pub struct Agenda {
    pub title: String,
    /// "hoje 15:00", "amanhã 9:00".
    pub when: String,
    pub link: String,
}

const WEEKDAYS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
const MONTHS: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];
const MONTHS_LONG: [&str; 12] = ["Janeiro", "Fevereiro", "Março", "Abril", "Maio", "Junho", "Julho", "Agosto", "Setembro", "Outubro", "Novembro", "Dezembro"];

/// Texto do relógio: "18:42\nqui, 4 dez" (com bateria: "4 dez · 87%").
pub fn clock_text(h: u16, mi: u16, wd: u16, day: u16, month: u16, battery: Option<u8>) -> String {
    let mon = MONTHS[(month.clamp(1, 12) - 1) as usize];
    match battery {
        Some(b) => format!("{h}:{mi:02}\n{day} {mon} · {b}%"),
        None => format!("{h}:{mi:02}\n{}, {day} {mon}", WEEKDAYS[(wd % 7) as usize]),
    }
}

/// Dias do mês e em que dia da semana ele começa (0 = domingo).
pub fn month_grid(year: i32, month: u32) -> (u32, u32) {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if leap => 29,
        _ => 28,
    };
    // Zeller (Sakamoto)
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let wd = (y + y / 4 - y / 100 + y / 400 + T[(month as usize - 1) % 12] + 1).rem_euclid(7);
    (days, wd as u32)
}

/// Animação "gênio": o retângulo da janela escorre para dentro/fora do ícone.
struct Genie {
    hwnd: HWND,
    r: Renderer,
    /// Ícone e janela (tela), e a área da janela da animação.
    icon: RECT,
    win: RECT,
    area: RECT,
    start: Instant,
    /// `true` = minimizando (janela → ícone).
    shrink: bool,
    col: Color,
}

struct Drag {
    ai: usize,
    start: (f32, f32),
    active: bool,
    out: bool,
    changed: bool,
    /// Parado em cima de outro ícone: (chave do alvo, desde quando) — soltar ali faz uma pasta.
    merge: Option<(String, Instant)>,
}

const MERGE_MS: u128 = 350;

enum Mode {
    /// Miniaturas das janelas do app.
    Peek { key: String, wins: Vec<(HWND, String, bool)>, thumbs: Vec<isize> },
    /// Arquivos recentes de uma pasta fixada.
    Stack { key: String, dir: PathBuf, name: String, files: Vec<(PathBuf, String)> },
    /// Apps em segundo plano (os da setinha da bandeja): (nome, exe).
    Tray { apps: Vec<(String, String)>, outs: Vec<crate::audio::Output>, ins: Vec<crate::audio::Output> },
    /// Pasta de apps: (nome, caminho, janela aberta).
    Apps { key: String, name: String, items: Vec<(String, String, Option<HWND>)> },
    /// Calendário do relógio: mês e os próximos eventos.
    Calendar { year: i32, month: u32, today: u32, events: Vec<Agenda> },
}

struct Panel {
    hwnd: HWND,
    r: Renderer,
    size: (i32, i32),
    pos: (i32, i32),
    mode: Option<Mode>,
    hover: Option<usize>,
    cells: Vec<Rect>,
    closes: Vec<Rect>,
    footer: Option<Rect>,
    away: Option<Instant>,
    /// Animação em curso: (início, qual).
    fade: Option<(Instant, Anim)>,
    /// Miniaturas do painel que está apagando (soltas no fim).
    dying: Vec<isize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Anim {
    In,
    Out,
    /// Desliza de outro ícone: começa `dx` px deslocado.
    Slide(i32),
}

struct Dock {
    hwnd: HWND,
    main: HWND,
    r: Renderer,
    cfg: Config,
    scale: f32,
    apps: Vec<App>,
    /// Lupa do botão da Ilhota e do explorador.
    start_cur: f32,
    files_cur: f32,
    files_open: bool,
    mouse: Option<(f32, f32)>,
    pressed: Option<usize>,
    rects: Vec<Rect>,
    bar: Rect,
    size: (i32, i32),
    pos: (i32, i32),
    last: Instant,
    born: Instant,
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
    /// Já montou a primeira vez (depois disso, apps novos entram animando).
    ready: bool,
    /// A lista de fixados mudou por fora: segue a ordem da config.
    reorder: bool,
    drag: Option<Drag>,
    /// Arquivo arrastado em cima: (posição, desde quando, já trouxe o app para frente).
    file_over: Option<(usize, Instant, bool)>,
    status: Status,
    media: Option<Media>,
    music_col: Option<Color>,
    spin: f32,
    spin_last: Instant,
    spinning: bool,
    hover_slot: Option<usize>,
    panel: Option<Panel>,
    blur: HWND,
    blur_rect: (i32, i32, i32, i32),
    /// Desfoque pelo Windows.UI.Composition (corta com cantos redondos de verdade).
    glass: Option<Glass>,
    /// Lixeira: cheia, lupa, quando olhou.
    trash_full: bool,
    trash_cur: f32,
    trash_seen: Option<Instant>,
    clock: String,
    agenda: Vec<Agenda>,
    /// Mini player aberto em cima desta posição.
    player_slot: Option<usize>,
    /// Encolhe tudo para caber na tela (1 = tamanho normal).
    fit: f32,
    genie: Option<Genie>,
    /// Timer/foco no relógio: (tempo, o quê, fração).
    timer: Option<(String, String, Option<f32>)>,
    /// Prévia ao vivo ligada nesta janela.
    live: Option<HWND>,
    /// Amostra de CPU: tempo por processo e quando.
    cpu_prev: std::collections::HashMap<u32, u64>,
    load_at: Option<Instant>,
    stack_at: Option<Instant>,
    /// Clicou num arquivo da pilha (para arrastar): índice e ponto.
    panel_press: Option<(usize, f32, f32)>,
    /// Tiques de 1 s (decide o que roda em cada um).
    ticks: u64,
    /// Fixado da config → (quando, forma guardada, destino do atalho). Evita ler o disco a cada tique.
    pin_cache: std::collections::HashMap<String, (Instant, String, String)>,
}

/// O que o tique de 1 s faz agora.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickPlan {
    /// Confere se a barra do Windows escondida voltou sozinha.
    pub taskbar: bool,
    /// Relógio, lixeira, CPU/RAM, pilhas, capa girando, pintar.
    pub work: bool,
    /// Relê a lista de janelas abertas.
    pub windows: bool,
}

/// Plano do tique `n`. Em tela cheia a dock está escondida: quase nada roda (só a olhada na
/// barra, de vez em quando). `back` = acabou de sair da tela cheia: faz tudo de uma vez.
pub fn tick_plan(n: u64, fullscreen: bool, back: bool) -> TickPlan {
    if fullscreen {
        return TickPlan { taskbar: n % FS_TASKBAR_EVERY == 0, work: false, windows: false };
    }
    TickPlan { taskbar: true, work: true, windows: back || n % WINDOWS_EVERY == 0 }
}

/// A janela da frente cobre o monitor inteiro? (jogo, vídeo em tela cheia)
pub fn covers_monitor(win: &RECT, mon: &RECT) -> bool {
    mon.right > mon.left && win.left <= mon.left && win.top <= mon.top && win.right >= mon.right && win.bottom >= mon.bottom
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

// ---------- barra de tarefas do Windows ----------

static TASKBAR_HIDDEN: AtomicBool = AtomicBool::new(false);

/// Onde fica o estado da barra de antes (para devolver igual, até depois de um travamento).
fn taskbar_file() -> PathBuf {
    crate::config::dir().join("barra-do-windows.txt")
}

/// A barra principal e as dos outros monitores.
fn taskbars() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(h, &mut buf) as usize;
        let c = String::from_utf16_lossy(&buf[..n]);
        if c == "Shell_TrayWnd" || c == "Shell_SecondaryTrayWnd" {
            (*(lp.0 as *mut Vec<HWND>)).push(h);
        }
        BOOL(1)
    }
    let mut v: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// Esconde (`true`) ou devolve a barra de tarefas. Escondida: fica em
/// "ocultar automaticamente" (não reserva espaço) e a janela some.
fn set_taskbar(hide: bool) {
    let bars = taskbars();
    let Some(main_bar) = bars.first().copied() else { return };
    unsafe {
        let mut abd = APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: main_bar, ..Default::default() };
        if hide {
            if !TASKBAR_HIDDEN.swap(true, Ordering::Relaxed) {
                let file = taskbar_file();
                if !file.exists() {
                    let prev = SHAppBarMessage(ABM_GETSTATE, &mut abd) as u32;
                    let _ = std::fs::write(&file, prev.to_string());
                }
                abd.lParam = LPARAM(ABS_AUTOHIDE as isize);
                SHAppBarMessage(ABM_SETSTATE, &mut abd);
                crate::log("dock: barra de tarefas do Windows escondida");
            }
            for b in &bars {
                if IsWindowVisible(*b).as_bool() {
                    let _ = ShowWindow(*b, SW_HIDE);
                }
            }
        } else {
            let file = taskbar_file();
            if !TASKBAR_HIDDEN.swap(false, Ordering::Relaxed) && !file.exists() {
                return;
            }
            let prev = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(ABS_ALWAYSONTOP);
            abd.lParam = LPARAM(prev as isize);
            SHAppBarMessage(ABM_SETSTATE, &mut abd);
            for b in &bars {
                let _ = ShowWindow(*b, SW_SHOWNA);
            }
            let _ = std::fs::remove_file(&file);
            crate::log("dock: barra de tarefas do Windows de volta");
        }
    }
}

/// Liga, desliga ou atualiza a dock com a config nova.
pub fn configure(main: HWND, cfg: &Config) {
    HOTKEYS.store(cfg.dock && cfg.dock_hotkeys, Ordering::Relaxed);
    set_taskbar(cfg.dock && cfg.dock_hide_taskbar);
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
        if d.cfg.dock_apps != cfg.dock_apps {
            d.reorder = true;
        }
        d.cfg = cfg.clone();
        d.tried.clear();
        d.pin_cache.clear();
        d.blur_rect = (0, 0, 0, 0);
        d.refresh();
        d.place();
        d.update_spin();
        d.paint();
    });
}

/// Tira a dock (e devolve o espaço reservado).
pub fn shutdown() {
    set_taskbar(false);
    let d = DOCK.with(|d| d.borrow_mut().take());
    if let Some(mut d) = d {
        unsafe {
            if d.appbar {
                let mut abd = appbar_data(d.hwnd);
                SHAppBarMessage(ABM_REMOVE, &mut abd);
            }
            let _ = RevokeDragDrop(d.hwnd);
            let _ = DeregisterShellHookWindow(d.hwnd);
            if let Some(p) = d.panel.take() {
                if let Some(Mode::Peek { thumbs, .. }) = &p.mode {
                    for t in thumbs.iter().filter(|t| **t != 0) {
                        let _ = DwmUnregisterThumbnail(*t);
                    }
                }
                let _ = DestroyWindow(p.hwnd);
            }
            if !d.blur.is_invalid() {
                let _ = DestroyWindow(d.blur);
            }
            if let Some(g) = d.genie.take() {
                let _ = DestroyWindow(g.hwnd);
            }
            let _ = DestroyWindow(d.hwnd);
        }
    }
}

fn create(main: HWND, cfg: &Config) -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let arrow = LoadCursorW(None, IDC_ARROW)?;
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: hinst, lpszClassName: w!("IlhotaDock"), hCursor: arrow, ..Default::default() };
        RegisterClassW(&wc);
        let wc = WNDCLASSW { lpfnWndProc: Some(panel_proc), hInstance: hinst, lpszClassName: w!("IlhotaDockPanel"), hCursor: arrow, ..Default::default() };
        RegisterClassW(&wc);
        let wc = WNDCLASSW { lpfnWndProc: Some(blur_proc), hInstance: hinst, lpszClassName: w!("IlhotaDockBlur"), ..Default::default() };
        RegisterClassW(&wc);
        let wc = WNDCLASSW { lpfnWndProc: Some(genie_proc), hInstance: hinst, lpszClassName: w!("IlhotaDockGenie"), ..Default::default() };
        RegisterClassW(&wc);
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(ex, w!("IlhotaDock"), w!("Ilhota Dock"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None)?;
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let r = Renderer::new(10, 10, scale, &cfg.font_family)?;
        let blur = make_blur(hinst).unwrap_or_default();
        let d = Dock {
            hwnd,
            main,
            r,
            cfg: cfg.clone(),
            scale,
            apps: Vec::new(),
            start_cur: 1.0,
            files_cur: 1.0,
            files_open: false,
            mouse: None,
            pressed: None,
            rects: Vec::new(),
            bar: Rect::new(0.0, 0.0, 0.0, 0.0),
            size: (0, 0),
            pos: (0, 0),
            last: Instant::now(),
            born: Instant::now(),
            anim: false,
            appbar: false,
            fullscreen: false,
            drop: 0.0,
            reveal: false,
            left_at: None,
            tried: HashSet::new(),
            floor: 0,
            mon: RECT::default(),
            ready: false,
            reorder: true,
            drag: None,
            file_over: None,
            status: Status::default(),
            media: None,
            music_col: None,
            spin: 0.0,
            spin_last: Instant::now(),
            spinning: false,
            hover_slot: None,
            panel: None,
            blur,
            blur_rect: (0, 0, 0, 0),
            glass: (!blur.is_invalid()).then(|| Glass::new(blur)).flatten(),
            trash_full: false,
            trash_cur: 1.0,
            trash_seen: None,
            clock: String::new(),
            agenda: Vec::new(),
            player_slot: None,
            fit: 1.0,
            genie: None,
            timer: None,
            live: None,
            cpu_prev: std::collections::HashMap::new(),
            load_at: None,
            stack_at: None,
            panel_press: None,
            ticks: 0,
            pin_cache: std::collections::HashMap::new(),
        };
        DOCK.with(|x| *x.borrow_mut() = Some(d));
        with(|d| {
            d.tick_clock();
            d.check_trash();
            d.refresh();
            d.ready = true;
            d.drop = if d.autohide() { d.hidden_drop() } else { 0.0 };
            d.place();
            d.paint();
        });
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, T_REFRESH, 1000, None);
        SetTimer(hwnd, T_EDGE, 120, None);
        // janelas abrindo/fechando/piscando: avisa na hora
        SHELL_MSG.store(RegisterWindowMessageW(w!("SHELLHOOK")), Ordering::Relaxed);
        let _ = RegisterShellHookWindow(hwnd);
        // soltar arquivos em cima de um app abre com ele
        let target: IDropTarget = DropT { ok: Cell::new(false) }.into();
        let _ = RegisterDragDrop(hwnd, &target);
        // abriu com um jogo em tela cheia na frente: já começa escondida
        with(|d| d.update_fullscreen());
    }
    Ok(())
}

fn appbar_data(hwnd: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: hwnd, uCallbackMessage: WM_APPBAR, uEdge: ABE_BOTTOM, ..Default::default() }
}

fn norm(p: &str) -> String {
    p.trim().trim_matches('"').replace('/', "\\").to_lowercase()
}

/// App da Microsoft Store: a família do pacote ("Claude_pzs8sxrjxfjjc"), igual em
/// todas as versões. Aceita o caminho do exe (com a pasta da versão) ou
/// "shell:AppsFolder\Família!Id".
pub fn appx_family(p: &str) -> Option<String> {
    let p = p.trim().trim_matches('"').replace('/', "\\");
    // minúsculas só no ASCII: o to_lowercase muda o tamanho de algumas letras ("İ", o "K" do
    // Kelvin), e o índice achado em `low` cortaria `p` fora do lugar (ou no meio de uma letra: pânico)
    let low = p.to_ascii_lowercase();
    if let Some(rest) = low.strip_prefix("shell:appsfolder\\") {
        let fam = &p[p.len() - rest.len()..];
        return fam.split('!').next().filter(|f| f.contains('_')).map(|f| f.to_string());
    }
    let i = low.find("\\windowsapps\\")? + "\\windowsapps\\".len();
    let dir = p[i..].split('\\').next()?;
    // "Claude_18.35363.2.0_x64__pzs8sxrjxfjjc" → nome + editor
    let (left, publisher) = dir.split_once("__")?;
    let name = left.split('_').next()?;
    (!name.is_empty() && !publisher.is_empty()).then(|| format!("{name}_{publisher}"))
}

/// Chave para casar fixado com janela aberta (a mesma para qualquer versão).
fn app_key(p: &str) -> String {
    match appx_family(p) {
        Some(f) => format!("appx:{}", f.to_lowercase()),
        None => norm(p),
    }
}

/// Id do app no manifesto do pacote (o `<Application>` cujo exe é este).
pub fn manifest_app_id(manifest: &str, rel_exe: &str) -> Option<String> {
    let rel = rel_exe.replace('/', "\\").to_lowercase();
    let mut first = None;
    for part in manifest.split("<Application ").skip(1) {
        let tag = part.split('>').next().unwrap_or("");
        let attr = |name: &str| {
            let k = format!("{name}=\"");
            let i = tag.find(&k)? + k.len();
            Some(tag[i..].split('"').next()?.to_string())
        };
        let Some(id) = attr("Id") else { continue };
        if attr("Executable").is_some_and(|e| e.replace('/', "\\").to_lowercase() == rel) {
            return Some(id);
        }
        first.get_or_insert(id);
    }
    first
}

/// Exe dentro de WindowsApps → "shell:AppsFolder\Família!Id" (não quebra quando atualiza).
fn appx_shell_path(exe: &str) -> Option<String> {
    let fam = appx_family(exe)?;
    if exe.to_lowercase().starts_with("shell:") {
        return None;
    }
    let low = exe.to_ascii_lowercase(); // mesmo tamanho de `exe`: o índice serve nos dois
    let i = low.find("\\windowsapps\\")? + "\\windowsapps\\".len();
    let dir_len = exe[i..].find('\\')?;
    let pkg = &exe[..i + dir_len];
    let rel = &exe[i + dir_len + 1..];
    let manifest = std::fs::read_to_string(Path::new(pkg).join("AppxManifest.xml")).ok()?;
    let id = manifest_app_id(&manifest, rel)?;
    Some(format!("shell:AppsFolder\\{fam}!{id}"))
}

/// Como guardar um fixado: apps da loja pelo id do pacote, o resto como está.
/// Pasta de apps na lista de fixados: "@Nome>app1>app2".
fn folder_parse(p: &str) -> Option<(String, Vec<String>)> {
    let rest = p.strip_prefix('@')?;
    let mut it = rest.split('>');
    let name = it.next()?.trim().to_string();
    let items: Vec<String> = it.map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
    (!name.is_empty()).then_some((name, items))
}

fn folder_pin(name: &str, items: &[String]) -> String {
    let mut s = format!("@{}", name.replace(['>', '|', '@'], " "));
    for i in items {
        s.push('>');
        s.push_str(i);
    }
    s
}

fn pin_form(p: &str) -> String {
    if p.starts_with('@') {
        return p.to_string();
    }
    appx_shell_path(p).unwrap_or_else(|| p.to_string())
}

/// Exe que sumiu (o app atualizou e mudou de pasta, ex. "Discord\app-1.0.9187"):
/// procura a pasta irmã mais nova com o mesmo arquivo.
fn repair_path(p: &str) -> Option<String> {
    let path = Path::new(p);
    if path.exists() || p.to_lowercase().starts_with("shell:") {
        return None;
    }
    let file = path.file_name()?;
    let dir = path.parent()?;
    let root = dir.parent()?;
    let dname = dir.file_name()?.to_string_lossy().to_lowercase();
    let prefix: String = dname.chars().take_while(|c| !c.is_ascii_digit()).collect();
    if prefix.is_empty() || prefix.len() == dname.len() {
        return None;
    }
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for e in std::fs::read_dir(root).ok()?.flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        let cand = e.path().join(file);
        if n.starts_with(&prefix) && cand.is_file() {
            let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|b| t > b.0) {
                best = Some((t, cand));
            }
        }
    }
    best.map(|b| b.1.display().to_string())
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

/// Nome que o Explorer mostra ("Documentos" para C:\Users\x\Documents).
fn display_name(path: &str) -> Option<String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let p = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

/// Nome bonito do programa ("Google Chrome"), da descrição do exe.
fn app_name(path: &str) -> String {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let stem = Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if path.to_lowercase().starts_with("shell:") {
        return display_name(path).unwrap_or_else(|| appx_family(path).map(|f| f.split('_').next().unwrap_or("").rsplit('.').next().unwrap_or("").to_string()).unwrap_or(stem));
    }
    if Path::new(path).is_dir() {
        return display_name(path).unwrap_or(stem);
    }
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

/// Miniatura (foto, vídeo, PDF) se o Windows já tem pronta; senão o ícone.
fn file_image(path: &str, px: i32) -> Option<HBITMAP> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let sz = SIZE { cx: px, cy: px };
        item.GetImage(sz, SIIGBF_BIGGERSIZEOK | SIIGBF_INCACHEONLY).or_else(|_| item.GetImage(sz, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)).ok()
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

fn window_title(h: HWND) -> String {
    let mut t = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut t) } as usize;
    String::from_utf16_lossy(&t[..n])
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

fn launch_args(path: &str, args: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path), &HSTRING::from(args), None, SW_SHOWNORMAL);
    }
}

/// Aperta Win+`key` (Win+A, Win+N, Win+B).
fn win_key(key: u8) {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_LWIN;
    unsafe {
        keybd_event(VK_LWIN.0 as u8, 0, Default::default(), 0);
        keybd_event(key, 0, Default::default(), 0);
        keybd_event(key, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_LWIN.0 as u8, 0, KEYEVENTF_KEYUP, 0);
    }
}

/// A Lixeira tem alguma coisa?
fn trash_has_items() -> bool {
    unsafe {
        let mut q = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        SHQueryRecycleBinW(PCWSTR::null(), &mut q).is_ok() && q.i64NumItems > 0
    }
}

/// Ícone da lixeira vazia/cheia no tamanho `px`.
fn trash_icon(full: bool, px: i32) -> Option<HICON> {
    unsafe {
        let mut info = SHSTOCKICONINFO { cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
        SHGetStockIconInfo(if full { SIID_RECYCLERFULL } else { SIID_RECYCLER }, SHGSI_ICONLOCATION, &mut info).ok()?;
        let n = info.szPath.iter().position(|c| *c == 0).unwrap_or(0);
        let path = String::from_utf16_lossy(&info.szPath[..n]);
        let mut big = HICON::default();
        let size = (px as u32 & 0xffff) | (16u32 << 16);
        SHDefExtractIconW(&HSTRING::from(path), info.iIcon, 0, Some(&mut big), None, size).ok().ok()?;
        (!big.is_invalid()).then_some(big)
    }
}

/// Manda os arquivos para a Lixeira (com desfazer; o Windows avisa se não der).
fn to_trash(files: Vec<PathBuf>, hwnd: isize) {
    std::thread::spawn(move || {
        let mut from: Vec<u16> = Vec::new();
        for f in &files {
            from.extend(f.display().to_string().encode_utf16());
            from.push(0);
        }
        from.push(0);
        let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(from.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING).0 as u16, ..Default::default() };
        unsafe {
            let r = SHFileOperationW(&mut op);
            if r != 0 {
                crate::log(&format!("dock: lixeira falhou ({r})"));
            }
        }
        unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_TRASH, WPARAM(0), LPARAM(0));
        }
    });
}

/// Abre os arquivos com o programa (`"a.txt" "b.png"`).
fn open_with(app: &str, files: &[PathBuf]) {
    let args = files.iter().map(|f| format!("\"{}\"", f.display())).collect::<Vec<_>>().join(" ");
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(app), &HSTRING::from(args), None, SW_SHOWNORMAL);
    }
}

/// Copia os arquivos para a pasta (nunca sobrescreve).
fn copy_into(dir: &Path, files: &[PathBuf]) {
    for f in files.iter().filter(|f| f.is_file()) {
        let Some(name) = f.file_name() else { continue };
        let dest = dir.join(name);
        if !dest.exists() && f.parent() != Some(dir) {
            if let Err(e) = std::fs::copy(f, &dest) {
                crate::log(&format!("dock: não copiei {}: {e}", f.display()));
            }
        }
    }
}

/// Arquivos mais recentes da pasta (para a pilha).
fn recent_files(dir: &Path, n: usize) -> Vec<(PathBuf, String)> {
    const TEMP: &[&str] = &["crdownload", "part", "partial", "download", "opdownload", "tmp"];
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with('.') || name.starts_with('~') || name == "desktop.ini" || name == "thumbs.db" {
                return None;
            }
            let ext = Path::new(&name).extension().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            if TEMP.contains(&ext.as_str()) {
                return None;
            }
            let md = e.metadata().ok()?;
            let t = md.modified().or_else(|_| md.created()).ok()?;
            Some((t, e.path()))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(n).map(|(_, p)| (p.clone(), p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())).collect()
}

// ---------- desfoque acrílico atrás da dock ----------

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    color: u32,
    anim: u32,
}

#[repr(C)]
struct CompositionData {
    attrib: u32,
    data: *mut core::ffi::c_void,
    size: usize,
}

/// Liga o acrílico (desfoque + ruído) na janela, com a cor `abgr` por cima.
fn set_accent(h: HWND, abgr: u32) -> bool {
    unsafe {
        let Ok(user) = GetModuleHandleW(w!("user32.dll")) else { return false };
        let Some(f) = GetProcAddress(user, s!("SetWindowCompositionAttribute")) else { return false };
        let f: unsafe extern "system" fn(HWND, *mut CompositionData) -> BOOL = std::mem::transmute(f);
        // 3 = desfoque atrás (respeita o recorte arredondado; o acrílico, 4, pinta o retângulo todo)
        let mut acc = AccentPolicy { state: 3, flags: 0, color: abgr, anim: 0 };
        let mut data = CompositionData { attrib: 19, data: &mut acc as *mut _ as *mut _, size: std::mem::size_of::<AccentPolicy>() };
        f(h, &mut data).as_bool()
    }
}

/// Vidro da dock: o fundo desfocado do Windows (HostBackdropBrush) num visual
/// recortado por um retângulo de cantos redondos.
struct Glass {
    _queue: windows::System::DispatcherQueueController,
    _target: windows::UI::Composition::Desktop::DesktopWindowTarget,
    _visual: windows::UI::Composition::SpriteVisual,
    geom: windows::UI::Composition::CompositionRoundedRectangleGeometry,
}

impl Glass {
    fn new(h: HWND) -> Option<Glass> {
        use windows::core::Interface;
        use windows::Foundation::Numerics::Vector2;
        use windows::UI::Composition::Compositor;
        use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
        use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT};
        let r = (|| -> windows::core::Result<Glass> {
            unsafe {
                let on: BOOL = true.into();
                // 17 = DWMWA_USE_HOSTBACKDROPBRUSH
                DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(17), &on as *const _ as _, 4)?;
                let opts = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
                let queue = CreateDispatcherQueueController(opts)?;
                let comp = Compositor::new()?;
                let target = comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(h, true)?;
                let visual = comp.CreateSpriteVisual()?;
                visual.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
                visual.SetBrush(&comp.CreateHostBackdropBrush()?)?;
                let geom = comp.CreateRoundedRectangleGeometry()?;
                visual.SetClip(&comp.CreateGeometricClipWithGeometry(&geom)?)?;
                target.SetRoot(&visual)?;
                Ok(Glass { _queue: queue, _target: target, _visual: visual, geom })
            }
        })();
        match r {
            Ok(g) => Some(g),
            Err(e) => {
                crate::log(&format!("dock: vidro sem Composition ({e})"));
                None
            }
        }
    }

    fn shape(&self, w: f32, h: f32, radius: f32) {
        use windows::Foundation::Numerics::Vector2;
        let r = radius.min(h / 2.0).min(w / 2.0);
        let _ = self.geom.SetSize(Vector2 { X: w, Y: h });
        let _ = self.geom.SetCornerRadius(Vector2 { X: r, Y: r });
    }
}

fn make_blur(hinst: HINSTANCE) -> Option<HWND> {
    unsafe {
        // sem bitmap de redirecionamento: só o visual do Composition aparece
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        let h = CreateWindowExW(ex, w!("IlhotaDockBlur"), w!("Ilhota Dock Blur"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None).ok()?;
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &none as *const _ as _, 4);
        Some(h)
    }
}

/// Cor (0..1) → AABBGGRR do acrílico.
fn abgr(c: Color, a: f32) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
    (b(a) << 24) | (b(c[2]) << 16) | (b(c[1]) << 8) | b(c[0])
}

impl Dock {
    fn metrics(&self) -> Metrics {
        Metrics::from(&self.cfg, self.scale).shrink(self.fit)
    }

    /// Posições da dock agora: (tipo, índice do app).
    fn slots(&self) -> Vec<(Kind, Option<usize>)> {
        let mut v = Vec::new();
        if self.cfg.dock_launcher {
            v.push((Kind::Start, None));
        }
        if self.cfg.dock_files {
            v.push((Kind::Files, None));
        }
        let np = self.apps.iter().filter(|a| a.pinned).count();
        for i in 0..np {
            v.push((if self.apps[i].spacer() { Kind::Space } else { Kind::App }, Some(i)));
        }
        if self.apps.len() > np && (np > 0 || self.cfg.dock_launcher || self.cfg.dock_files) {
            v.push((Kind::Sep, None));
        }
        for i in np..self.apps.len() {
            v.push((Kind::App, Some(i)));
        }
        // lixeira, bandeja e relógio no fim
        let tail: Vec<Kind> = [(self.cfg.dock_trash, Kind::Trash), (self.cfg.dock_tray, Kind::Tray), (self.cfg.dock_clock, Kind::Clock), (self.cfg.dock_desktop, Kind::Desktop)].into_iter().filter(|x| x.0).map(|x| x.1).collect();
        if !tail.is_empty() {
            if !v.is_empty() {
                v.push((Kind::Sep, None));
            }
            v.extend(tail.into_iter().map(|k| (k, None)));
        }
        v
    }

    fn kinds(&self) -> Vec<Kind> {
        self.slots().into_iter().map(|s| s.0).collect()
    }

    /// Índice do app na posição `i` (None = botão ou divisória).
    fn app_at(&self, i: usize) -> Option<usize> {
        self.slots().get(i).and_then(|s| s.1)
    }

    fn slot_of(&self, ai: usize) -> Option<usize> {
        self.slots().iter().position(|s| s.1 == Some(ai))
    }

    fn sep_appear(&self) -> f32 {
        let np = self.apps.iter().filter(|a| a.pinned).count();
        self.apps[np..].iter().map(|a| a.appear).fold(0.0f32, f32::max)
    }

    /// Tamanho com a lupa e a entrada de cada posição.
    fn scales(&self) -> Vec<f32> {
        self.slots()
            .iter()
            .map(|(k, ai)| match (k, ai) {
                (Kind::Start, _) => self.start_cur,
                (Kind::Files, _) => self.files_cur,
                (Kind::Trash, _) => self.trash_cur,
                (_, Some(i)) => self.apps[*i].cur * self.apps[*i].appear,
                _ => 1.0,
            })
            .collect()
    }

    /// Relógio: atualiza o texto. `true` se mudou.
    fn tick_clock(&mut self) -> bool {
        if !self.cfg.dock_clock {
            return false;
        }
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let mut ps = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
        let battery = (unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut ps) }.is_ok() && ps.BatteryFlag != 128 && ps.BatteryFlag != 255 && ps.BatteryLifePercent <= 100).then_some(ps.BatteryLifePercent);
        let txt = clock_text(t.wHour, t.wMinute, t.wDayOfWeek, t.wDay, t.wMonth, battery);
        if txt != self.clock {
            self.clock = txt;
            return true;
        }
        false
    }

    /// Lixeira cheia/vazia (olha a cada 3 s). `true` se mudou.
    fn check_trash(&mut self) -> bool {
        if !self.cfg.dock_trash || self.trash_seen.is_some_and(|t| t.elapsed().as_secs() < 3) {
            return false;
        }
        self.trash_seen = Some(Instant::now());
        let full = trash_has_items();
        let changed = full != self.trash_full;
        self.trash_full = full;
        changed
    }

    /// Apps abertos de um membro de grupo (caminho ou nome).
    fn member(&self, m: &str) -> Option<&App> {
        let k = norm(m);
        self.apps.iter().find(|a| a.group.is_empty() && !a.leaving && (a.key == k || norm(&a.path) == k || (!m.contains(['\\', '/']) && a.matches(m))))
    }

    /// Lê as janelas abertas e monta a lista. `true` se mudou.
    fn refresh(&mut self) -> bool {
        let live = crate::layouts::live_windows();
        let own = unsafe { GetWindowThreadProcessId(self.main, None) };
        let fg = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
        let fresh = if self.ready { 0.0 } else { 1.0 };
        let carry = |mut a: App, old: Option<&App>| {
            match old {
                Some(o) => {
                    a.launched = o.launched;
                    a.attention = o.attention;
                    a.newest = o.newest.clone();
                    a.cpu = o.cpu;
                    a.ram = o.ram;
                    a.cur = o.cur;
                    a.appear = o.appear;
                }
                None => a.appear = fresh,
            }
            a
        };
        let mut list: Vec<App> = Vec::new();
        let mut spaces = 0;
        let mut heal = false;
        let files_button = self.cfg.dock_files && crate::explorer::OWN.load(Ordering::Relaxed);
        for p in pins(&self.cfg.dock_apps) {
            if p == "-" {
                let key = format!("spacer:{spaces}");
                spaces += 1;
                let old = self.apps.iter().find(|a| a.key == key);
                list.push(carry(App::new(key, "-".into(), String::new(), true), old));
                continue;
            }
            if let Some((name, items)) = folder_parse(&p) {
                let key = format!("folder:{}", name.to_lowercase());
                if list.iter().any(|a| a.key == key) {
                    continue;
                }
                let old = self.apps.iter().find(|a| a.key == key);
                let mut a = carry(App::new(key, p.clone(), name, true), old);
                a.group = items;
                list.push(a);
                continue;
            }
            let (form, target) = self.resolve_pin(&p);
            if form != p {
                heal = true;
            }
            let p = form;
            let key = if target.is_empty() { app_key(&p) } else { app_key(&target) };
            if list.iter().any(|a| a.key == key) {
                continue;
            }
            // com o explorador da Ilhota, o botão Arquivos já faz o papel do Explorer do Windows
            let src = if target.is_empty() { &p } else { &target };
            if files_button && Path::new(src).file_stem().is_some_and(|s| s.eq_ignore_ascii_case("explorer")) {
                continue;
            }
            let old = self.apps.iter().find(|a| a.key == key);
            let name = old.map(|o| o.name.clone()).unwrap_or_else(|| app_name(&p));
            let mut a = carry(App::new(key, p.clone(), name, true), old);
            if !target.is_empty() && !target.to_lowercase().starts_with("shell:") {
                a.exe = norm(&target);
            }
            list.push(a);
        }
        for (name, items) in groups(&self.cfg.dock_groups) {
            let key = format!("group:{}", name.to_lowercase());
            if list.iter().any(|a| a.key == key) {
                continue;
            }
            let old = self.apps.iter().find(|a| a.key == key);
            let mut g = carry(App::new(key, String::new(), name, true), old);
            g.group = items;
            list.push(g);
        }
        for l in live {
            if unsafe { GetWindowThreadProcessId(l.hwnd, None) } == own {
                continue;
            }
            let uwp = l.exe.to_lowercase().ends_with("\\applicationframehost.exe");
            let key = if uwp { format!("uwp:{}", l.title.to_lowercase()) } else { app_key(&l.exe) };
            let tb = title_count(&l.title);
            let hung = unsafe { IsHungAppWindow(l.hwnd).as_bool() };
            if let Some(a) = list.iter_mut().find(|a| a.key == key) {
                if !uwp {
                    a.exe = norm(&l.exe);
                    // fixado apontando para uma pasta velha: passa a apontar para o que está aberto
                    if a.pinned && !a.spacer() && !a.path.to_lowercase().starts_with("shell:") && !a.path.to_lowercase().ends_with(".lnk") && !Path::new(&a.path).exists() {
                        a.path = pin_form(&l.exe);
                        heal = true;
                    }
                }
                a.wins.push(l.hwnd);
                a.title_badge = a.title_badge.max(tb);
                a.hung |= hung;
                continue;
            }
            if !self.cfg.dock_running {
                continue;
            }
            let old = self.apps.iter().find(|a| a.key == key);
            let name = if uwp { l.title.clone() } else { old.map(|o| o.name.clone()).unwrap_or_else(|| app_name(&l.exe)) };
            let mut a = carry(App::new(key, if uwp { String::new() } else { l.exe.clone() }, name, false), old);
            if !uwp {
                a.exe = norm(&l.exe);
            }
            a.wins.push(l.hwnd);
            a.title_badge = tb;
            a.hung = hung;
            list.push(a);
        }
        // quem saiu encolhe no lugar antes de sumir
        for o in &self.apps {
            if o.appear > 0.01 && !list.iter().any(|a| a.key == o.key) {
                let mut g = App::new(o.key.clone(), o.path.clone(), o.name.clone(), o.pinned);
                g.folder = o.folder;
                g.group = o.group.clone();
                g.cur = o.cur;
                g.appear = o.appear;
                g.leaving = true;
                list.push(g);
            }
        }
        // ordem: fixados primeiro (na ordem da config quando ela mudou por fora), depois os abertos na ordem de antes
        let old_pos = |k: &str| self.apps.iter().position(|a| a.key == k).unwrap_or(usize::MAX);
        let reorder = self.reorder;
        let cfg_keys: Vec<String> = list.iter().filter(|a| a.pinned && !a.leaving).map(|a| a.key.clone()).collect();
        list.sort_by_key(|a| {
            let pos = if a.pinned && reorder { cfg_keys.iter().position(|k| *k == a.key).unwrap_or(usize::MAX) } else { old_pos(&a.key) };
            (!a.pinned, pos)
        });
        self.reorder = false;
        for a in list.iter_mut() {
            if !a.wins.is_empty() {
                a.launched = None;
            }
            if a.launched.is_some_and(|t| t.elapsed().as_secs_f32() > 8.0) {
                a.launched = None;
            }
            a.focused = !a.wins.is_empty() && a.wins.contains(&fg);
            if a.focused {
                a.attention = None;
            }
        }
        let changed = list.len() != self.apps.len() || list.iter().zip(&self.apps).any(|(a, b)| a.key != b.key || a.wins.len() != b.wins.len() || a.name != b.name || a.leaving != b.leaving || a.focused != b.focused || a.pinned != b.pinned || a.title_badge != b.title_badge || a.hung != b.hung);
        let anim = list.iter().any(|a| a.appear < 1.0 || a.leaving);
        self.apps = list;
        if heal && self.ready {
            crate::log("dock: fixados com caminho velho consertados");
            self.save_pins();
        }
        if anim {
            self.kick();
        }
        changed
    }

    /// Fixado da config → (forma guardada, destino do atalho). Loja: guarda pelo id do pacote;
    /// pasta de versão que sumiu: acha a nova. Lembra por um tempo: ler o .lnk e olhar o disco
    /// a cada tique, para cada fixado, era trabalho à toa (quase nunca muda).
    fn resolve_pin(&mut self, p: &str) -> (String, String) {
        if let Some((t, form, target)) = self.pin_cache.get(p) {
            if t.elapsed().as_secs() < PIN_TTL_SECS {
                return (form.clone(), target.clone());
            }
        }
        let form = match pin_form(p) {
            f if f != p => f,
            _ => repair_path(p).unwrap_or_else(|| p.to_string()),
        };
        let target = if form.to_lowercase().ends_with(".lnk") { lnk_target(&form).unwrap_or_default() } else { form.clone() };
        // fixados que saíram da lista não ficam guardados para sempre
        self.pin_cache.retain(|_, v| v.0.elapsed().as_secs() < PIN_TTL_SECS);
        self.pin_cache.insert(p.to_string(), (Instant::now(), form.clone(), target.clone()));
        (form, target)
    }

    /// Tela cheia (jogo, vídeo) na frente? Barato (só a janela da frente): roda até com a dock
    /// escondida, para ela voltar logo. Some/volta e liga/desliga os timers. `true` se mudou.
    fn update_fullscreen(&mut self) -> bool {
        let fs = unsafe {
            let fgw = GetForegroundWindow();
            let mut cls = [0u16; 32];
            let n = GetClassNameW(fgw, &mut cls);
            let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
            let mut rc = RECT::default();
            !fgw.is_invalid() && fgw != self.hwnd && !["Progman", "WorkerW", "Shell_TrayWnd"].contains(&cls.as_str()) && GetWindowRect(fgw, &mut rc).is_ok() && covers_monitor(&rc, &self.mon)
        };
        if fs == self.fullscreen {
            return false;
        }
        self.fullscreen = fs;
        unsafe {
            let _ = ShowWindow(self.hwnd, if fs { SW_HIDE } else { SW_SHOWNOACTIVATE });
            if fs {
                // escondida: nada de borda, animação nem vidro (o vidro é outra janela, some junto)
                let _ = KillTimer(self.hwnd, T_EDGE);
                let _ = KillTimer(self.hwnd, T_PEEK);
                let _ = KillTimer(self.hwnd, T_ANIM);
                self.anim = false;
                if !self.blur.is_invalid() {
                    let _ = ShowWindow(self.blur, SW_HIDE);
                }
            } else {
                SetTimer(self.hwnd, T_EDGE, 120, None);
            }
        }
        if fs {
            self.close_panel();
        }
        // o vidro se reposiciona no próximo desenho
        self.blur_rect = (-1, 0, 0, 0);
        self.update_spin();
        if !fs {
            // relógio, lixeira e pilhas pararam na tela cheia: volta já com tudo em dia
            let _ = self.tick_clock() | self.check_trash() | self.update_stacks();
            // o que ficou parado enquanto escondida (apps entrando, esconder sozinha) anda de novo
            self.kick();
        }
        true
    }

    fn hidden_drop(&self) -> f32 {
        let m = self.metrics();
        m.bar_h() + m.margin + 16.0 * self.scale
    }

    /// Tamanho e lugar da janela (e o espaço reservado embaixo).
    fn place(&mut self) {
        unsafe {
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            self.mon = mi.rcMonitor;
            // muitos ícones: encolhe para caber (com folga para a lupa)
            let base = Metrics::from(&self.cfg, self.scale);
            let kinds = self.kinds();
            let full_w = dock::layout(&kinds, &vec![1.0; kinds.len()], &base, 0.0, 0.0).1.w + base.icon * (base.mag - 1.0) * 2.0;
            let room = (mi.rcMonitor.right - mi.rcMonitor.left) as f32 - 24.0 * self.scale;
            let fit = if full_w > room { (room / full_w).max(0.4) } else { 1.0 };
            if (fit - self.fit).abs() > 0.002 {
                self.fit = fit;
                self.tried.retain(|k| !k.starts_with("dock:trash"));
            }
            let m = self.metrics();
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

    /// Capa do app de música (se este app é o que está tocando).
    fn cover_for(&self, a: &App) -> Option<f32> {
        let m = self.media.as_ref()?;
        // navegador tocando vídeo não vira disco
        (self.cfg.dock_cover && m.art.is_some() && !a.leaving && !BROWSERS.contains(&a.stem().as_str()) && a.matches(&m.app)).then_some(self.spin)
    }

    fn badge_for(&self, a: &App) -> u32 {
        if !self.cfg.dock_badges || a.leaving {
            return 0;
        }
        let n: u32 = self.status.badges.iter().filter(|(app, _)| a.matches(app)).map(|(_, n)| *n).sum();
        n.max(a.title_badge)
    }

    /// Câmera (2) / microfone (1) em uso por este app.
    fn privacy_for(&self, a: &App) -> u8 {
        if a.leaving || a.spacer() {
            return 0;
        }
        let mut v = 0;
        if self.status.cam.iter().any(|x| a.matches(x)) {
            v |= 2;
        }
        if self.status.mic.iter().any(|x| a.matches(x)) {
            v |= 1;
        }
        v
    }

    /// CPU e memória de cada app (a cada 3 s, somando os processos com o mesmo exe).
    /// A foto de todos os processos custa; 3 s ainda acompanha bem a barrinha.
    fn sample_load(&mut self) -> bool {
        use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
        use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        if !self.cfg.dock_load {
            let any = self.apps.iter().any(|a| a.cpu > 0.0 || a.ram > 0);
            for a in self.apps.iter_mut() {
                a.cpu = 0.0;
                a.ram = 0;
            }
            return any;
        }
        let wall = match self.load_at {
            Some(t) if t.elapsed().as_secs_f32() < 2.9 => return false,
            Some(t) => t.elapsed().as_secs_f32(),
            None => 0.0,
        };
        self.load_at = Some(Instant::now());
        // exes que interessam: os apps abertos
        let wanted: HashSet<String> = self.apps.iter().filter(|a| !a.wins.is_empty() && !a.exe.is_empty()).filter_map(|a| Path::new(&a.exe).file_name().map(|f| f.to_string_lossy().to_string())).collect();
        let mut per: std::collections::HashMap<String, (u64, u64)> = std::collections::HashMap::new();
        let mut now_times = std::collections::HashMap::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                let exe = String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase();
                if wanted.contains(&exe) {
                    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                        let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                        let mut used = 0u64;
                        if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok() {
                            let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
                            let total = t(k) + t(u);
                            if let Some(prev) = self.cpu_prev.get(&e.th32ProcessID) {
                                used = total.saturating_sub(*prev);
                            }
                            now_times.insert(e.th32ProcessID, total);
                        }
                        let mut mc = PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
                        let mem = if GetProcessMemoryInfo(h, &mut mc, mc.cb).is_ok() { mc.WorkingSetSize as u64 } else { 0 };
                        let _ = CloseHandle(h);
                        let slot = per.entry(exe).or_default();
                        slot.0 += used;
                        slot.1 += mem;
                    }
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        self.cpu_prev = now_times;
        let ncpu = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) as f32;
        let mut changed = false;
        for a in self.apps.iter_mut() {
            let exe = Path::new(&a.exe).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let (cpu, ram) = match per.get(&exe).filter(|_| !a.wins.is_empty()) {
                // 100 ns → s, dividido pelo tempo e pelos núcleos
                Some((used, mem)) if wall > 0.0 => ((*used as f32 / 1e7 / wall / ncpu).min(1.0), (*mem / 1_048_576) as u32),
                Some((_, mem)) => (a.cpu, (*mem / 1_048_576) as u32),
                None => (0.0, 0),
            };
            let before = a.load();
            a.cpu = cpu;
            a.ram = ram;
            changed |= (a.load() - before).abs() > 0.02 || (before > 0.0) != (a.load() > 0.0);
        }
        changed
    }

    /// Pilhas: o arquivo mais novo de cada pasta (a cada 5 s) e a miniatura dele.
    fn update_stacks(&mut self) -> bool {
        if self.stack_at.is_some_and(|t| t.elapsed().as_secs() < 5) {
            return false;
        }
        self.stack_at = Some(Instant::now());
        let px = (self.metrics().icon * 0.7).ceil() as i32;
        let mut changed = false;
        for i in 0..self.apps.len() {
            if !self.apps[i].folder || self.apps[i].leaving {
                continue;
            }
            let newest = recent_files(Path::new(&self.apps[i].path), 1).into_iter().next().map(|f| f.0);
            if newest != self.apps[i].newest {
                if let Some(f) = &newest {
                    let k = format!("stacktop:{}", f.display());
                    if !self.r.has_image(&k) {
                        match file_image(&f.display().to_string(), px.max(32)) {
                            Some(b) => {
                                self.r.add_hbitmap(&k, b);
                            }
                            None => self.r.add_marker(&k),
                        }
                    }
                }
                self.apps[i].newest = newest;
                changed = true;
            }
        }
        changed
    }

    fn progress_for(&self, a: &App) -> Option<Option<f32>> {
        if !self.cfg.dock_progress || a.leaving {
            return None;
        }
        let stem = a.stem();
        for (needles, f) in &self.status.progress {
            // o primeiro da lista que existe na dock leva a barra
            let Some(first) = needles.iter().find(|n| self.apps.iter().any(|x| !x.leaving && (x.key == **n || x.stem() == **n))) else { continue };
            if a.key == *first || stem == *first {
                return Some(*f);
            }
        }
        None
    }

    fn paint(&mut self) {
        // escondida pela tela cheia: ninguém vê (ao sair dela, pinta de novo)
        if self.size.0 <= 0 || self.fullscreen {
            return;
        }
        let m = self.metrics();
        let theme = crate::ui::Theme::from(&self.cfg);
        // ícones que faltam
        let px = (m.icon * m.mag).ceil() as i32;
        // lixeira vazia/cheia
        let tkey = format!("dock:trash:{}", self.trash_full as u8);
        if self.cfg.dock_trash && !self.r.has_image(&tkey) && !self.tried.contains(&tkey) {
            self.tried.insert(tkey.clone());
            match trash_icon(self.trash_full, px.max(48)) {
                Some(h) => unsafe {
                    self.r.add_hicon(&tkey, h);
                    let _ = DestroyIcon(h);
                },
                None => {
                    if let Some(b) = big_icon(RECYCLE, px.max(48)) {
                        self.r.add_hbitmap(&tkey, b);
                    }
                }
            }
        }
        // ícones dos membros dos grupos que não estão na dock
        let extra: Vec<String> = self.apps.iter().flat_map(|a| a.group.iter()).filter(|m| self.member(m).is_none() && (Path::new(m.as_str()).exists() || m.to_lowercase().starts_with("shell:"))).cloned().collect();
        for m in extra {
            let key = format!("dock:{}", norm(&m));
            if !self.r.has_image(&key) && self.tried.insert(key.clone()) {
                if let Some(b) = big_icon(&m, px.max(48)) {
                    self.r.add_hbitmap(&key, b);
                }
            }
        }
        for a in self.apps.iter().filter(|a| a.group.is_empty()) {
            let key = format!("dock:{}", a.key);
            if self.r.has_image(&key) || self.tried.contains(&key) {
                continue;
            }
            self.tried.insert(key.clone());
            if !a.path.is_empty() {
                if let Some(b) = big_icon(&a.path, px.max(48)) {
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
        let slots = self.slots();
        let kinds: Vec<Kind> = slots.iter().map(|s| s.0).collect();
        let scales = self.scales();
        let sep_a = self.sep_appear();
        let mut items: Vec<ViewItem> = Vec::with_capacity(slots.len());
        for (k, ai) in &slots {
            match (k, ai) {
                (Kind::App, Some(ai)) => {
                    let a = &self.apps[*ai];
                    let mut hop = a
                        .launched
                        .map(|t| {
                            let s = t.elapsed().as_secs_f32();
                            if s > 6.0 { 0.0 } else { (s * std::f32::consts::PI * 1.6).sin().abs() * (-s * 0.35).exp() }
                        })
                        .unwrap_or(0.0);
                    if let Some(t) = a.attention {
                        let s = t.elapsed().as_secs_f32();
                        if s < 2.6 {
                            hop = hop.max((s * std::f32::consts::PI * 2.0).sin().abs() * (1.0 - s / 2.6) * 0.85);
                        }
                    }
                    let mut it = ViewItem::new(Kind::App, &a.name, (a.group.is_empty()).then(|| format!("dock:{}", a.key)));
                    it.open = a.wins.len();
                    if !a.group.is_empty() {
                        it.minis = a.group.iter().map(|m| format!("dock:{}", self.member(m).map(|x| x.key.clone()).unwrap_or_else(|| norm(m)))).collect();
                        it.open = a.group.iter().filter(|m| self.member(m).is_some_and(|x| !x.wins.is_empty())).count();
                    }
                    it.hop = hop;
                    it.appear = a.appear;
                    it.focused = a.focused;
                    it.badge = self.badge_for(a);
                    it.progress = self.progress_for(a);
                    it.cover = self.cover_for(a);
                    it.hung = a.hung && !a.leaving;
                    it.privacy = self.privacy_for(a);
                    it.overlay = a.newest.as_ref().filter(|_| a.folder).map(|f| format!("stacktop:{}", f.display()));
                    if self.cfg.dock_load && !a.leaving {
                        it.load = a.load();
                    }
                    if it.hung {
                        it.name = format!("{} — não está respondendo", a.name);
                    } else if it.load > 0.0 {
                        it.name = if a.cpu >= 0.25 { format!("{} · CPU {:.0}%", a.name, a.cpu * 100.0) } else { format!("{} · {:.1} GB", a.name, a.ram as f32 / 1024.0) };
                    }
                    items.push(it);
                }
                (Kind::Sep, _) => {
                    let mut it = ViewItem::new(Kind::Sep, "", None);
                    // a divisória da lixeira/relógio fica sempre
                    let tail = slots.get(items.len() + 1).is_some_and(|n| matches!(n.0, Kind::Trash | Kind::Tray | Kind::Clock | Kind::Desktop));
                    it.appear = if tail { 1.0 } else { sep_a };
                    items.push(it);
                }
                (Kind::Trash, _) => items.push(ViewItem::new(Kind::Trash, "Lixeira", Some(format!("dock:trash:{}", self.trash_full as u8)))),
                (Kind::Tray, _) => items.push(ViewItem::new(Kind::Tray, "Bandeja e atalhos", None)),
                (Kind::Clock, _) => {
                    let mut it = ViewItem::new(Kind::Clock, "", None);
                    match &self.timer {
                        Some((time, what, frac)) => {
                            it.text = format!("{time}\n{what}");
                            it.progress = Some(*frac);
                        }
                        None => it.text = self.clock.clone(),
                    }
                    items.push(it);
                }
                (Kind::Space, _) => items.push(ViewItem::new(Kind::Space, "", None)),
                (Kind::Desktop, _) => items.push(ViewItem::new(Kind::Desktop, "Mostrar a área de trabalho", None)),
                (Kind::Files, _) => {
                    let mut it = ViewItem::new(Kind::Files, "Explorador de arquivos", None);
                    it.open = crate::explorer::is_open() as usize;
                    items.push(it);
                }
                (k, _) => items.push(ViewItem::new(*k, "", (*k == Kind::Start).then(|| "dock:start".to_string()))),
            }
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let hover = self.mouse.and_then(|(x, y)| dock::hit(&self.rects, &kinds, x, y, &self.bar)).filter(|i| self.app_at(*i).is_none_or(|ai| !self.apps[ai].leaving));
        let blur = self.blur_on();
        let (bg, fg, mut opacity, highlight) = dock::theme_colors(self.theme_name(), theme.bg, theme.fg, self.cfg.dock_opacity.clamp(0.15, 1.0), self.music_col);
        if blur {
            // o acrílico já dá o fundo: a cor por cima fica mais leve
            opacity *= 0.62;
        }
        let art = self.media.as_ref().and_then(|m| m.art.clone().map(|a| (m.art_id, a)));
        let drag = self.drag.as_ref().filter(|d| d.active).and_then(|d| {
            let (x, y) = self.mouse?;
            Some((self.slot_of(d.ai)?, x, y, d.out))
        });
        let p = dock::Paint {
            items: &items,
            scales: &scales,
            hover,
            pressed: self.pressed,
            bg,
            fg,
            accent: theme.accent,
            opacity,
            highlight,
            labels: self.cfg.dock_labels && self.panel_mode_none(),
            drop: self.drop,
            art: art.as_ref().map(|(id, a)| (*id, a.as_slice())),
            drag,
            file_over: self.file_over.map(|f| f.0).or(self.merge_slot()),
            phase: self.born.elapsed().as_secs_f32(),
            reflect: self.cfg.dock_reflection,
            player: self.player_slot.zip(self.media.as_ref()).map(|(i, md)| (i, md.playing, md.title.as_str())),
        };
        self.r.begin();
        let (rects, bar) = dock::draw(&mut self.r, &m, &p, w, h, w / 2.0);
        self.rects = rects;
        self.bar = bar;
        let _ = self.r.present(self.hwnd, self.pos.0, self.pos.1);
        self.update_blur(bg);
    }

    /// Tema agora: com música tocando (e a opção ligada), a cor da capa.
    fn theme_name(&self) -> &str {
        if self.cfg.music_color && self.music_col.is_some() && self.media.as_ref().is_some_and(|m| m.playing) {
            "musica"
        } else {
            &self.cfg.dock_theme
        }
    }

    fn panel_mode_none(&self) -> bool {
        self.panel.as_ref().is_none_or(|p| p.mode.is_none())
    }

    fn blur_on(&self) -> bool {
        self.cfg.dock_blur && !self.blur.is_invalid() && self.theme_name() != "claro"
    }

    /// O vidro desfocado segue o fundo da dock (embaixo dela).
    fn update_blur(&mut self, tint: Color) {
        if self.blur.is_invalid() {
            return;
        }
        let on = self.blur_on() && !self.fullscreen;
        let b = self.bar;
        // cobre o fundo inteiro (a borda meio-pixel do desenho também)
        let x = self.pos.0 + b.x.floor() as i32;
        let y = self.pos.1 + b.y.floor() as i32;
        let (bw, bh) = ((b.x + b.w).ceil() as i32 - b.x.floor() as i32, (b.y + b.h).ceil() as i32 - b.y.floor() as i32);
        let visible = on && bw > 4 && y < self.floor - 2;
        let want = if visible { (x, y, bw, bh) } else { (0, 0, 0, 0) };
        if want == self.blur_rect {
            return;
        }
        self.blur_rect = want;
        unsafe {
            if !visible {
                let _ = ShowWindow(self.blur, SW_HIDE);
                return;
            }
            let _ = SetWindowPos(self.blur, self.hwnd, x, y, bw, bh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let rad = (self.metrics().radius * 2.0) as i32;
            if let Some(g) = &self.glass {
                g.shape(bw as f32, bh as f32, self.metrics().radius);
            } else {
                // sem Composition: desfoque antigo (o Windows novo ignora o recorte)
                let rgn = CreateRoundRectRgn(0, 0, bw + 1, bh + 1, rad, rad);
                let _ = SetWindowRgn(self.blur, rgn, true);
                set_accent(self.blur, abgr(tint, 0.0));
            }
        }
    }

    /// Um passo da animação (lupa, pulinho, entrar/sair, esconder). `true` = continua.
    fn step(&mut self) -> bool {
        let dt = self.last.elapsed().as_secs_f32().clamp(0.001, 0.05);
        self.last = Instant::now();
        let m = self.metrics();
        let slots = self.slots();
        let kinds: Vec<Kind> = slots.iter().map(|s| s.0).collect();
        let center = self.size.0 as f32 / 2.0;
        let mx = self.mouse.map(|(x, _)| x).filter(|_| self.drop < 1.0);
        let target = dock::targets(&kinds, &m, center, mx);
        let k = (dt * 16.0).min(1.0);
        let mut moving = false;
        let mut ease = |c: &mut f32, t: f32, k: f32, eps: f32| {
            let d = t - *c;
            if d.abs() > eps {
                *c += d * k;
                moving = true;
            } else {
                *c = t;
            }
        };
        for ((kind, ai), t) in slots.iter().zip(&target) {
            match (kind, ai) {
                (Kind::Start, _) => ease(&mut self.start_cur, *t, k, 0.002),
                (Kind::Files, _) => ease(&mut self.files_cur, *t, k, 0.002),
                (Kind::Trash, _) => ease(&mut self.trash_cur, *t, k, 0.002),
                (Kind::App, Some(i)) => ease(&mut self.apps[*i].cur, *t, k, 0.002),
                _ => {}
            }
        }
        // entrando / saindo
        let ka = (dt * 9.0).min(1.0);
        for a in self.apps.iter_mut() {
            let t = if a.leaving { 0.0 } else { 1.0 };
            ease(&mut a.appear, t, ka, 0.01);
        }
        let before = self.apps.len();
        self.apps.retain(|a| !(a.leaving && a.appear <= 0.0));
        if self.apps.len() != before {
            self.place();
        }
        // esconder sozinha
        if self.autohide() {
            let busy = self.reveal || self.mouse.is_some() || self.pressed.is_some() || self.file_over.is_some() || !self.panel_mode_none();
            let want = if busy { 0.0 } else { self.hidden_drop() };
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
        let hopping = self.apps.iter().any(|a| a.launched.is_some_and(|t| t.elapsed().as_secs_f32() < 6.0) || a.attention.is_some_and(|t| t.elapsed().as_secs_f32() < 2.6));
        self.paint();
        moving || hopping
    }

    fn kick(&mut self) {
        // escondida pela tela cheia: animar seria trabalho à toa (volta ao sair dela)
        if !self.anim && !self.fullscreen {
            self.anim = true;
            self.last = Instant::now();
            unsafe {
                SetTimer(self.hwnd, T_ANIM, 15, None);
            }
        }
    }

    /// Capa girando ou barra sem total: repinta sozinha (devagar).
    fn update_spin(&mut self) {
        let cover = self.media.as_ref().is_some_and(|m| m.playing) && self.apps.iter().any(|a| self.cover_for(a).is_some());
        let indet = self.cfg.dock_progress && self.apps.iter().any(|a| matches!(self.progress_for(a), Some(None)));
        let want = (cover || indet) && !self.fullscreen;
        if want != self.spinning {
            self.spinning = want;
            self.spin_last = Instant::now();
            unsafe {
                if want {
                    SetTimer(self.hwnd, T_SPIN, 40, None);
                } else {
                    let _ = KillTimer(self.hwnd, T_SPIN);
                }
            }
        }
    }

    /// Mouse perto da borda de baixo (esconder sozinha) → aparece. Também fecha o painel.
    fn edge_check(&mut self) {
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        self.panel_check(pt);
        if !self.autohide() || self.fullscreen {
            return;
        }
        let m = self.metrics();
        let half = (self.bar.w.max(m.icon * 3.0) / 2.0) as i32;
        let cx = self.pos.0 + self.size.0 / 2;
        let near = pt.y >= self.floor - (4.0 * self.scale) as i32 && pt.y <= self.floor + 2 && (pt.x - cx).abs() <= half;
        if near && !self.reveal {
            self.reveal = true;
            self.left_at = None;
            self.kick();
        } else if self.reveal && self.mouse.is_none() && self.file_over.is_none() {
            // saiu: espera um pouco e desce
            let t = *self.left_at.get_or_insert_with(Instant::now);
            if t.elapsed().as_millis() > 700 && !near {
                self.reveal = false;
                self.left_at = None;
                self.kick();
            }
        }
    }

    /// Foco do relógio rodando (não pausa nem parado).
    fn focusing(&self) -> bool {
        self.timer.as_ref().is_some_and(|t| t.1 == "foco")
    }

    /// Esconde sozinha: a opção ou o foco (com a opção dele ligada).
    fn autohide(&self) -> bool {
        self.cfg.dock_autohide || (self.cfg.dock_focus_hide && self.focusing())
    }

    /// Clique na posição `i`. Devolve uma ação para fazer fora do empréstimo.
    fn click(&mut self, i: usize) -> Option<Do> {
        let kinds = self.kinds();
        let r = match kinds.get(i)? {
            Kind::Start => Some(Do::Main(1)),
            Kind::Files => Some(Do::Explorer),
            Kind::Sep => None,
            Kind::Trash => Some(Do::Launch(format!("shell:RecycleBinFolder"))),
            Kind::Tray => Some(Do::TrayPanel),
            Kind::Clock => Some(Do::Calendar),
            Kind::Desktop => Some(Do::WinKey(b'D')),
            Kind::Space => None,
            Kind::App => {
                let ai = self.app_at(i)?;
                if self.apps[ai].leaving {
                    return None;
                }
                if self.apps[ai].appfolder() {
                    return Some(Do::AppFolder(ai));
                }
                if !self.apps[ai].group.is_empty() {
                    // grupo: abre quem falta, traz os abertos
                    let mut v = Vec::new();
                    for m in self.apps[ai].group.clone() {
                        match self.member(&m) {
                            Some(x) if !x.wins.is_empty() => v.push(Do::Activate(x.wins[0])),
                            Some(x) if !x.path.is_empty() => v.push(Do::Launch(x.path.clone())),
                            _ if Path::new(&m).exists() || m.contains(':') => v.push(Do::Launch(m.clone())),
                            _ => {}
                        }
                    }
                    self.apps[ai].launched = Some(Instant::now());
                    return Some(Do::Many(v));
                }
                let a = &mut self.apps[ai];
                if a.folder {
                    return Some(Do::Stack(ai));
                }
                if own_explorer(a) {
                    return Some(Do::Explorer);
                }
                if a.wins.is_empty() {
                    if a.path.is_empty() {
                        return None;
                    }
                    a.launched = Some(Instant::now());
                    Some(Do::Launch(repair_path(&a.path).unwrap_or_else(|| a.path.clone())))
                } else {
                    let fg = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
                    match a.wins.iter().position(|w| *w == fg) {
                        // já está na frente: uma janela minimiza, várias alternam
                        Some(_) if a.wins.len() == 1 => Some(Do::Minimize(a.wins[0])),
                        Some(p) => Some(Do::Activate(a.wins[(p + 1) % a.wins.len()])),
                        None => Some(Do::Activate(a.wins[0])),
                    }
                }
            }
        };
        if self.cfg.dock_genie {
            match &r {
                Some(Do::Launch(p)) if !p.starts_with("shell:") => {
                    let wa = self.work_area();
                    let (w, h) = ((wa.right - wa.left) * 6 / 10, (wa.bottom - wa.top) * 6 / 10);
                    let cx = (wa.left + wa.right) / 2;
                    let cy = (wa.top + wa.bottom) / 2;
                    self.start_genie(i, RECT { left: cx - w / 2, top: cy - h / 2, right: cx + w / 2, bottom: cy + h / 2 }, false);
                }
                Some(Do::Activate(h)) if unsafe { IsIconic(*h).as_bool() } => {
                    let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                    if unsafe { GetWindowPlacement(*h, &mut wp) }.is_ok() {
                        self.start_genie(i, wp.rcNormalPosition, false);
                    }
                }
                Some(Do::Minimize(h)) => {
                    let mut rc = RECT::default();
                    if unsafe { GetWindowRect(*h, &mut rc) }.is_ok() {
                        self.start_genie(i, rc, true);
                    }
                }
                _ => {}
            }
        }
        r
    }

    /// O mini player: retângulos da pílula e dos botões (se aberto).
    fn player_hit(&self, x: f32, y: f32) -> Option<Option<usize>> {
        let i = self.player_slot?;
        let rc = self.rects.get(i)?;
        let (pill, btn) = dock::player_rects(*rc, self.scale, self.size.0 as f32);
        let inside = |r: &Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
        // a pílula e o vão até o disco (a mesma ponte que o desenho cobre)
        let (bl, br) = (pill.x.min(rc.x), (pill.x + pill.w).max(rc.x + rc.w));
        if !inside(&pill) && !(x >= bl && x < br && y >= pill.y && y < rc.y + rc.h) {
            return None;
        }
        Some(btn.iter().position(inside))
    }

    /// Mouse em cima do disco da música: abre o mini player (fica enquanto estiver nele).
    fn update_player(&mut self, x: f32, y: f32, slot: Option<usize>) {
        let on_cover = slot.filter(|i| self.app_at(*i).is_some_and(|ai| self.cover_for(&self.apps[ai]).is_some()));
        let keep = self.player_hit(x, y).is_some();
        let want = on_cover.or(if keep { self.player_slot } else { None });
        if want != self.player_slot {
            self.player_slot = want;
        }
    }

    fn work_area(&self) -> RECT {
        let mut wa = self.mon;
        wa.bottom = self.floor.min(self.mon.bottom);
        wa
    }

    // ---------- gênio ----------

    /// Começa a animação entre o ícone da posição `i` e a janela `win` (tela).
    fn start_genie(&mut self, i: usize, win: RECT, shrink: bool) {
        let Some(rc) = self.rects.get(i).copied() else { return };
        if win.right - win.left < 40 || win.bottom - win.top < 40 {
            return;
        }
        let icon = RECT { left: self.pos.0 + rc.x as i32, top: self.pos.1 + rc.y as i32, right: self.pos.0 + (rc.x + rc.w) as i32, bottom: self.pos.1 + (rc.y + rc.h) as i32 };
        let area = RECT { left: win.left.min(icon.left), top: win.top.min(icon.top), right: win.right.max(icon.right), bottom: win.bottom.max(icon.bottom) };
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let theme = crate::ui::Theme::from(&self.cfg);
        let col = self.music_col.filter(|_| self.theme_name() == "musica").unwrap_or(theme.accent);
        if self.genie.is_none() {
            unsafe {
                let Ok(hinst) = GetModuleHandleW(None) else { return };
                let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
                let Ok(hw) = CreateWindowExW(ex, w!("IlhotaDockGenie"), w!("Ilhota Dock Genie"), WS_POPUP, 0, 0, 10, 10, None, None, HINSTANCE::from(hinst), None) else { return };
                let Ok(r) = Renderer::new(w.max(10), h.max(10), self.scale, &self.cfg.font_family) else {
                    let _ = DestroyWindow(hw);
                    return;
                };
                self.genie = Some(Genie { hwnd: hw, r, icon, win, area, start: Instant::now(), shrink, col });
            }
        }
        let Some(g) = self.genie.as_mut() else { return };
        let _ = g.r.resize(w.max(10), h.max(10));
        g.icon = icon;
        g.win = win;
        g.area = area;
        g.start = Instant::now();
        g.shrink = shrink;
        g.col = col;
        unsafe {
            let _ = SetWindowPos(g.hwnd, HWND_TOPMOST, area.left, area.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SetTimer(self.hwnd, T_GENIE, 12, None);
        }
        self.genie_frame();
    }

    /// Um quadro do gênio. `false` = acabou.
    fn genie_frame(&mut self) -> bool {
        const DUR: f32 = 0.30;
        let Some(g) = self.genie.as_mut() else { return false };
        let t = g.start.elapsed().as_secs_f32() / DUR;
        if t >= 1.0 {
            unsafe {
                let _ = ShowWindow(g.hwnd, SW_HIDE);
            }
            return false;
        }
        let ease = |x: f32| {
            let x = x.clamp(0.0, 1.0);
            1.0 - (1.0 - x).powi(3)
        };
        // 0 = no ícone, 1 = na janela
        let t = if g.shrink { 1.0 - t } else { t };
        let (ox, oy) = (g.area.left as f32, g.area.top as f32);
        let lerp = |a: f32, b: f32, k: f32| a + (b - a) * k;
        let (ic, wn) = (g.icon, g.win);
        // cada linha anda no seu tempo: a de cima vai na frente (escorre)
        const ROWS: usize = 14;
        let mut left = Vec::with_capacity(ROWS + 1);
        let mut right = Vec::with_capacity(ROWS + 1);
        for k in 0..=ROWS {
            let v = k as f32 / ROWS as f32;
            let p = ease(t * 1.5 - (1.0 - v) * 0.5);
            let y = lerp(ic.top as f32 + (ic.bottom - ic.top) as f32 * v, wn.top as f32 + (wn.bottom - wn.top) as f32 * v, p) - oy;
            let l = lerp(ic.left as f32, wn.left as f32, p) - ox;
            let r = lerp(ic.right as f32, wn.right as f32, p) - ox;
            left.push((l, y));
            right.push((r, y));
        }
        let mut poly = left.clone();
        poly.extend(right.into_iter().rev());
        let a = 0.55 * (1.0 - (t - 0.85).max(0.0) / 0.15);
        g.r.begin();
        g.r.fill_poly(&poly, [g.col[0], g.col[1], g.col[2], a]);
        let _ = g.r.present(g.hwnd, g.area.left, g.area.top);
        true
    }

    // ---------- apps em segundo plano ----------

    fn show_tray(&mut self) {
        if matches!(self.panel.as_ref().and_then(|p| p.mode.as_ref()), Some(Mode::Tray { .. })) {
            self.close_panel();
            return;
        }
        let i = self.kinds().iter().position(|k| *k == Kind::Tray);
        let cx = i.and_then(|i| self.rects.get(i)).map(|r| self.pos.0 + (r.x + r.w / 2.0) as i32).unwrap_or(self.pos.0 + self.size.0 / 2);
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let apps = tray_apps();
        let (outs, ins) = (crate::audio::outputs(), crate::audio::inputs());
        let px = (32.0 * self.scale) as i32;
        let Some(p) = self.panel.as_mut() else { return };
        for (_, exe) in &apps {
            let k = format!("tray:{exe}");
            // sem ícone: fica sem imagem e o painel desenha a inicial
            if !p.r.has_image(&k) {
                // o exe da Ilhota não leva ícone: desenha o logo dela
                if is_own_exe(exe) {
                    if let Some(h) = crate::icon::hicon(px) {
                        p.r.add_hicon(&k, h);
                        unsafe {
                            let _ = DestroyIcon(h);
                        }
                        continue;
                    }
                }
                if let Some(b) = big_icon(exe, px) {
                    p.r.add_hbitmap(&k, b);
                }
            }
        }
        p.mode = Some(Mode::Tray { apps, outs, ins });
        p.hover = None;
        self.open_animated(cx);
    }

    /// Mostra o painel já montado subindo e acendendo.
    fn open_animated(&mut self, cx: i32) {
        if let Some(p) = self.panel.as_mut() {
            p.fade = Some((Instant::now(), Anim::In));
        }
        self.layout_panel(cx);
        self.paint_panel();
        if let Some(p) = self.panel.as_ref() {
            unsafe {
                let _ = ShowWindow(p.hwnd, SW_SHOWNOACTIVATE);
                SetTimer(self.hwnd, T_FADE, 15, None);
            }
        }
        self.kick();
    }

    // ---------- calendário do relógio ----------

    fn show_calendar(&mut self) {
        if matches!(self.panel.as_ref().and_then(|p| p.mode.as_ref()), Some(Mode::Calendar { .. })) {
            self.close_panel();
            return;
        }
        let i = self.kinds().iter().position(|k| *k == Kind::Clock);
        let cx = i.and_then(|i| self.rects.get(i)).map(|r| self.pos.0 + (r.x + r.w / 2.0) as i32).unwrap_or(self.pos.0 + self.size.0 / 2);
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let events = self.agenda.iter().take(4).cloned().collect();
        let Some(p) = self.panel.as_mut() else { return };
        p.mode = Some(Mode::Calendar { year: t.wYear as i32, month: t.wMonth as u32, today: t.wDay as u32, events });
        p.hover = None;
        self.open_animated(cx);
    }

    /// Salva a ordem dos fixados e avisa a ilha.
    fn save_pins(&mut self) {
        let list = self.apps.iter().filter(|a| a.pinned && !a.leaving && !a.path.is_empty()).map(|a| pin_form(&a.path)).collect::<Vec<_>>().join("|");
        if list == self.cfg.dock_apps {
            return;
        }
        self.cfg.dock_apps = list.clone();
        let (mut cfg, _) = crate::config::load();
        cfg.dock_apps = list;
        if crate::settings::save(&cfg, &["dock_apps"]).is_ok() {
            unsafe {
                let _ = PostMessageW(self.main, WM_DOCK, WPARAM(3), LPARAM(0));
            }
        }
    }

    // ---------- arrastar para reordenar ----------

    fn drag_move(&mut self, x: f32, y: f32) {
        let Some(dr) = self.drag.as_mut() else { return };
        if !dr.active {
            let (sx, sy) = dr.start;
            if ((x - sx).powi(2) + (y - sy).powi(2)).sqrt() < 7.0 * self.scale {
                return;
            }
            dr.active = true;
            self.pressed = None;
            unsafe {
                let _ = KillTimer(self.hwnd, T_PEEK);
            }
            self.close_panel();
        }
        let m = self.metrics();
        let Some(ai) = self.drag.as_ref().map(|d| d.ai) else { return };
        // no meio de outro ícone: vira pasta em vez de trocar de lugar
        if let Some(tkey) = self.merge_target(ai, x, y) {
            if let Some(dr) = self.drag.as_mut() {
                dr.out = false;
                if dr.merge.as_ref().is_none_or(|m| m.0 != tkey) {
                    dr.merge = Some((tkey, Instant::now()));
                    unsafe {
                        SetTimer(self.hwnd, T_MERGE, MERGE_MS as u32 + 20, None);
                    }
                }
            }
            return;
        }
        if let Some(dr) = self.drag.as_mut() {
            dr.merge = None;
        }
        let pinned = self.apps[ai].pinned;
        let out = pinned && y < self.bar.y - m.icon * 0.9;
        // centros dos outros ícones de app
        let slots = self.slots();
        let mut centers = Vec::new();
        let mut sep_x = f32::INFINITY;
        for (i, (k, a)) in slots.iter().enumerate() {
            let Some(rc) = self.rects.get(i) else { continue };
            match (k, a) {
                (Kind::App | Kind::Space, Some(j)) if *j != ai => centers.push(rc.x + rc.w / 2.0),
                (Kind::Sep, _) => sep_x = rc.x + rc.w / 2.0,
                _ => {}
            }
        }
        let t = dock::drop_index(&centers, x);
        let np_other = self.apps.iter().enumerate().filter(|(j, a)| *j != ai && a.pinned).count();
        let can_pin = !self.apps[ai].path.is_empty();
        let want_pinned = pinned || (can_pin && x < sep_x && !out);
        let p = if want_pinned { t.min(np_other) } else { t.max(np_other) };
        let mut changed = false;
        if p != ai || want_pinned != pinned {
            let mut a = self.apps.remove(ai);
            a.pinned = want_pinned;
            let p = p.min(self.apps.len());
            self.apps.insert(p, a);
            changed = true;
            if let Some(dr) = self.drag.as_mut() {
                dr.ai = p;
            }
        }
        if let Some(dr) = self.drag.as_mut() {
            dr.out = out;
            dr.changed |= changed;
        }
        if changed {
            self.place();
        }
    }

    /// App em cima do qual o ícone `ai` arrastado pode virar pasta.
    fn merge_target(&self, ai: usize, x: f32, y: f32) -> Option<String> {
        let a = self.apps.get(ai)?;
        if a.path.is_empty() || a.appfolder() || !a.group.is_empty() || a.folder || a.spacer() {
            return None;
        }
        if y < self.bar.y - self.metrics().icon * 0.5 {
            return None;
        }
        for (i, (k, j)) in self.slots().iter().enumerate() {
            let (Kind::App, Some(j)) = (k, j) else { continue };
            if *j == ai {
                continue;
            }
            let rc = self.rects.get(i)?;
            if (x - (rc.x + rc.w / 2.0)).abs() > rc.w * 0.28 {
                continue;
            }
            let t = &self.apps[*j];
            let ok = t.pinned && !t.leaving && !t.spacer() && !t.folder && !t.path.is_empty() && (t.appfolder() || t.group.is_empty());
            return ok.then(|| t.key.clone());
        }
        None
    }

    /// Slot do alvo da pasta quando já está "armado" (para acender).
    fn merge_slot(&self) -> Option<usize> {
        let (k, t) = self.drag.as_ref()?.merge.as_ref()?;
        if t.elapsed().as_millis() < MERGE_MS {
            return None;
        }
        let ai = self.apps.iter().position(|a| a.key == *k)?;
        self.slot_of(ai)
    }

    /// Soltou o ícone arrastado.
    fn drag_end(&mut self) {
        let Some(dr) = self.drag.take() else { return };
        unsafe {
            let _ = ReleaseCapture();
            let _ = KillTimer(self.hwnd, T_MERGE);
        }
        if !dr.active {
            return;
        }
        if let Some((k, t)) = &dr.merge {
            if t.elapsed().as_millis() >= MERGE_MS {
                if let Some(to) = self.apps.iter().position(|a| a.key == *k) {
                    if dr.changed {
                        self.save_pins();
                    }
                    self.merge_apps(dr.ai, to);
                    return;
                }
            }
        }
        if dr.out {
            if let Some(a) = self.apps.get_mut(dr.ai) {
                a.pinned = false;
                a.folder = false;
                if a.wins.is_empty() {
                    a.leaving = true;
                }
            }
            // abertos não fixados ficam depois dos fixados
            self.apps.sort_by_key(|a| !a.pinned);
            self.save_pins();
        } else if dr.changed {
            self.save_pins();
        }
        self.place();
        self.kick();
    }

    // ---------- painel: miniaturas e pilhas ----------

    fn ensure_panel(&mut self) -> bool {
        if self.panel.is_some() {
            return true;
        }
        unsafe {
            let Ok(hinst) = GetModuleHandleW(None) else { return false };
            let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let Ok(h) = CreateWindowExW(ex, w!("IlhotaDockPanel"), w!("Ilhota Dock Panel"), WS_POPUP, 0, 0, 10, 10, None, None, HINSTANCE::from(hinst), None) else { return false };
            let Ok(r) = Renderer::new(10, 10, self.scale, &self.cfg.font_family) else {
                let _ = DestroyWindow(h);
                return false;
            };
            self.panel = Some(Panel { hwnd: h, r, size: (0, 0), pos: (0, 0), mode: None, hover: None, cells: Vec::new(), closes: Vec::new(), footer: None, away: None, fade: None, dying: Vec::new() });
        }
        true
    }

    /// Mouse numa miniatura: depois de um tempinho, só aquela janela aparece.
    fn live_hover(&mut self, hit: Option<usize>) {
        self.stop_live();
        unsafe {
            let _ = KillTimer(self.hwnd, T_LIVE);
            if hit.is_some() && matches!(self.panel.as_ref().and_then(|p| p.mode.as_ref()), Some(Mode::Peek { .. })) {
                SetTimer(self.hwnd, T_LIVE, 500, None);
            }
        }
    }

    fn start_live(&mut self) {
        let Some(p) = self.panel.as_ref() else { return };
        let Some(Mode::Peek { wins, .. }) = p.mode.as_ref() else { return };
        let Some((h, _, iconic)) = p.hover.and_then(|i| wins.get(i)) else { return };
        if *iconic {
            return;
        }
        live_preview(true, *h, p.hwnd);
        self.live = Some(*h);
    }

    fn stop_live(&mut self) {
        if self.live.take().is_some() {
            let keep = self.panel.as_ref().map(|p| p.hwnd).unwrap_or_default();
            live_preview(false, HWND::default(), keep);
        }
    }

    fn close_panel(&mut self) {
        self.stop_live();
        let Some(p) = self.panel.as_mut() else { return };
        let animate = p.mode.is_some();
        if let Some(Mode::Peek { thumbs, .. }) = &p.mode {
            // as miniaturas apagam junto com o painel e saem no fim
            p.dying.extend(thumbs.iter().copied().filter(|t| *t != 0));
        }
        let had = p.mode.take().is_some();
        p.hover = None;
        p.away = None;
        unsafe {
            if animate {
                // some descendo e apagando; o fim esconde a janela
                p.fade = Some((Instant::now(), Anim::Out));
                SetTimer(self.hwnd, T_FADE, 15, None);
            } else if p.fade.is_none_or(|f| f.1 != Anim::Out) {
                p.fade = None;
                let _ = ShowWindow(p.hwnd, SW_HIDE);
            }
        }
        if had {
            self.kick();
        }
    }

    fn panel_key(&self) -> Option<&str> {
        match self.panel.as_ref()?.mode.as_ref()? {
            Mode::Peek { key, .. } | Mode::Stack { key, .. } | Mode::Apps { key, .. } => Some(key),
            Mode::Calendar { .. } => Some("calendar"),
            Mode::Tray { .. } => Some("tray"),
        }
    }

    /// Centro (x de tela) do ícone do app `ai`.
    fn icon_center(&self, ai: usize) -> i32 {
        let x = self.slot_of(ai).and_then(|i| self.rects.get(i)).map(|r| r.x + r.w / 2.0).unwrap_or(self.size.0 as f32 / 2.0);
        self.pos.0 + x as i32
    }

    fn show_peek(&mut self, ai: usize) {
        let Some(a) = self.apps.get(ai).filter(|a| !a.wins.is_empty() && !a.leaving) else { return };
        if self.panel_key() == Some(a.key.as_str()) {
            return;
        }
        let key = a.key.clone();
        let wins: Vec<(HWND, String, bool)> = a.wins.iter().take(6).map(|h| (*h, window_title(*h), unsafe { IsIconic(*h).as_bool() })).collect();
        let cx = self.icon_center(ai);
        // já mostrando outro app: desliza de lá em vez de fechar e abrir
        let from = self.panel.as_ref().filter(|p| matches!(p.mode, Some(Mode::Peek { .. }))).map(|p| p.pos.0);
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let Some(p) = self.panel.as_mut() else { return };
        let mut thumbs = Vec::new();
        for (h, _, iconic) in &wins {
            let t = if *iconic { None } else { unsafe { DwmRegisterThumbnail(p.hwnd, *h).ok() } };
            thumbs.push(t.unwrap_or(0));
        }
        p.mode = Some(Mode::Peek { key, wins, thumbs });
        p.hover = None;
        let Some(from) = from else {
            self.open_animated(cx);
            return;
        };
        self.layout_panel(cx);
        if let Some(p) = self.panel.as_mut() {
            let dx = from - p.pos.0;
            if dx != 0 {
                p.fade = Some((Instant::now(), Anim::Slide(dx)));
                unsafe {
                    SetTimer(self.hwnd, T_FADE, 15, None);
                }
            }
        }
        self.paint_panel();
    }

    fn show_stack(&mut self, ai: usize) {
        let Some(a) = self.apps.get(ai).filter(|a| a.folder && !a.leaving) else { return };
        if self.panel_key() == Some(a.key.as_str()) {
            // segundo clique fecha
            self.close_panel();
            return;
        }
        let key = a.key.clone();
        let dir = PathBuf::from(&a.path);
        let name = a.name.clone();
        let cx = self.icon_center(ai);
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let files = recent_files(&dir, 12);
        let px = (64.0 * self.scale) as i32;
        let Some(p) = self.panel.as_mut() else { return };
        p.r.remove_prefix("stack:");
        for (f, _) in &files {
            let k = format!("stack:{}", f.display());
            if let Some(b) = file_image(&f.display().to_string(), px) {
                p.r.add_hbitmap(&k, b);
            }
        }
        p.mode = Some(Mode::Stack { key, dir, name, files });
        p.hover = None;
        self.open_animated(cx);
    }

    fn show_appfolder(&mut self, ai: usize) {
        let Some(a) = self.apps.get(ai).filter(|a| a.appfolder() && !a.leaving) else { return };
        if self.panel_key() == Some(a.key.as_str()) {
            self.close_panel();
            return;
        }
        let key = a.key.clone();
        let name = a.name.clone();
        let members = a.group.clone();
        let cx = self.icon_center(ai);
        let items: Vec<(String, String, Option<HWND>)> = members
            .iter()
            .map(|m| {
                let x = self.member(m);
                let nm = x.map(|x| x.name.clone()).unwrap_or_else(|| app_name(m));
                (nm, m.clone(), x.and_then(|x| x.wins.first().copied()))
            })
            .collect();
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let px = (48.0 * self.scale) as i32;
        let Some(p) = self.panel.as_mut() else { return };
        for (_, path, _) in &items {
            let k = format!("afold:{path}");
            if !p.r.has_image(&k) {
                if let Some(b) = big_icon(path, px) {
                    p.r.add_hbitmap(&k, b);
                }
            }
        }
        p.mode = Some(Mode::Apps { key, name, items });
        p.hover = None;
        self.open_animated(cx);
    }

    /// Junta o app `from` no `to`: vira pasta (ou entra na pasta que já existe).
    fn merge_apps(&mut self, from: usize, to: usize) {
        let (Some(f), Some(t)) = (self.apps.get(from), self.apps.get(to)) else { return };
        if from == to || f.path.is_empty() || f.appfolder() || !f.group.is_empty() || f.spacer() {
            return;
        }
        let fp = pin_form(&f.path);
        let new_path = if let Some((name, mut items)) = folder_parse(&t.path) {
            if !items.iter().any(|x| norm(x) == norm(&fp)) {
                items.push(fp);
            }
            folder_pin(&name, &items)
        } else {
            if t.path.is_empty() || !t.group.is_empty() || t.spacer() {
                return;
            }
            let taken: Vec<String> = self.apps.iter().filter(|a| a.appfolder()).map(|a| a.name.clone()).collect();
            let name = (1..).map(|n| if n == 1 { "Pasta".to_string() } else { format!("Pasta {n}") }).find(|n| !taken.contains(n)).unwrap_or_default();
            folder_pin(&name, &[pin_form(&t.path), fp])
        };
        let (n, items) = folder_parse(&new_path).unwrap_or_default();
        let t = &mut self.apps[to];
        t.path = new_path;
        t.group = items;
        t.pinned = true;
        t.name = n.clone();
        t.key = format!("folder:{}", n.to_lowercase());
        t.wins.clear();
        t.exe.clear();
        let f = &mut self.apps[from];
        f.pinned = false;
        if f.wins.is_empty() {
            f.leaving = true;
        }
        crate::log(&format!("dock: pasta de apps \"{n}\""));
        self.save_pins();
        self.refresh();
        self.place();
        self.kick();
    }

    /// Tira um app da pasta (volta a ser fixado logo depois dela); com 1 só, a pasta some.
    fn folder_remove(&mut self, key: &str, member: &str) {
        let Some(i) = self.apps.iter().position(|a| a.key == key) else { return };
        let Some((name, mut items)) = folder_parse(&self.apps[i].path) else { return };
        items.retain(|x| x != member);
        let mut pins_now: Vec<String> = self.apps.iter().filter(|a| a.pinned && !a.leaving && !a.path.is_empty()).map(|a| pin_form(&a.path)).collect();
        let at = pins_now.iter().position(|x| *x == self.apps[i].path).unwrap_or(pins_now.len());
        let mut put = vec![member.to_string()];
        if items.len() <= 1 {
            put.extend(items.drain(..));
            pins_now.remove(at.min(pins_now.len().saturating_sub(1)));
            for (k, x) in put.into_iter().enumerate() {
                pins_now.insert((at + k).min(pins_now.len()), x);
            }
        } else {
            pins_now[at] = folder_pin(&name, &items);
            pins_now.insert(at + 1, member.to_string());
        }
        self.write_pins(pins_now.join("|"));
    }

    /// Desfaz a pasta: os apps voltam para a dock no lugar dela.
    fn folder_dissolve(&mut self, key: &str) {
        let Some(i) = self.apps.iter().position(|a| a.key == key) else { return };
        let Some((_, items)) = folder_parse(&self.apps[i].path) else { return };
        let mut pins_now: Vec<String> = self.apps.iter().filter(|a| a.pinned && !a.leaving && !a.path.is_empty()).map(|a| pin_form(&a.path)).collect();
        let Some(at) = pins_now.iter().position(|x| *x == self.apps[i].path) else { return };
        pins_now.remove(at);
        for (k, x) in items.into_iter().enumerate() {
            pins_now.insert(at + k, x);
        }
        self.write_pins(pins_now.join("|"));
    }

    fn write_pins(&mut self, list: String) {
        let (mut cfg, _) = crate::config::load();
        cfg.dock_apps = list.clone();
        self.cfg.dock_apps = list;
        if crate::settings::save(&cfg, &["dock_apps"]).is_ok() {
            unsafe {
                let _ = PostMessageW(self.main, WM_DOCK, WPARAM(3), LPARAM(0));
            }
        }
        self.close_panel();
        self.refresh();
        self.place();
        self.kick();
    }

    /// Tamanho, células e lugar do painel (em cima do ícone).
    fn layout_panel(&mut self, cx: i32) {
        let s = self.scale;
        let shadow = 16.0 * s;
        let pad = 12.0 * s;
        let mon = self.mon;
        let top_of_bar = self.pos.1 + self.bar.y as i32 - (10.0 * s) as i32;
        let Some(p) = self.panel.as_mut() else { return };
        // outro painel abrindo no meio do apagar: cancela o apagar
        if p.fade.is_some_and(|f| f.1 == Anim::Out) {
            p.fade = None;
            for t in p.dying.drain(..) {
                unsafe {
                    let _ = DwmUnregisterThumbnail(t);
                }
            }
        }
        let mut cells = Vec::new();
        let mut closes = Vec::new();
        let mut footer = None;
        let (w, h) = match &p.mode {
            Some(Mode::Peek { wins, .. }) => {
                let n = wins.len().max(1) as f32;
                let gap = 8.0 * s;
                let maxw = (mon.right - mon.left) as f32 - shadow * 2.0 - 40.0 * s;
                let cw = (220.0 * s).min((maxw - pad * 2.0 - gap * (n - 1.0)) / n);
                let title_h = 28.0 * s;
                let th = cw * 0.58;
                for i in 0..wins.len() {
                    let x = shadow + pad + i as f32 * (cw + gap);
                    cells.push(Rect::new(x, shadow + pad, cw, title_h + th));
                    closes.push(Rect::new(x + cw - 24.0 * s, shadow + pad + 3.0 * s, 22.0 * s, 22.0 * s));
                }
                (shadow * 2.0 + pad * 2.0 + n * cw + (n - 1.0) * gap, shadow * 2.0 + pad * 2.0 + title_h + th)
            }
            Some(Mode::Stack { files, .. }) => {
                let n = files.len();
                let cols = n.clamp(1, 4) as f32;
                let rows = n.div_ceil(4).max(1) as f32;
                let cw = 96.0 * s;
                let ch = 104.0 * s;
                let head = 34.0 * s;
                let foot = 40.0 * s;
                let w = shadow * 2.0 + pad * 2.0 + cols.max(3.0) * cw;
                let left = shadow + pad + (w - shadow * 2.0 - pad * 2.0 - cols * cw) / 2.0;
                for i in 0..n {
                    let (c, r) = ((i % 4) as f32, (i / 4) as f32);
                    cells.push(Rect::new(left + c * cw, shadow + pad + head + r * ch, cw, ch));
                }
                let h = shadow * 2.0 + pad * 2.0 + head + rows * ch + foot;
                footer = Some(Rect::new(shadow + pad, h - shadow - pad - foot + 8.0 * s, w - shadow * 2.0 - pad * 2.0, foot - 8.0 * s));
                (w, h)
            }
            Some(Mode::Apps { items, .. }) => {
                let n = items.len();
                let cols = n.clamp(1, 4) as f32;
                let rows = n.div_ceil(4).max(1) as f32;
                let cw = 84.0 * s;
                let ch = 88.0 * s;
                let head = 34.0 * s;
                let w = shadow * 2.0 + pad * 2.0 + cols.max(3.0) * cw;
                let left = shadow + pad + (w - shadow * 2.0 - pad * 2.0 - cols * cw) / 2.0;
                for i in 0..n {
                    let (c, r) = ((i % 4) as f32, (i / 4) as f32);
                    cells.push(Rect::new(left + c * cw, shadow + pad + head + r * ch, cw, ch));
                }
                (w, shadow * 2.0 + pad * 2.0 + head + rows * ch)
            }
            Some(Mode::Tray { apps, outs, ins }) => {
                // compacto como o do Windows: ícones pequenos sem nome, e embaixo
                // as listas de saída de som e microfone (células depois dos apps)
                const COLS: usize = 6;
                let inner = 288.0 * s;
                let w = shadow * 2.0 + pad * 2.0 + inner;
                let x0 = shadow + pad;
                let cw = inner / COLS as f32;
                let ch = 44.0 * s;
                let mut y = shadow + pad + 30.0 * s;
                for i in 0..apps.len() {
                    let (c, r) = ((i % COLS) as f32, (i / COLS) as f32);
                    cells.push(Rect::new(x0 + c * cw, y + r * ch, cw, ch));
                }
                y += apps.len().div_ceil(COLS).max(1) as f32 * ch + 6.0 * s;
                let row = 34.0 * s;
                for list in [outs, ins] {
                    y += 30.0 * s; // divisória + título da seção
                    for _ in list.iter().take(8) {
                        cells.push(Rect::new(x0, y, inner, row));
                        y += row;
                    }
                    if list.is_empty() {
                        y += row;
                    }
                }
                y += 8.0 * s;
                let foot = 30.0 * s;
                footer = Some(Rect::new(x0, y, inner, foot));
                (w, y + foot + pad + shadow)
            }
            Some(Mode::Calendar { events, .. }) => {
                // grade 7×6 e embaixo os eventos (cada um é uma célula clicável)
                let cell = 34.0 * s;
                let head = 40.0 * s;
                let week = 22.0 * s;
                let ev_h = 40.0 * s;
                let w = shadow * 2.0 + pad * 2.0 + cell * 7.0;
                let grid_bottom = shadow + pad + head + week + cell * 6.0;
                let n = events.len().max(1) as f32;
                for (i, _) in events.iter().enumerate() {
                    cells.push(Rect::new(shadow + pad, grid_bottom + 10.0 * s + i as f32 * ev_h, cell * 7.0, ev_h - 4.0 * s));
                }
                (w, grid_bottom + 10.0 * s + n * ev_h + pad + shadow)
            }
            None => return,
        };
        let (wi, hi) = (w.ceil() as i32, h.ceil() as i32);
        if (wi, hi) != p.size {
            let _ = p.r.resize(wi, hi);
            p.size = (wi, hi);
        }
        let x = (cx - wi / 2).clamp(mon.left, (mon.right - wi).max(mon.left));
        let y = top_of_bar - hi + shadow as i32;
        p.pos = (x, y);
        p.cells = cells;
        p.closes = closes;
        p.footer = footer;
        unsafe {
            // abrindo animado: aparece só depois do primeiro quadro (sem o quadro velho)
            let show = if p.fade.is_some_and(|f| f.1 == Anim::In) { SET_WINDOW_POS_FLAGS(0) } else { SWP_SHOWWINDOW };
            let _ = SetWindowPos(p.hwnd, HWND_TOPMOST, x, y, wi, hi, SWP_NOACTIVATE | show);
        }
    }

    /// Transparência e deslocamento (dx, dy) da animação agora, e se acabou.
    fn fade_now(&self) -> (u8, i32, i32, bool) {
        let Some(p) = self.panel.as_ref() else { return (255, 0, 0, true) };
        let Some((t0, anim)) = p.fade else { return (255, 0, 0, true) };
        let s = self.scale;
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        match anim {
            Anim::In => {
                let t = (ms / FADE_IN_MS).min(1.0);
                let e = 1.0 - (1.0 - t).powi(3);
                ((255.0 * e) as u8, 0, (10.0 * s * (1.0 - e)) as i32, t >= 1.0)
            }
            Anim::Out => {
                let t = (ms / FADE_OUT_MS).min(1.0);
                let e = t * t;
                ((255.0 * (1.0 - e)) as u8, 0, (8.0 * s * e) as i32, t >= 1.0)
            }
            Anim::Slide(dx) => {
                let t = (ms / SLIDE_MS).min(1.0);
                let e = 1.0 - (1.0 - t).powi(3);
                (255, (dx as f32 * (1.0 - e)) as i32, 0, t >= 1.0)
            }
        }
    }

    fn fade_step(&mut self) {
        let (a, dx, dy, done) = self.fade_now();
        let hwnd = self.hwnd;
        let Some(p) = self.panel.as_mut() else {
            unsafe {
                let _ = KillTimer(hwnd, T_FADE);
            }
            return;
        };
        let Some((_, anim)) = p.fade else {
            unsafe {
                let _ = KillTimer(hwnd, T_FADE);
            }
            return;
        };
        p.r.fade(p.hwnd, p.pos.0 + dx, p.pos.1 + dy, a);
        // miniaturas do DWM acompanham a transparência
        let live: Vec<isize> = match &p.mode {
            Some(Mode::Peek { thumbs, .. }) => thumbs.clone(),
            _ => Vec::new(),
        };
        for t in live.iter().chain(p.dying.iter()).filter(|t| **t != 0) {
            let props = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_OPACITY, opacity: a, ..Default::default() };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(*t, &props);
            }
        }
        if done {
            p.fade = None;
            unsafe {
                let _ = KillTimer(hwnd, T_FADE);
                if anim == Anim::Out {
                    let _ = ShowWindow(p.hwnd, SW_HIDE);
                    for t in p.dying.drain(..) {
                        let _ = DwmUnregisterThumbnail(t);
                    }
                }
            }
        }
    }

    fn paint_panel(&mut self) {
        let theme = crate::ui::Theme::from(&self.cfg);
        let glass = self.cfg.dock_theme == "vidro";
        let (bg, fg, _, _) = dock::theme_colors(self.theme_name(), theme.bg, theme.fg, 1.0, self.music_col);
        let bg = if glass { [0.12, 0.12, 0.14, 1.0] } else { bg };
        let fg = if glass { [1.0, 1.0, 1.0, 1.0] } else { fg };
        let accent = theme.accent;
        let s = self.scale;
        // ícone do app (para janelas minimizadas)
        let app_icon = match self.panel.as_ref().and_then(|p| p.mode.as_ref()) {
            Some(Mode::Peek { key, .. }) => Some(format!("dock:{key}")),
            _ => None,
        };
        let fade = self.fade_now();
        let icon_src = app_icon.as_ref().and_then(|k| self.apps.iter().find(|a| format!("dock:{}", a.key) == *k)).map(|a| (a.path.clone(), a.wins.first().copied()));
        let Some(p) = self.panel.as_mut() else { return };
        if p.mode.is_none() {
            return;
        }
        if let (Some(k), Some((path, win))) = (app_icon.as_ref(), icon_src) {
            if !p.r.has_image(k) {
                if let Some(b) = (!path.is_empty()).then(|| big_icon(&path, (64.0 * s) as i32)).flatten() {
                    p.r.add_hbitmap(k, b);
                } else if let Some(h) = win.and_then(window_icon) {
                    p.r.add_hicon(k, h);
                } else {
                    p.r.add_marker(k);
                }
            }
        }
        let shadow = 16.0 * s;
        let (w, h) = (p.size.0 as f32, p.size.1 as f32);
        let body = Rect::new(shadow, shadow, w - shadow * 2.0, h - shadow * 2.0);
        let shape = crate::render::Shape { rect: body, top_r: 16.0 * s, bottom_r: 16.0 * s, ear_r: 0.0 };
        p.r.begin();
        p.r.shadow(&shape, 14.0 * s, 0.35);
        p.r.fill_shape(&shape, &crate::render::Fill::Solid([bg[0], bg[1], bg[2], 0.96]));
        let mut thumb_rects: Vec<Option<RECT>> = Vec::new();
        let hover = p.hover;
        match p.mode.as_ref() {
            Some(Mode::Peek { wins, thumbs, .. }) => {
                for (i, ((_, title, iconic), cell)) in wins.iter().zip(&p.cells).enumerate() {
                    let hov = hover == Some(i);
                    if hov {
                        p.r.round_rect(*cell, 10.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    let title_h = 28.0 * s;
                    let tr = Rect::new(cell.x + 8.0 * s, cell.y, cell.w - (if hov { 34.0 } else { 14.0 }) * s, title_h);
                    let t = if title.is_empty() { "Janela".to_string() } else { title.clone() };
                    p.r.text(&t, tr, 12.0 * s, fg, Align::Left, false);
                    if hov {
                        let c = p.closes[i];
                        p.r.circle(c.x + c.w / 2.0, c.y + c.h / 2.0, c.w / 2.0, [0.93, 0.26, 0.24, 0.95]);
                        p.r.text("✕", c, 10.5 * s, [1.0, 1.0, 1.0, 1.0], Align::Center, true);
                    }
                    let area = Rect::new(cell.x + 6.0 * s, cell.y + title_h, cell.w - 12.0 * s, cell.h - title_h - 6.0 * s);
                    let t = thumbs.get(i).copied().unwrap_or(0);
                    let src = if t != 0 && !iconic { unsafe { DwmQueryThumbnailSourceSize(t).ok() } } else { None };
                    match src.filter(|z| z.cx > 0 && z.cy > 0) {
                        Some(z) => {
                            let k = (area.w / z.cx as f32).min(area.h / z.cy as f32);
                            let (dw, dh) = (z.cx as f32 * k, z.cy as f32 * k);
                            let dx = area.x + (area.w - dw) / 2.0;
                            let dy = area.y + (area.h - dh) / 2.0;
                            thumb_rects.push(Some(RECT { left: dx as i32, top: dy as i32, right: (dx + dw) as i32, bottom: (dy + dh) as i32 }));
                        }
                        None => {
                            // minimizada: o ícone grande e um aviso
                            p.r.round_rect(area, 8.0 * s, [fg[0], fg[1], fg[2], 0.06]);
                            let isz = 44.0 * s;
                            if let Some(k) = app_icon.as_deref().filter(|k| p.r.has_image(k)) {
                                p.r.draw_image(k, Rect::new(area.x + (area.w - isz) / 2.0, area.y + area.h / 2.0 - isz * 0.75, isz, isz), 1.0);
                            }
                            p.r.text("Minimizada", Rect::new(area.x, area.y + area.h / 2.0 + isz * 0.35, area.w, 18.0 * s), 11.0 * s, [fg[0], fg[1], fg[2], 0.6], Align::Center, false);
                            thumb_rects.push(None);
                        }
                    }
                }
            }
            Some(Mode::Stack { name, files, .. }) => {
                let head = Rect::new(body.x + 14.0 * s, body.y + 10.0 * s, body.w - 28.0 * s, 26.0 * s);
                p.r.text(name, head, 14.0 * s, fg, Align::Left, true);
                if files.is_empty() {
                    p.r.text("Pasta vazia", Rect::new(body.x, body.y + 50.0 * s, body.w, 30.0 * s), 12.0 * s, [fg[0], fg[1], fg[2], 0.6], Align::Center, false);
                }
                for (i, ((f, label), cell)) in files.iter().zip(&p.cells).enumerate() {
                    if hover == Some(i) {
                        p.r.round_rect(Rect::new(cell.x + 3.0 * s, cell.y + 2.0 * s, cell.w - 6.0 * s, cell.h - 4.0 * s), 10.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    let isz = 56.0 * s;
                    let ir = Rect::new(cell.x + (cell.w - isz) / 2.0, cell.y + 8.0 * s, isz, isz);
                    let k = format!("stack:{}", f.display());
                    if p.r.has_image(&k) {
                        p.r.draw_image(&k, ir, 1.0);
                    } else {
                        p.r.round_rect(ir, 10.0 * s, [fg[0], fg[1], fg[2], 0.15]);
                    }
                    let short: String = if label.chars().count() > 16 { label.chars().take(14).collect::<String>() + "…" } else { label.clone() };
                    p.r.text(&short, Rect::new(cell.x + 2.0 * s, ir.y + isz + 6.0 * s, cell.w - 4.0 * s, 18.0 * s), 10.5 * s, fg, Align::Center, false);
                }
                if let Some(fr) = p.footer {
                    let hov = hover == Some(usize::MAX);
                    p.r.round_rect(fr, fr.h / 2.0, if hov { [accent[0], accent[1], accent[2], 0.9] } else { [fg[0], fg[1], fg[2], 0.10] });
                    p.r.text("Abrir pasta", fr, 12.0 * s, if hov { [1.0, 1.0, 1.0, 1.0] } else { fg }, Align::Center, true);
                }
            }
            Some(Mode::Apps { name, items, .. }) => {
                p.r.text(name, Rect::new(body.x + 16.0 * s, body.y + 10.0 * s, body.w - 32.0 * s, 24.0 * s), 14.0 * s, fg, Align::Center, true);
                for (i, ((nm, path, win), cell)) in items.iter().zip(&p.cells).enumerate() {
                    if hover == Some(i) {
                        p.r.round_rect(Rect::new(cell.x + 3.0 * s, cell.y + 2.0 * s, cell.w - 6.0 * s, cell.h - 4.0 * s), 10.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    let isz = 44.0 * s;
                    let ir = Rect::new(cell.x + (cell.w - isz) / 2.0, cell.y + 8.0 * s, isz, isz);
                    let k = format!("afold:{path}");
                    if p.r.has_image(&k) {
                        p.r.draw_image(&k, ir, 1.0);
                    } else {
                        p.r.round_rect(ir, 10.0 * s, [accent[0], accent[1], accent[2], 0.85]);
                        let ini: String = nm.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                        p.r.text(&ini, ir, 18.0 * s, [1.0, 1.0, 1.0, 1.0], Align::Center, true);
                    }
                    if win.is_some() {
                        p.r.circle(cell.x + cell.w / 2.0, ir.y + isz + 4.0 * s, 2.0 * s, [fg[0], fg[1], fg[2], 0.8]);
                    }
                    let t = fit_text(&mut p.r, nm, cell.w - 6.0 * s, 10.5 * s, false);
                    p.r.text(&t, Rect::new(cell.x + 3.0 * s, ir.y + isz + 8.0 * s, cell.w - 6.0 * s, 18.0 * s), 10.5 * s, fg, Align::Center, false);
                }
            }
            Some(Mode::Tray { apps, outs, ins }) => {
                let dim = [fg[0], fg[1], fg[2], 0.55];
                let x0 = body.x + 12.0 * s;
                let iw = body.w - 24.0 * s;
                p.r.text("Em segundo plano", Rect::new(x0 + 4.0 * s, body.y + 8.0 * s, iw, 22.0 * s), 12.5 * s, fg, Align::Left, true);
                // nome do app sob o mouse no canto do título (os ícones não têm nome)
                if let Some((name, _)) = hover.and_then(|i| apps.get(i)) {
                    let t = fit_text(&mut p.r, name, iw * 0.5, 11.0 * s, false);
                    p.r.text(&t, Rect::new(x0, body.y + 8.0 * s, iw - 4.0 * s, 22.0 * s), 11.0 * s, dim, Align::Right, false);
                }
                if apps.is_empty() {
                    p.r.text("Nenhum app na bandeja", Rect::new(x0, body.y + 30.0 * s, iw, 44.0 * s), 11.5 * s, dim, Align::Center, false);
                }
                for (i, ((name, exe), cell)) in apps.iter().zip(&p.cells).enumerate() {
                    if hover == Some(i) {
                        p.r.round_rect(Rect::new(cell.x + 3.0 * s, cell.y + 3.0 * s, cell.w - 6.0 * s, cell.h - 6.0 * s), 8.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    let isz = 24.0 * s;
                    let ir = Rect::new(cell.x + (cell.w - isz) / 2.0, cell.y + (cell.h - isz) / 2.0, isz, isz);
                    let k = format!("tray:{exe}");
                    if p.r.has_image(&k) {
                        p.r.draw_image(&k, ir, 1.0);
                    } else {
                        p.r.round_rect(ir, 6.0 * s, [accent[0], accent[1], accent[2], 0.85]);
                        let ini: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                        p.r.text(&ini, ir, 12.0 * s, [1.0, 1.0, 1.0, 1.0], Align::Center, true);
                    }
                }
                // saída de som e microfone: linhas com rádio, a escolhida em destaque
                let mut ci = apps.len();
                // mesma conta do layout_panel
                let mut top = body.y + 12.0 * s + 30.0 * s + apps.len().div_ceil(6).max(1) as f32 * 44.0 * s + 6.0 * s;
                for (list, title, glyph) in [(outs, "Saída de som", 0u8), (ins, "Microfone", 1u8)] {
                    top += 30.0 * s;
                    let ty = top - 30.0 * s;
                    top += list.iter().take(8).count().max(1) as f32 * 34.0 * s;
                    let top = ty + 30.0 * s;
                    p.r.round_rect(Rect::new(x0, ty + 4.0 * s, iw, 1.0 * s.max(1.0)), 0.0, [fg[0], fg[1], fg[2], 0.10]);
                    // ícone da seção: alto-falante ou microfone desenhado
                    let (gx, gy) = (x0 + 10.0 * s, ty + 19.0 * s);
                    if glyph == 0 {
                        p.r.round_rect(Rect::new(gx - 5.0 * s, gy - 3.0 * s, 4.0 * s, 6.0 * s), 1.0 * s, dim);
                        p.r.fill_poly(&[(gx - 2.0 * s, gy - 3.0 * s), (gx + 3.0 * s, gy - 7.0 * s), (gx + 3.0 * s, gy + 7.0 * s), (gx - 2.0 * s, gy + 3.0 * s)], dim);
                        p.r.stroke_curve((gx + 5.5 * s, gy - 4.0 * s), (gx + 8.5 * s, gy), (gx + 5.5 * s, gy + 4.0 * s), 1.4 * s, dim);
                    } else {
                        p.r.round_rect(Rect::new(gx - 2.5 * s, gy - 7.0 * s, 5.0 * s, 9.0 * s), 2.5 * s, dim);
                        p.r.stroke_curve((gx - 5.0 * s, gy), (gx, gy + 7.0 * s), (gx + 5.0 * s, gy), 1.4 * s, dim);
                        p.r.round_rect(Rect::new(gx - 0.6 * s, gy + 3.5 * s, 1.2 * s, 4.0 * s), 0.0, dim);
                    }
                    p.r.text(title, Rect::new(x0 + 24.0 * s, ty + 10.0 * s, iw - 24.0 * s, 18.0 * s), 11.5 * s, dim, Align::Left, true);
                    if list.is_empty() {
                        p.r.text("Nenhum aparelho ligado", Rect::new(x0 + 24.0 * s, top, iw, 34.0 * s), 11.5 * s, dim, Align::Left, false);
                    }
                    for o in list.iter().take(8) {
                        let Some(c) = p.cells.get(ci).copied() else { break };
                        let rr = Rect::new(c.x, c.y + 2.0 * s, c.w, c.h - 4.0 * s);
                        if o.default {
                            p.r.round_rect(rr, 8.0 * s, [accent[0], accent[1], accent[2], 0.18]);
                        } else if hover == Some(ci) {
                            p.r.round_rect(rr, 8.0 * s, [fg[0], fg[1], fg[2], 0.08]);
                        }
                        let (rx, ry) = (rr.x + 12.0 * s, rr.y + rr.h / 2.0);
                        if o.default {
                            p.r.circle(rx, ry, 7.0 * s, [accent[0], accent[1], accent[2], 1.0]);
                            p.r.circle(rx, ry, 2.8 * s, [1.0, 1.0, 1.0, 1.0]);
                        } else {
                            p.r.circle(rx, ry, 7.0 * s, [fg[0], fg[1], fg[2], 0.45]);
                            p.r.circle(rx, ry, 5.6 * s, [bg[0], bg[1], bg[2], 1.0]);
                        }
                        let tx = rx + 14.0 * s;
                        let t = fit_text(&mut p.r, &o.name, rr.x + rr.w - tx - 8.0 * s, 12.0 * s, o.default);
                        p.r.text(&t, Rect::new(tx, rr.y, rr.x + rr.w - tx - 8.0 * s, rr.h), 12.0 * s, fg, Align::Left, o.default);
                        ci += 1;
                    }
                }
                if let Some(fr) = p.footer {
                    let hov = hover == Some(usize::MAX);
                    p.r.round_rect(Rect::new(fr.x, fr.y - 4.0 * s, fr.w, 1.0 * s.max(1.0)), 0.0, [fg[0], fg[1], fg[2], 0.10]);
                    p.r.round_rect(Rect::new(fr.x, fr.y + 2.0 * s, fr.w, fr.h - 2.0 * s), 8.0 * s, if hov { [fg[0], fg[1], fg[2], 0.10] } else { [0.0, 0.0, 0.0, 0.0] });
                    p.r.text("Mais opções de som e sistema  ›", Rect::new(fr.x + 10.0 * s, fr.y + 2.0 * s, fr.w - 20.0 * s, fr.h - 2.0 * s), 11.5 * s, if hov { fg } else { dim }, Align::Left, false);
                }
            }
            Some(Mode::Calendar { year, month, today, events }) => {
                let cell = 34.0 * s;
                let (x0, y0) = (body.x + 12.0 * s, body.y + 12.0 * s);
                p.r.text(&format!("{} de {}", MONTHS_LONG[(*month as usize).clamp(1, 12) - 1], year), Rect::new(x0 + 6.0 * s, y0, cell * 7.0, 28.0 * s), 15.0 * s, fg, Align::Left, true);
                let wy = y0 + 40.0 * s;
                for (k, d) in ["D", "S", "T", "Q", "Q", "S", "S"].iter().enumerate() {
                    p.r.text(d, Rect::new(x0 + k as f32 * cell, wy, cell, 20.0 * s), 11.0 * s, [fg[0], fg[1], fg[2], 0.55], Align::Center, true);
                }
                let (days, first) = month_grid(*year, *month);
                let gy = wy + 22.0 * s;
                for day in 1..=days {
                    let idx = first + day - 1;
                    let (c, r) = ((idx % 7) as f32, (idx / 7) as f32);
                    let rc = Rect::new(x0 + c * cell, gy + r * cell, cell, cell);
                    let is_today = day == *today;
                    if is_today {
                        p.r.circle(rc.x + cell / 2.0, rc.y + cell / 2.0, cell * 0.42, [accent[0], accent[1], accent[2], 1.0]);
                    }
                    let col = if is_today { [1.0, 1.0, 1.0, 1.0] } else { fg };
                    p.r.text(&day.to_string(), rc, 12.5 * s, col, Align::Center, is_today);
                }
                if events.is_empty() {
                    let ey = gy + cell * 6.0 + 10.0 * s;
                    p.r.text("Nada na agenda", Rect::new(x0, ey, cell * 7.0, 36.0 * s), 12.0 * s, [fg[0], fg[1], fg[2], 0.55], Align::Center, false);
                }
                for (i, (e, rc)) in events.iter().zip(&p.cells).enumerate() {
                    if hover == Some(i) && !e.link.is_empty() {
                        p.r.round_rect(*rc, 8.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    p.r.round_rect(Rect::new(rc.x + 4.0 * s, rc.y + 7.0 * s, 3.0 * s, rc.h - 14.0 * s), 1.5 * s, [accent[0], accent[1], accent[2], 1.0]);
                    p.r.text(&e.title, Rect::new(rc.x + 14.0 * s, rc.y + 2.0 * s, rc.w - 18.0 * s, rc.h * 0.55), 12.5 * s, fg, Align::Left, true);
                    let when = if e.link.is_empty() { e.when.clone() } else { format!("{} · entrar", e.when) };
                    p.r.text(&when, Rect::new(rc.x + 14.0 * s, rc.y + rc.h * 0.5, rc.w - 18.0 * s, rc.h * 0.45), 10.5 * s, [fg[0], fg[1], fg[2], 0.6], Align::Left, false);
                }
            }
            None => {}
        }
        let _ = p.r.present_alpha(p.hwnd, p.pos.0 + fade.1, p.pos.1 + fade.2, fade.0);
        // as miniaturas de verdade vêm do DWM por cima do painel
        if let Some(Mode::Peek { thumbs, .. }) = p.mode.as_ref() {
            for (t, rc) in thumbs.iter().zip(&thumb_rects) {
                if *t == 0 {
                    continue;
                }
                let props = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                    rcDestination: rc.unwrap_or_default(),
                    rcSource: RECT::default(),
                    opacity: fade.0,
                    fVisible: BOOL::from(rc.is_some()),
                    fSourceClientAreaOnly: BOOL::from(false),
                };
                unsafe {
                    let _ = DwmUpdateThumbnailProperties(*t, &props);
                }
            }
        }
    }

    /// Fecha o painel quando o mouse vai embora (miniaturas) ou clica fora (pilha).
    fn panel_check(&mut self, pt: POINT) {
        if DRAG_OUT.load(Ordering::Relaxed) {
            return;
        }
        let Some(p) = self.panel.as_ref() else { return };
        let Some(mode) = p.mode.as_ref() else { return };
        let inside = |x: i32, y: i32, w: i32, h: i32| pt.x >= x && pt.x < x + w && pt.y >= y && pt.y < y + h;
        let sh = (16.0 * self.scale) as i32;
        // o painel e o vão até a dock
        let in_panel = inside(p.pos.0 + sh, p.pos.1 + sh, p.size.0 - 2 * sh, p.size.1 - sh + (14.0 * self.scale) as i32);
        let top = self.rects.iter().map(|r| r.y).fold(self.bar.y, f32::min);
        let in_dock = inside(self.pos.0 + self.bar.x as i32, self.pos.1 + top as i32, self.bar.w as i32, (self.bar.y + self.bar.h - top) as i32);
        let click = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 || (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0 };
        // bandeja e calendário: só ficam abertos com o mouse neles (ou no botão); somem logo que sai
        let kinds = self.kinds();
        let btn_slot = match mode {
            Mode::Tray { .. } => kinds.iter().position(|k| *k == Kind::Tray),
            Mode::Calendar { .. } => kinds.iter().position(|k| *k == Kind::Clock),
            Mode::Stack { key, .. } | Mode::Apps { key, .. } => self.apps.iter().position(|a| a.key == *key).and_then(|ai| self.slot_of(ai)),
            Mode::Peek { .. } => None,
        };
        if !matches!(mode, Mode::Peek { .. }) {
            let in_btn = btn_slot.and_then(|i| self.rects.get(i)).is_some_and(|r| {
                inside(self.pos.0 + r.x as i32, self.pos.1 + top as i32, r.w as i32, (self.bar.y + self.bar.h - top) as i32)
            });
            if in_panel || in_btn {
                if let Some(p) = self.panel.as_mut() {
                    p.away = None;
                }
                return;
            }
            let since = self.panel.as_mut().map(|p| *p.away.get_or_insert_with(Instant::now));
            if click || since.is_some_and(|t| t.elapsed().as_millis() > 250) {
                self.close_panel();
            }
            return;
        }
        if in_panel || in_dock {
            if let Some(p) = self.panel.as_mut() {
                p.away = None;
            }
            return;
        }
        let since = self.panel.as_mut().map(|p| *p.away.get_or_insert_with(Instant::now));
        if since.is_some_and(|t| t.elapsed().as_millis() > 350) {
            self.close_panel();
        }
    }

    fn panel_hit(&self, x: f32, y: f32) -> Option<usize> {
        let p = self.panel.as_ref()?;
        if p.footer.is_some_and(|f| x >= f.x && x < f.x + f.w && y >= f.y && y < f.y + f.h) {
            return Some(usize::MAX);
        }
        p.cells.iter().position(|c| x >= c.x && x < c.x + c.w && y >= c.y && y < c.y + c.h)
    }

    /// Clique no painel: o que fazer (fora do empréstimo).
    fn panel_click(&mut self, x: f32, y: f32, middle: bool) -> Option<Do> {
        let i = self.panel_hit(x, y)?;
        let p = self.panel.as_mut()?;
        let on_close = p.closes.get(i).is_some_and(|c| x >= c.x && x < c.x + c.w && y >= c.y && y < c.y + c.h);
        let cx = p.pos.0 + p.size.0 / 2;
        match p.mode.as_mut()? {
            Mode::Peek { wins, thumbs, .. } => {
                let (h, _, _) = *wins.get(i)?;
                if middle || on_close {
                    if let Some(t) = thumbs.get(i).copied().filter(|t| *t != 0) {
                        unsafe {
                            let _ = DwmUnregisterThumbnail(t);
                        }
                    }
                    wins.remove(i);
                    thumbs.remove(i);
                    if wins.is_empty() {
                        self.close_panel();
                    } else {
                        p.hover = None;
                        self.layout_panel(cx);
                        self.paint_panel();
                    }
                    return Some(Do::Close(h));
                }
                self.close_panel();
                Some(Do::Activate(h))
            }
            Mode::Stack { dir, files, .. } => {
                let target = if i == usize::MAX { dir.display().to_string() } else { files.get(i)?.0.display().to_string() };
                self.close_panel();
                Some(Do::Open(target))
            }
            Mode::Apps { items, .. } => {
                let (_, path, win) = items.get(i)?.clone();
                self.close_panel();
                Some(match win {
                    Some(h) => Do::Activate(h),
                    None => Do::Launch(path),
                })
            }
            Mode::Tray { apps, outs, ins } => {
                if i == usize::MAX {
                    self.close_panel();
                    return Some(Do::Tray);
                }
                // escolher saída de som ou microfone: troca e continua aberto
                if i >= apps.len() {
                    let k = i - apps.len();
                    let no = outs.len().min(8);
                    let (o, input) = if k < no { (outs.get(k)?.clone(), false) } else { (ins.get(k - no)?.clone(), true) };
                    let ok = if input { crate::audio::set_input(&o.id) } else { crate::audio::set_output(&o.id) };
                    if ok {
                        crate::log(&format!("dock: {} → {}", if input { "microfone" } else { "saída de som" }, o.name));
                    }
                    *outs = crate::audio::outputs();
                    *ins = crate::audio::inputs();
                    self.layout_panel(cx);
                    self.paint_panel();
                    return None;
                }
                let exe = apps.get(i)?.1.clone();
                self.close_panel();
                if is_own_exe(&exe) {
                    return Some(Do::IlhotaMenu);
                }
                // abrir de novo um app de bandeja mostra a janela dele
                Some(Do::Launch(pin_form(&exe)))
            }
            Mode::Calendar { events, .. } => {
                let link = events.get(i)?.link.clone();
                if link.is_empty() {
                    return None;
                }
                self.close_panel();
                Some(Do::Open(link))
            }
        }
    }

    // ---------- soltar arquivos ----------

    /// Arquivo arrastado em (x, y) da tela: aceita? E a janela a trazer para frente (parado 1 s em cima).
    fn file_hover(&mut self, sx: i32, sy: i32) -> (bool, Option<HWND>) {
        let (x, y) = ((sx - self.pos.0) as f32, (sy - self.pos.1) as f32);
        let kinds = self.kinds();
        let slot = dock::hit(&self.rects, &kinds, x, y, &self.bar);
        let ok = slot.and_then(|i| self.app_at(i).map(|ai| (i, ai))).filter(|(_, ai)| {
            let a = &self.apps[*ai];
            !a.leaving && !a.path.is_empty() && !a.spacer()
        });
        self.reveal = true;
        self.left_at = None;
        if let Some(i) = slot.filter(|i| kinds.get(*i) == Some(&Kind::Trash)) {
            self.file_over = Some((i, Instant::now(), true));
            self.mouse = Some((x, y));
            self.kick();
            return (true, None);
        }
        let mut spring = None;
        match ok {
            Some((i, ai)) => {
                let cur = match self.file_over {
                    Some((j, t, sprung)) if j == i => (j, t, sprung),
                    _ => (i, Instant::now(), false),
                };
                let a = &self.apps[ai];
                if !cur.2 && !a.folder && cur.1.elapsed().as_millis() > 1000 && !a.wins.is_empty() {
                    spring = a.wins.first().copied();
                    self.file_over = Some((cur.0, cur.1, true));
                } else {
                    self.file_over = Some(cur);
                }
            }
            None => self.file_over = None,
        }
        self.mouse = Some((x, y));
        self.kick();
        (ok.is_some(), spring)
    }

    /// Soltou arquivos em (x, y) da tela: (caminho do app, é pasta).
    fn file_drop(&mut self, sx: i32, sy: i32) -> Option<(String, bool)> {
        let (x, y) = ((sx - self.pos.0) as f32, (sy - self.pos.1) as f32);
        self.file_over = None;
        self.mouse = None;
        self.kick();
        let kinds = self.kinds();
        let i = dock::hit(&self.rects, &kinds, x, y, &self.bar)?;
        if kinds.get(i) == Some(&Kind::Trash) {
            return Some((RECYCLE.to_string(), false));
        }
        let ai = self.app_at(i)?;
        let a = &mut self.apps[ai];
        if a.leaving || a.path.is_empty() || a.spacer() {
            return None;
        }
        if !a.folder {
            a.launched = Some(Instant::now());
        }
        Some((a.path.clone(), a.folder))
    }
}

enum Do {
    /// O explorador da Ilhota (no lugar do Explorer do Windows).
    Explorer,
    Many(Vec<Do>),
    WinKey(u8),
    TrayPanel,
    Tray,
    /// O menu da Ilhota (o mesmo do ícone na bandeja do Windows).
    IlhotaMenu,
    Calendar,
    Main(usize),
    Launch(String),
    Activate(HWND),
    Minimize(HWND),
    Close(HWND),
    Open(String),
    Stack(usize),
    AppFolder(usize),
}

fn run(d: Do, main: HWND) {
    match d {
        Do::Many(v) => {
            for x in v {
                run(x, main);
            }
        }
        Do::WinKey(k) => win_key(k),
        Do::TrayPanel => {
            with(|d| d.show_tray());
        }
        Do::Tray => {
            if let Some(h) = with(|d| d.hwnd) {
                tray_menu(h);
            }
        }
        Do::Calendar => {
            with(|d| d.show_calendar());
        }
        Do::IlhotaMenu => unsafe {
            let _ = PostMessageW(main, crate::tray::WM_TRAY, WPARAM(0), LPARAM(WM_RBUTTONUP as isize));
        },
        Do::Main(wp) => unsafe {
            let _ = PostMessageW(main, WM_DOCK, WPARAM(wp), LPARAM(0));
        },
        Do::Launch(p) => launch(&p),
        Do::Activate(h) => activate(h),
        Do::Minimize(h) => unsafe {
            let _ = ShowWindow(h, SW_MINIMIZE);
        },
        Do::Close(h) => unsafe {
            let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        Do::Open(t) if Path::new(&t).is_dir() => crate::explorer::open_folder(Path::new(&t), None),
        Do::Open(t) => crate::launcher_sys::open(&t),
        Do::Explorer => crate::explorer::show(),
        Do::Stack(ai) => {
            with(|d| d.show_stack(ai));
        }
        Do::AppFolder(ai) => {
            with(|d| d.show_appfolder(ai));
        }
    }
}

// ---------- o que a ilha manda ----------

/// Notificações e barras de progresso.
pub fn set_status(st: Status) {
    with(|d| {
        if d.status != st {
            d.status = st;
            d.update_spin();
            d.paint();
        }
    });
}

/// Música tocando: app de origem, capa e se está tocando (`app` vazio = nada).
pub fn set_media(app: &str, title: &str, art: Option<Arc<Vec<u8>>>, art_id: u64, playing: bool) {
    with(|d| {
        let new = (!app.is_empty()).then(|| Media { app: app.to_string(), title: title.to_string(), art, art_id, playing });
        let same = match (&d.media, &new) {
            (Some(a), Some(b)) => a.app == b.app && a.title == b.title && a.art_id == b.art_id && a.playing == b.playing && a.art.is_some() == b.art.is_some(),
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        if d.media.is_none() || new.is_none() {
            d.player_slot = None;
        }
        d.media = new;
        let art = d.media.as_ref().and_then(|m| m.art.as_ref().map(|a| (m.art_id, a.clone())));
        d.music_col = match art {
            Some((id, a)) => d.r.art_color(id, &a),
            None => {
                d.r.clear_image();
                None
            }
        };
        d.blur_rect = (-1, 0, 0, 0);
        d.update_spin();
        d.paint();
    });
}

/// Timer/foco/cronômetro da ilha no relógio: (tempo, o quê, fração feita).
pub fn set_timer(t: Option<(String, String, Option<f32>)>) {
    with(|d| {
        if d.timer != t {
            let was = d.focusing();
            d.timer = t;
            if d.focusing() != was {
                // entrou ou saiu do foco: a dock desce ou volta
                d.reveal = false;
                d.kick();
            }
            if !d.anim {
                d.paint();
            }
        }
    });
}

/// Próximos eventos da agenda (para o calendário do relógio).
pub fn set_agenda(list: Vec<Agenda>) {
    with(|d| d.agenda = list);
}

/// "Olha aqui": o app que casa com `hint` (ou tem essa chave) pula na dock.
pub fn nudge(hint: &str) {
    with(|d| {
        let mut any = false;
        for a in d.apps.iter_mut().filter(|a| !a.leaving && !a.focused) {
            if a.key == hint || a.matches(hint) {
                a.attention = Some(Instant::now());
                any = true;
            }
        }
        if any {
            d.kick();
        }
    });
}

/// Download pronto: pula a pilha de Downloads (se fixada) ou o navegador aberto.
pub fn nudge_download(downloads: &str) {
    let key = norm(downloads);
    let target = with(|d| {
        if d.apps.iter().any(|a| a.key == key && !a.leaving) {
            return Some(key.clone());
        }
        d.apps.iter().filter(|a| !a.wins.is_empty() && !a.leaving).find(|a| BROWSERS.contains(&a.stem().as_str())).map(|a| a.key.clone())
    })
    .flatten();
    if let Some(k) = target {
        nudge(&k);
    }
}

/// Navegadores (nome do exe), para a barra dos downloads.
pub const BROWSERS: &[&str] = &["brave", "chrome", "msedge", "firefox", "opera", "vivaldi", "arc"];

/// Chave da dock para uma pasta (a pilha de Downloads).
pub fn folder_key(p: &Path) -> String {
    norm(&p.display().to_string())
}

/// Traz para frente a janela do app que casa com `hint` (nome do app de um aviso).
/// Funciona com ou sem a dock. `true` se achou.
pub fn bring(hint: &str) -> bool {
    let h = fold(hint);
    if h.trim().is_empty() {
        return false;
    }
    let own = unsafe { GetCurrentProcessId() };
    for l in crate::layouts::live_windows() {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(l.hwnd, Some(&mut pid)) };
        if pid == own {
            continue;
        }
        let uwp = l.exe.to_lowercase().ends_with("\\applicationframehost.exe");
        let hit = if uwp {
            app_matches("", &fold(&l.title), &h)
        } else {
            let stem = Path::new(&l.exe).file_stem().map(|s| fold(&s.to_string_lossy())).unwrap_or_default();
            app_matches(&stem, "", &h) || app_matches("", &fold(&app_name(&l.exe)), &h)
        };
        if hit {
            activate(l.hwnd);
            return true;
        }
    }
    false
}

/// Win+N: o app na posição N (só apps, contando do 1).
pub fn open_nth(n: usize) {
    let act = with(|d| {
        // em tela cheia a lista de janelas fica parada: relê para não ativar uma janela que já fechou
        if d.fullscreen {
            d.refresh();
        }
        let slot = d.slots().iter().enumerate().filter(|(_, (k, ai))| *k == Kind::App && ai.is_some_and(|i| !d.apps[i].leaving)).map(|(i, _)| i).nth(n.checked_sub(1)?)?;
        let r = d.click(slot);
        d.kick();
        Some((r?, d.main))
    })
    .flatten();
    if let Some((a, main)) = act {
        run(a, main);
    }
}

// ---------- soltar arquivos (OLE) ----------

#[implement(IDropTarget)]
struct DropT {
    ok: Cell<bool>,
}

impl IDropTarget_Impl for DropT_Impl {
    fn DragEnter(&self, data: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.ok.set(data.is_some_and(crate::shelf::has_files));
        self.DragOver(keys, pt, effect)
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let (ok, spring) = if self.ok.get() { with(|d| d.file_hover(pt.x, pt.y)).unwrap_or((false, None)) } else { (false, None) };
        unsafe { *effect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if let Some(h) = spring {
            activate(h);
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        with(|d| {
            d.file_over = None;
            d.mouse = None;
            d.kick();
        });
        Ok(())
    }

    fn Drop(&self, data: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = if self.ok.get() { data.map(crate::shelf::files_of).unwrap_or_default() } else { Vec::new() };
        let target = with(|d| d.file_drop(pt.x, pt.y)).flatten();
        let ok = target.is_some() && !files.is_empty();
        unsafe { *effect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if let (Some((path, folder)), true) = (target, ok) {
            if path == RECYCLE {
                let hwnd = with(|d| d.hwnd.0 as isize).unwrap_or(0);
                to_trash(files, hwnd);
            } else if folder {
                copy_into(Path::new(&path), &files);
            } else {
                open_with(&path, &files);
            }
        }
        Ok(())
    }
}

/// Menu do botão direito em cima da posição `i`.
/// Menu simples: mostra e devolve o id escolhido (0 = nada).
fn popup(hwnd: HWND, items: &[(usize, &str, bool)]) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        for (id, text, enabled) in items {
            if *id == 0 && text.is_empty() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            } else {
                let _ = AppendMenuW(menu, if *enabled { MF_STRING } else { MF_STRING | MF_GRAYED }, *id, &HSTRING::from(*text));
            }
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        cmd
    }
}

/// Botão da bandeja: atalhos do Windows (a barra de tarefas está escondida).
/// Corta o texto com "…" para caber em `max` pixels.
fn fit_text(r: &mut Renderer, t: &str, max: f32, size: f32, bold: bool) -> String {
    if r.text_width(t, size, bold) <= max {
        return t.to_string();
    }
    let mut v: Vec<char> = t.chars().collect();
    while v.len() > 1 {
        v.pop();
        let c = format!("{}…", v.iter().collect::<String>().trim_end());
        if r.text_width(&c, size, bold) <= max {
            return c;
        }
    }
    "…".into()
}

fn tray_menu(hwnd: HWND) {
    with(|d| d.close_panel());
    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let item = |m: HMENU, id: usize, text: &str, checked: bool| {
            let f = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(m, f, id, &HSTRING::from(text));
        };
        item(menu, 1, "Configurações rápidas (Wi-Fi, som…)", false);
        item(menu, 2, "Notificações e calendário", false);
        item(menu, 3, "Ícones da bandeja do Windows", false);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        item(menu, 4, "Gerenciador de Tarefas", false);
        item(menu, 5, "Configurações de som", false);
        item(menu, 6, "Configurações do Windows", false);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let c = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        c
    };
    match cmd {
        1 => win_key(b'A'),
        2 => win_key(b'N'),
        3 => {
            // mostra a barra do Windows um pouco e pula para os ícones escondidos
            *TRAY_PEEK.lock().unwrap() = Some(Instant::now());
            set_taskbar(false);
            win_key(b'B');
        }
        4 => launch("taskmgr.exe"),
        5 => launch("ms-settings:sound"),
        6 => launch("ms-settings:"),
        _ => {}
    }
}

/// Apps rodando com ícone na bandeja (o Windows guarda a lista em
/// `Control Panel\NotifyIconSettings`): (nome, exe).
fn tray_apps() -> Vec<(String, String)> {
    use windows::core::PWSTR;
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    // caminhos de tudo que está rodando
    let mut running: HashSet<String> = HashSet::new();
    let own = unsafe { GetCurrentProcessId() };
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                if e.th32ProcessID != own {
                    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                        let mut buf = [0u16; 1024];
                        let mut n = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                            running.insert(app_key(&String::from_utf16_lossy(&buf[..n as usize])));
                        }
                        let _ = CloseHandle(h);
                    }
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
    }
    let folder = |g: &str| -> Option<String> {
        let id = match g.to_uppercase().as_str() {
            "{6D809377-6AF0-444B-8957-A3773F02200E}" => FOLDERID_ProgramFilesX64,
            "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}" => FOLDERID_ProgramFilesX86,
            "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}" => FOLDERID_System,
            "{F38BF404-1D43-42F2-9305-67DE0B28FC23}" => FOLDERID_Windows,
            _ => return None,
        };
        crate::explorer::fs::known_folder(&id).map(|p| p.display().to_string())
    };
    let base = r"Control Panel\NotifyIconSettings";
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen = HashSet::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(base), 0, KEY_READ, &mut key).is_err() {
            return out;
        }
        let mut name = [0u16; 256];
        for i in 0.. {
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None).is_err() {
                break;
            }
            let sub = format!("{base}\\{}", String::from_utf16_lossy(&name[..len as usize]));
            let mut buf = [0u16; 1024];
            let mut bytes = (buf.len() * 2) as u32;
            if RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(sub), w!("ExecutablePath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut bytes)).is_err() {
                continue;
            }
            let raw = String::from_utf16_lossy(&buf[..(bytes as usize / 2).saturating_sub(1)]);
            // "{GUID}\pasta\app.exe" → caminho de verdade
            let exe = match raw.strip_prefix('{').and_then(|r| r.split_once('}')) {
                Some((g, rest)) => match folder(&format!("{{{g}}}")) {
                    Some(f) => format!("{f}{rest}"),
                    None => continue,
                },
                None => raw,
            };
            let k = app_key(&exe);
            if !running.contains(&k) || !seen.insert(k) {
                continue;
            }
            let low = exe.to_lowercase();
            if low.ends_with("\\explorer.exe") || low.contains("\\system32\\") || low.contains("ilhota") {
                continue;
            }
            out.push((app_name(&exe), exe));
        }
        let _ = RegCloseKey(key);
    }
    out.sort_by_key(|a| fold(&a.0));
    // a própria Ilhota sempre aparece primeiro (clicar abre o menu dela)
    if let Some(me) = own_exe() {
        out.insert(0, ("Ilhota".into(), me));
    }
    out
}

/// Caminho do exe da Ilhota que está rodando.
fn own_exe() -> Option<String> {
    std::env::current_exe().ok().map(|p| p.display().to_string())
}

fn is_own_exe(exe: &str) -> bool {
    own_exe().is_some_and(|me| app_key(&me) == app_key(exe))
}

/// Fecha à força um app de segundo plano (todos os processos com esse exe).
fn kill_exe(exe: &str) {
    use windows::core::PWSTR;
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let want = app_key(exe);
    let file = Path::new(exe).file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase() == file {
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, e.th32ProcessID) {
                    let mut buf = [0u16; 1024];
                    let mut len = buf.len() as u32;
                    if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok() && app_key(&String::from_utf16_lossy(&buf[..len as usize])) == want {
                        let _ = TerminateProcess(h, 1);
                    }
                    let _ = CloseHandle(h);
                }
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    crate::log(&format!("dock: encerrou {file}"));
}

fn trash_menu(hwnd: HWND) {
    with(|d| d.close_panel());
    let full = trash_has_items();
    match popup(hwnd, &[(1, "Abrir Lixeira", true), (2, "Esvaziar Lixeira…", full)]) {
        1 => launch("shell:RecycleBinFolder"),
        // o Windows pergunta antes de apagar
        2 => unsafe {
            let _ = SHEmptyRecycleBinW(hwnd, PCWSTR::null(), 0);
            let _ = PostMessageW(hwnd, WM_TRASH, WPARAM(0), LPARAM(0));
        },
        _ => {}
    }
}

fn clock_menu(hwnd: HWND) {
    let (focusing, main) = with(|d| (d.focusing(), d.main)).unwrap_or_default();
    let focus = if focusing { "Pausar o foco" } else { "Começar foco (esconde a dock e silencia avisos)" };
    match popup(hwnd, &[(4, focus, true), (1, "Calendário", true), (2, "Notificações e calendário do Windows", true), (3, "Ajustar data e hora", true)]) {
        4 => unsafe {
            let _ = PostMessageW(main, WM_DOCK, WPARAM(9), LPARAM(0));
        },
        1 => {
            with(|d| d.show_calendar());
        }
        2 => win_key(b'N'),
        3 => launch("ms-settings:dateandtime"),
        _ => {}
    }
}

/// O Explorer do Windows fixado, com a opção de usar o nosso ligada.
fn own_explorer(a: &App) -> bool {
    a.stem() == "explorer" && crate::explorer::OWN.load(Ordering::Relaxed)
}

/// Minimiza todas as janelas que não são destas.
fn minimize_others(keep: &[HWND]) {
    let own = unsafe { GetCurrentProcessId() };
    for l in crate::layouts::live_windows() {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(l.hwnd, Some(&mut pid)) };
        if pid != own && !keep.contains(&l.hwnd) {
            unsafe {
                let _ = ShowWindow(l.hwnd, SW_MINIMIZE);
            }
        }
    }
    if let Some(h) = keep.first() {
        activate(*h);
    }
}

/// Fecha à força os processos destas janelas (o app travou).
fn force_close(wins: &[HWND]) {
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    let own = unsafe { GetCurrentProcessId() };
    let mut done = HashSet::new();
    for w in wins {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(*w, Some(&mut pid)) };
        if pid == 0 || pid == own || !done.insert(pid) {
            continue;
        }
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
        crate::log(&format!("dock: forçou fechar o processo {pid}"));
    }
}

/// Liga/desliga a prévia ao vivo do Windows (só a janela `target` aparece).
fn live_preview(on: bool, target: HWND, keep: HWND) {
    unsafe {
        let Ok(dwm) = GetModuleHandleW(w!("dwmapi.dll")) else { return };
        // DwmpActivateLivePreview (sem nome, ordinal 113) — o mesmo que a barra de tarefas usa
        let Some(f) = GetProcAddress(dwm, windows::core::PCSTR(113usize as *const u8)) else { return };
        let f: unsafe extern "system" fn(BOOL, HWND, HWND, u32, usize) -> windows::core::HRESULT = std::mem::transmute(f);
        let _ = f(BOOL::from(on), target, keep, 1, 0);
    }
}

/// Ações rápidas do app: (rótulo, programa, argumentos).
/// Programa que o Windows usa para abrir arquivos `.ext` (minúsculas).
fn assoc_exe(ext: &str) -> Option<String> {
    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_NONE, ASSOCSTR_EXECUTABLE};
    let mut buf = [0u16; 520];
    let mut n = buf.len() as u32;
    unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, &HSTRING::from(format!(".{ext}")), PCWSTR::null(), windows::core::PWSTR(buf.as_mut_ptr()), &mut n).ok().ok()? };
    let s = String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1).min(buf.len())]);
    (!s.is_empty()).then(|| norm(&s))
}

/// Arquivos abertos há pouco (pasta Recentes do Windows) que abrem com `exe`.
fn recent_for(exe: &str, max: usize) -> Vec<PathBuf> {
    let Some(dir) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Recent")) else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut lnks: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    lnks.sort_by(|a, b| b.0.cmp(&a.0));
    let want = norm(exe);
    let mut by_ext: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for (_, l) in lnks.into_iter().take(80) {
        // "relatorio.docx.lnk": a extensão vem do nome (sem abrir o atalho)
        let stem = l.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let Some(ext) = Path::new(&stem).extension().map(|x| x.to_string_lossy().to_lowercase()) else { continue };
        let ok = *by_ext.entry(ext.clone()).or_insert_with(|| assoc_exe(&ext).is_some_and(|e| e == want));
        if !ok {
            continue;
        }
        let Some(t) = lnk_target(&l.display().to_string()).filter(|t| Path::new(t).is_file()) else { continue };
        let t = PathBuf::from(t);
        if !out.contains(&t) {
            out.push(t);
        }
        if out.len() >= max {
            break;
        }
    }
    out
}

fn quick_actions(stem: &str, path: &str) -> Vec<(String, String, String)> {
    let mut v = Vec::new();
    let private = match stem {
        "msedge" => Some("--inprivate"),
        "firefox" => Some("-private-window"),
        "chrome" | "brave" | "vivaldi" | "opera" | "arc" => Some("--incognito"),
        _ => None,
    };
    if let Some(flag) = private {
        let label = if stem == "msedge" { "Nova janela InPrivate" } else { "Nova janela anônima" };
        v.push((label.to_string(), path.to_string(), flag.to_string()));
        v.push(("Nova janela".to_string(), path.to_string(), if stem == "firefox" { "-new-window" } else { "--new-window" }.to_string()));
    }
    if stem == "explorer" {
        for (name, id) in [("Downloads", &FOLDERID_Downloads), ("Documentos", &FOLDERID_Documents), ("Imagens", &FOLDERID_Pictures), ("Área de Trabalho", &FOLDERID_Desktop)] {
            if let Some(p) = crate::explorer::fs::known_folder(id) {
                v.push((name.to_string(), "explorer.exe".to_string(), format!("\"{}\"", p.display())));
            }
        }
    }
    v
}

fn context_menu(hwnd: HWND, i: usize) {
    match with(|d| d.kinds().get(i).copied()).flatten() {
        Some(Kind::Trash) => return trash_menu(hwnd),
        Some(Kind::Tray) => return tray_menu(hwnd),
        Some(Kind::Clock) => return clock_menu(hwnd),
        Some(Kind::Desktop) => return,
        Some(Kind::App) if with(|d| d.app_at(i).is_some_and(|ai| d.apps[ai].appfolder())).unwrap_or(false) => {
            with(|d| d.close_panel());
            let key = with(|d| d.app_at(i).map(|ai| d.apps[ai].key.clone())).flatten().unwrap_or_default();
            match popup(hwnd, &[(1, "Abrir pasta", true), (2, "Desfazer pasta", true)]) {
                1 => {
                    with(|d| {
                        if let Some(ai) = d.apps.iter().position(|a| a.key == key) {
                            d.show_appfolder(ai);
                        }
                    });
                }
                2 => {
                    with(|d| d.folder_dissolve(&key));
                }
                _ => {}
            }
            return;
        }
        Some(Kind::Space) => {
            with(|d| d.close_panel());
            if popup(hwnd, &[(1, "Remover espaçador", true)]) == 1 {
                with(|d| {
                    if let Some(ai) = d.app_at(i) {
                        d.apps.remove(ai);
                        d.save_pins();
                        d.place();
                        d.kick();
                    }
                });
            }
            return;
        }
        _ => {}
    }
    // monta com a dock emprestada, mostra o menu sem ela
    let Some((main, info, pinned_all, extra, open_apps)) = with(|d| {
        d.close_panel();
        let app = d.app_at(i).filter(|ai| !d.apps[*ai].leaving).map(|ai| {
            let a = &d.apps[ai];
            (a.name.clone(), a.path.clone(), a.pinned, a.wins.clone(), a.folder)
        });
        let extra = d.app_at(i).map(|ai| {
            let a = &d.apps[ai];
            let music = d.media.as_ref().is_some_and(|m| a.matches(&m.app));
            (a.stem(), music, a.media_playing(d.media.as_ref()), !a.group.is_empty(), a.name.clone())
        });
        let open_apps: Vec<String> = d.apps.iter().filter(|a| !a.wins.is_empty() && !a.path.is_empty() && a.group.is_empty() && !a.leaving).map(|a| a.path.clone()).collect();
        (d.main, app, d.cfg.dock_apps.clone(), extra, open_apps)
    }) else {
        return;
    };
    const QUICK: usize = 20;
    const PLAY: usize = 40;
    const NEXT: usize = 41;
    const PREV: usize = 42;
    const LOCATE: usize = 43;
    const GROUP_NEW: usize = 44;
    const GROUP_DEL: usize = 45;
    const SPACE: usize = 46;
    const MIN_OTHERS: usize = 47;
    const KILL: usize = 48;
    let hung = with(|d| d.app_at(i).is_some_and(|ai| d.apps[ai].hung)).unwrap_or(false);
    const RECENT: usize = 60;
    let app_exe = with(|d| d.app_at(i).map(|ai| d.apps[ai].exe.clone())).flatten().unwrap_or_default();
    let recent = if app_exe.is_empty() || app_exe.ends_with(r"\explorer.exe") { Vec::new() } else { recent_for(&app_exe, 6) };
    let quick = match (&info, &extra) {
        (Some((_, path, _, _, false)), Some((stem, ..))) if !path.is_empty() => quick_actions(stem, path),
        _ => Vec::new(),
    };
    const NEW: usize = 1;
    const PIN: usize = 2;
    const CLOSE: usize = 3;
    const SETTINGS: usize = 4;
    const LAUNCHER: usize = 5;
    const PIN_DL: usize = 6;
    const PIN_DOCS: usize = 7;
    let downloads = crate::explorer::fs::known_folder(&FOLDERID_Downloads).map(|p| p.display().to_string());
    let documents = crate::explorer::fs::known_folder(&FOLDERID_Documents).map(|p| p.display().to_string());
    let has = |p: &Option<String>| p.as_ref().is_some_and(|p| pins(&pinned_all).iter().any(|x| norm(x) == norm(p)));
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let add = |id: usize, text: &str, enabled: bool| {
            let flags = if enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
            let _ = AppendMenuW(menu, flags, id, &HSTRING::from(text));
        };
        match &info {
            Some((name, path, pinned, wins, folder)) => {
                add(0, name, false);
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                if !path.is_empty() {
                    add(NEW, if *folder { "Abrir pasta" } else if wins.is_empty() { "Abrir" } else { "Abrir nova janela" }, true);
                    add(PIN, if *pinned { "Desafixar da dock" } else { "Fixar na dock" }, true);
                }
                if !wins.is_empty() {
                    add(CLOSE, &if wins.len() == 1 { "Fechar".to_string() } else { format!("Fechar {} janelas", wins.len()) }, true);
                }
            }
            None => add(LAUNCHER, "Abrir o lançador", true),
        }
        if !quick.is_empty() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            for (k, (label, _, _)) in quick.iter().enumerate() {
                add(QUICK + k, label, true);
            }
        }
        if !recent.is_empty() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(0, "Recentes", false);
            for (k, f) in recent.iter().enumerate() {
                let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                add(RECENT + k, &format!("    {name}"), true);
            }
        }
        if let Some((_, true, playing, _, _)) = &extra {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(PLAY, if *playing { "Pausar" } else { "Tocar" }, true);
            add(NEXT, "Próxima música", true);
            add(PREV, "Música anterior", true);
        }
        if let Some((_, path, _, _, false)) = &info {
            if Path::new(path).is_file() {
                add(LOCATE, "Abrir local do arquivo", true);
            }
        }
        if extra.as_ref().is_some_and(|e| e.3) {
            add(GROUP_DEL, "Remover grupo", true);
        }
        if let Some((_, _, pinned, wins, _)) = &info {
            if !wins.is_empty() {
                add(MIN_OTHERS, "Minimizar as outras janelas", true);
            }
            if hung {
                add(KILL, "Forçar fechar (não está respondendo)", true);
            }
            if *pinned {
                add(SPACE, "Adicionar espaçador depois", true);
            }
        }
        if info.is_none() && open_apps.len() >= 2 {
            add(GROUP_NEW, "Novo grupo com os apps abertos", true);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        if downloads.is_some() && !has(&downloads) {
            add(PIN_DL, "Fixar a pilha de Downloads", true);
        }
        if documents.is_some() && !has(&documents) {
            add(PIN_DOCS, "Fixar a pilha de Documentos", true);
        }
        add(SETTINGS, "Configurações da dock", true);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        let pin_path = |path: &str| {
            if path.is_empty() {
                return;
            }
            let (mut cfg, _) = crate::config::load();
            // já fixado (qualquer versão / forma)? tira; senão fixa na forma que não quebra
            let k = app_key(path);
            let cur = pins(&cfg.dock_apps);
            cfg.dock_apps = match cur.iter().find(|x| app_key(x) == k || norm(x) == norm(path)) {
                Some(x) => toggle_pin(&cfg.dock_apps, &x.clone()),
                None => toggle_pin(&cfg.dock_apps, &pin_form(path)),
            };
            if crate::settings::save(&cfg, &["dock_apps"]).is_ok() {
                with(|d| {
                    d.cfg.dock_apps = cfg.dock_apps.clone();
                    d.refresh();
                    d.place();
                    d.paint();
                });
                let _ = PostMessageW(main, WM_DOCK, WPARAM(3), LPARAM(0));
            }
        };
        match (cmd, info) {
            (NEW, Some((_, path, _, _, _))) if Path::new(&path).file_stem().is_some_and(|s| s.eq_ignore_ascii_case("explorer")) && crate::explorer::OWN.load(Ordering::Relaxed) => run(Do::Explorer, main),
            (NEW, Some((_, path, _, _, _))) => {
                with(|d| {
                    if let Some(ai) = d.app_at(i) {
                        d.apps[ai].launched = Some(Instant::now());
                        d.kick();
                    }
                });
                launch(&path);
            }
            (PIN, Some((_, path, _, _, _))) => pin_path(&path),
            (CLOSE, Some((_, _, _, wins, _))) => {
                for w in wins {
                    let _ = PostMessageW(w, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            (PIN_DL, _) => pin_path(downloads.as_deref().unwrap_or_default()),
            (PIN_DOCS, _) => pin_path(documents.as_deref().unwrap_or_default()),
            (SETTINGS, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(2), LPARAM(0));
            }
            (LAUNCHER, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(1), LPARAM(0));
            }
            (PLAY, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(4), LPARAM(0));
            }
            (NEXT, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(5), LPARAM(0));
            }
            (PREV, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(6), LPARAM(0));
            }
            (LOCATE, Some((_, path, _, _, _))) => {
                let p = Path::new(&path);
                crate::explorer::open_folder(p.parent().unwrap_or(p), Some(p));
            }
            (GROUP_NEW, _) | (GROUP_DEL, _) => {
                let (mut cfg, _) = crate::config::load();
                let mut gs = groups(&cfg.dock_groups);
                if cmd == GROUP_NEW {
                    let n = (1..).find(|n| !gs.iter().any(|g| g.0 == format!("Grupo {n}"))).unwrap_or(1);
                    gs.push((format!("Grupo {n}"), open_apps.clone()));
                } else if let Some((.., name)) = &extra {
                    gs.retain(|g| g.0 != *name);
                }
                cfg.dock_groups = gs.iter().map(|(n, l)| format!("{n} = {}", l.join(", "))).collect::<Vec<_>>().join("; ");
                if crate::settings::save(&cfg, &["dock_groups"]).is_ok() {
                    with(|d| {
                        d.cfg.dock_groups = cfg.dock_groups.clone();
                        d.refresh();
                        d.place();
                        d.paint();
                    });
                    let _ = PostMessageW(main, WM_DOCK, WPARAM(3), LPARAM(0));
                }
            }
            (MIN_OTHERS, Some((_, _, _, wins, _))) => minimize_others(&wins),
            (KILL, Some((_, _, _, wins, _))) => force_close(&wins),
            (SPACE, _) => {
                with(|d| {
                    if let Some(ai) = d.app_at(i) {
                        d.apps.insert(ai + 1, App::new(format!("spacer:new{}", d.apps.len()), "-".into(), String::new(), true));
                        d.save_pins();
                        d.reorder = true;
                        d.refresh();
                        d.place();
                        d.kick();
                    }
                });
            }
            (k, _) if (RECENT..RECENT + recent.len()).contains(&k) => {
                crate::launcher_sys::open(&recent[k - RECENT].display().to_string());
            }
            (k, _) if (QUICK..QUICK + quick.len()).contains(&k) => {
                let (_, prog, args) = &quick[k - QUICK];
                if prog == "explorer.exe" {
                    crate::explorer::open_folder(Path::new(args.trim_matches('"')), None);
                } else {
                    launch_args(prog, args);
                }
            }
            _ => {}
        }
    }
}

fn xy(l: LPARAM) -> (f32, f32) {
    ((l.0 & 0xffff) as i16 as f32, ((l.0 >> 16) & 0xffff) as i16 as f32)
}

fn track_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
    unsafe {
        let _ = TrackMouseEvent(&mut tme);
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let shell = SHELL_MSG.load(Ordering::Relaxed);
    if shell != 0 && msg == shell {
        // janela piscando pedindo atenção: o app pula
        const HSHELL_FLASH: usize = 0x8006;
        if wp.0 == HSHELL_FLASH {
            let h = HWND(lp.0 as _);
            with(|d| {
                if let Some(a) = d.apps.iter_mut().find(|a| a.wins.contains(&h) && !a.focused) {
                    if a.attention.is_none_or(|t| t.elapsed().as_secs_f32() > 4.0) {
                        a.attention = Some(Instant::now());
                        d.kick();
                    }
                }
            });
        } else {
            SetTimer(hwnd, T_SOON, 80, None);
        }
        return LRESULT(0);
    }
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            with(|d| {
                if d.mouse.is_none() {
                    track_leave(hwnd);
                }
                d.mouse = Some((x, y));
                d.left_at = None;
                if d.drag.is_some() {
                    d.drag_move(x, y);
                } else {
                    let kinds = d.kinds();
                    let slot = dock::hit(&d.rects, &kinds, x, y, &d.bar);
                    d.update_player(x, y, slot);
                    if slot != d.hover_slot {
                        d.hover_slot = slot;
                        let ai = slot.and_then(|i| d.app_at(i));
                        let peeking = d.panel.as_ref().is_some_and(|p| matches!(p.mode, Some(Mode::Peek { .. })));
                        match ai {
                            // já mostrando miniaturas: troca na hora
                            Some(ai) if peeking && !d.apps[ai].wins.is_empty() && !d.apps[ai].folder => d.show_peek(ai),
                            _ => {
                                if peeking && ai.is_some_and(|ai| d.apps[ai].wins.is_empty() || d.apps[ai].folder) {
                                    d.close_panel();
                                }
                                let _ = KillTimer(hwnd, T_PEEK);
                                // o disco da música mostra o mini player, não as miniaturas
                                if d.cfg.dock_peek && ai.is_some() && d.player_slot.is_none() {
                                    SetTimer(hwnd, T_PEEK, 450, None);
                                }
                            }
                        }
                    }
                }
                d.kick();
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(|d| {
                if d.drag.as_ref().is_some_and(|x| x.active) {
                    return;
                }
                // ainda em cima do mini player (ex.: borda da pílula): não fecha
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                if d.player_hit((pt.x - d.pos.0) as f32, (pt.y - d.pos.1) as f32).is_some() {
                    track_leave(hwnd);
                    return;
                }
                d.mouse = None;
                d.pressed = None;
                d.hover_slot = None;
                d.player_slot = None;
                let _ = KillTimer(hwnd, T_PEEK);
                d.kick();
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            with(|d| {
                if d.player_hit(x, y).is_some() {
                    return;
                }
                let kinds = d.kinds();
                d.pressed = dock::hit(&d.rects, &kinds, x, y, &d.bar);
                let _ = KillTimer(hwnd, T_PEEK);
                if let Some(ai) = d.pressed.and_then(|i| d.app_at(i)).filter(|ai| !d.apps[*ai].leaving && d.apps[*ai].group.is_empty()) {
                    d.drag = Some(Drag { ai, start: (x, y), active: false, out: false, changed: false, merge: None });
                    SetCapture(hwnd);
                }
                d.paint();
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            let act = with(|d| {
                if let Some(b) = d.player_hit(x, y) {
                    // ⏮ ⏯ ⏭
                    return (b.map(|b| Do::Main(match b { 0 => 6, 1 => 4, _ => 5 })), d.main);
                }
                let dragged = d.drag.as_ref().is_some_and(|x| x.active);
                d.drag_end();
                let was = d.pressed.take();
                let r = if dragged {
                    None
                } else {
                    let kinds = d.kinds();
                    let at = dock::hit(&d.rects, &kinds, x, y, &d.bar);
                    let r = at.filter(|i| Some(*i) == was).and_then(|i| d.click(i));
                    // clique fecha as miniaturas (a pilha abre/fecha no próprio clique)
                    if !matches!(r, Some(Do::Stack(_) | Do::AppFolder(_) | Do::TrayPanel | Do::Calendar)) {
                        d.close_panel();
                    }
                    r
                };
                d.kick();
                (r, d.main)
            });
            if let Some((Some(a), main)) = act {
                run(a, main);
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with(|d| {
                if d.drag.as_ref().is_some_and(|x| !x.active) && HWND(lp.0 as _) != hwnd {
                    d.drag = None;
                }
            });
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            // meio: abre outra janela do app
            let (x, y) = xy(lp);
            let path = with(|d| {
                let kinds = d.kinds();
                let i = dock::hit(&d.rects, &kinds, x, y, &d.bar)?;
                let ai = d.app_at(i)?;
                if own_explorer(&d.apps[ai]) {
                    return Some("::explorer".to_string());
                }
                let a = &mut d.apps[ai];
                (!a.path.is_empty() && !a.spacer() && !a.leaving).then(|| {
                    a.launched = Some(Instant::now());
                    a.path.clone()
                })
            })
            .flatten();
            if let Some(p) = path {
                with(|d| d.kick());
                if p == "::explorer" {
                    run(Do::Explorer, HWND::default());
                } else {
                    launch(&p);
                }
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
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as i16 as i32;
            let (sx, sy) = xy(lp);
            let act = with(|d| {
                let (x, y) = (sx - d.pos.0 as f32, sy - d.pos.1 as f32);
                let kinds = d.kinds();
                let i = dock::hit(&d.rects, &kinds, x, y, &d.bar)?;
                // setinha da bandeja: volume geral (a ilha mostra a barra)
                if kinds.get(i) == Some(&Kind::Tray) {
                    return Some(Do::Main(8));
                }
                let ai = d.app_at(i)?;
                let a = &d.apps[ai];
                if a.leaving || !a.group.is_empty() {
                    return None;
                }
                let music = d.media.as_ref().is_some_and(|m| a.matches(&m.app));
                if a.wins.len() >= 2 && !music {
                    // várias janelas: a roda passa por elas
                    let fg = GetAncestor(GetForegroundWindow(), GA_ROOTOWNER);
                    let n = a.wins.len();
                    let cur = a.wins.iter().position(|w| *w == fg);
                    let next = match cur {
                        Some(p) if delta < 0 => (p + 1) % n,
                        Some(p) => (p + n - 1) % n,
                        None => 0,
                    };
                    return Some(Do::Activate(a.wins[next]));
                }
                // senão: volume do app
                let hint = if music { d.media.as_ref().map(|m| m.app.clone()).unwrap_or_default() } else if !a.exe.is_empty() { a.exe.clone() } else if a.path.is_empty() { a.name.clone() } else { a.path.clone() };
                *WHEEL_APP.lock().unwrap() = hint;
                Some(Do::Main(7))
            })
            .flatten();
            match act {
                Some(Do::Main(n @ (7 | 8))) => {
                    let main = with(|d| d.main).unwrap_or_default();
                    let _ = PostMessageW(main, WM_DOCK, WPARAM(n), LPARAM(delta as isize));
                }
                Some(a) => run(a, HWND::default()),
                None => {}
            }
            LRESULT(0)
        }
        WM_TRASH => {
            with(|d| {
                d.trash_seen = None;
                if d.check_trash() {
                    d.paint();
                }
            });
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
                    // tela cheia primeiro: é barato e decide o resto do tique
                    let (plan, back) = with(|d| {
                        d.ticks += 1;
                        let back = d.update_fullscreen() && !d.fullscreen;
                        (tick_plan(d.ticks, d.fullscreen, back), back)
                    })
                    .unwrap_or((tick_plan(0, false, false), false));
                    // bandeja: a barra do Windows aparece um pouco (enquanto o mouse estiver nela)
                    let peek = *TRAY_PEEK.lock().unwrap();
                    if let Some(t) = peek {
                        let over = taskbars().first().is_some_and(|b| {
                            let (mut rc, mut pt) = (RECT::default(), POINT::default());
                            GetWindowRect(*b, &mut rc).is_ok() && GetCursorPos(&mut pt).is_ok() && pt.y >= rc.top - 8 && pt.x >= rc.left && pt.x < rc.right
                        });
                        if over {
                            *TRAY_PEEK.lock().unwrap() = Some(Instant::now());
                        } else if t.elapsed().as_secs() >= 12 {
                            *TRAY_PEEK.lock().unwrap() = None;
                            if with(|d| d.cfg.dock_hide_taskbar).unwrap_or(false) {
                                set_taskbar(true);
                            }
                        }
                    } else if plan.taskbar && TASKBAR_HIDDEN.load(Ordering::Relaxed) {
                        // o Explorer às vezes mostra a barra de novo (reiniciou, mudou a tela)
                        set_taskbar(true);
                    }
                    if plan.work {
                        with(|d| {
                            let files = d.cfg.dock_files && crate::explorer::is_open() != d.files_open;
                            d.files_open = crate::explorer::is_open();
                            let tick = d.tick_clock() | d.check_trash() | d.sample_load() | d.update_stacks() | files;
                            // voltou da tela cheia: lugar e desenho de novo (ficaram parados)
                            if (plan.windows && d.refresh()) || back {
                                d.place();
                                d.paint();
                            } else if tick && !d.anim {
                                d.paint();
                            }
                            d.update_spin();
                        });
                    }
                }
                T_FADE => {
                    with(|d| d.fade_step());
                }
                T_LIVE => {
                    let _ = KillTimer(hwnd, T_LIVE);
                    with(|d| d.start_live());
                }
                T_GENIE => {
                    if !with(|d| d.genie_frame()).unwrap_or(false) {
                        let _ = KillTimer(hwnd, T_GENIE);
                    }
                }
                T_MERGE => {
                    let _ = KillTimer(hwnd, T_MERGE);
                    with(|d| d.paint());
                }
                T_SOON => {
                    let _ = KillTimer(hwnd, T_SOON);
                    with(|d| {
                        // trocou o foco: entra/sai da tela cheia na hora. Escondida, a lista
                        // de janelas espera (ao sair da tela cheia ela é relida inteira).
                        let changed = d.update_fullscreen();
                        if d.fullscreen {
                            return;
                        }
                        if d.refresh() || changed {
                            d.place();
                            d.update_spin();
                            d.paint();
                        }
                    });
                }
                T_EDGE => {
                    with(|d| d.edge_check());
                }
                T_PEEK => {
                    let _ = KillTimer(hwnd, T_PEEK);
                    with(|d| {
                        if d.drag.as_ref().is_some_and(|x| x.active) || d.pressed.is_some() || d.mouse.is_none() {
                            return;
                        }
                        if let Some(ai) = d.hover_slot.and_then(|i| d.app_at(i)) {
                            if !d.apps[ai].folder {
                                d.show_peek(ai);
                                d.kick();
                            }
                        }
                    });
                }
                T_SPIN => {
                    with(|d| {
                        let dt = d.spin_last.elapsed().as_secs_f32().min(0.2);
                        d.spin_last = Instant::now();
                        if d.media.as_ref().is_some_and(|m| m.playing) {
                            // uma volta a cada 10 s
                            d.spin = (d.spin + dt * std::f32::consts::TAU / 10.0) % std::f32::consts::TAU;
                        }
                        if !d.anim {
                            d.paint();
                        }
                    });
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
                if let Some(p) = d.panel.as_mut() {
                    p.r.set_scale(d.scale);
                }
                d.close_panel();
                d.tried.clear();
                d.blur_rect = (-1, 0, 0, 0);
                d.place();
                d.paint();
            });
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            with(|d| {
                let hit = d.panel_hit(x, y);
                let Some(p) = d.panel.as_mut() else { return };
                p.away = None;
                if p.hover != hit {
                    if p.hover.is_none() {
                        track_leave(hwnd);
                    }
                    p.hover = hit;
                    d.paint_panel();
                    d.live_hover(hit);
                }
            });
            // arrastar um arquivo da pilha para fora
            let out = with(|d| {
                let (i, sx, sy) = d.panel_press?;
                if wp.0 & 1 == 0 {
                    d.panel_press = None;
                    return None;
                }
                if ((x - sx).powi(2) + (y - sy).powi(2)).sqrt() < 6.0 * d.scale {
                    return None;
                }
                d.panel_press = None;
                match d.panel.as_ref()?.mode.as_ref()? {
                    Mode::Stack { dir, files, .. } => Some((dir.clone(), files.get(i)?.0.clone())),
                    _ => None,
                }
            })
            .flatten();
            if let Some((dir, file)) = out {
                DRAG_OUT.store(true, Ordering::Relaxed);
                crate::explorer::dnd::drag_out(hwnd, &dir, &[file]);
                DRAG_OUT.store(false, Ordering::Relaxed);
                with(|d| d.close_panel());
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            with(|d| {
                let hit = d.panel_hit(x, y).filter(|i| *i != usize::MAX);
                let stack = matches!(d.panel.as_ref().and_then(|p| p.mode.as_ref()), Some(Mode::Stack { .. }));
                d.panel_press = hit.filter(|_| stack).map(|i| (i, x, y));
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(|d| {
                d.stop_live();
                let _ = KillTimer(d.hwnd, T_LIVE);
                let Some(p) = d.panel.as_mut() else { return };
                p.hover = None;
                if p.mode.is_some() {
                    d.paint_panel();
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = xy(lp);
            // app dentro de uma pasta de apps
            let member = with(|d| {
                let i = d.panel_hit(x, y)?;
                match d.panel.as_ref()?.mode.as_ref()? {
                    Mode::Apps { key, items, .. } => items.get(i).map(|it| (key.clone(), it.0.clone(), it.1.clone())),
                    _ => None,
                }
            })
            .flatten();
            if let Some((key, name, path)) = member {
                let dock = with(|d| d.hwnd).unwrap_or(hwnd);
                match popup(dock, &[(1, &format!("Abrir {name}"), true), (2, "Tirar da pasta", true)]) {
                    1 => launch(&path),
                    2 => {
                        with(|d| d.folder_remove(&key, &path));
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            let target = with(|d| {
                let i = d.panel_hit(x, y)?;
                match d.panel.as_ref()?.mode.as_ref()? {
                    Mode::Tray { apps, .. } => apps.get(i).cloned(),
                    _ => None,
                }
            })
            .flatten();
            if target.as_ref().is_some_and(|(_, e)| is_own_exe(e)) {
                with(|d| d.close_panel());
                let main = with(|d| d.main).unwrap_or(hwnd);
                run(Do::IlhotaMenu, main);
                return LRESULT(0);
            }
            if let Some((name, exe)) = target {
                let dock = with(|d| d.hwnd).unwrap_or(hwnd);
                match popup(dock, &[(1, &format!("Abrir {name}"), true), (2, "Forçar encerrar", true)]) {
                    1 => launch(&pin_form(&exe)),
                    2 => {
                        kill_exe(&exe);
                        with(|d| d.close_panel());
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let (x, y) = xy(lp);
            let act = with(|d| {
                d.panel_press = None;
                d.stop_live();
                (d.panel_click(x, y, msg == WM_MBUTTONUP), d.main)
            });
            if let Some((Some(a), main)) = act {
                run(a, main);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn genie_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe extern "system" fn blur_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        // fundo transparente: o desfoque aparece
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let _ = FillRect(dc, &ps.rcPaint, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            let _ = EndPaint(hwnd, &ps);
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
    fn tick_plan_normal() {
        // fora da tela cheia: o trabalho leve todo tique, as janelas a cada 3
        let p: Vec<TickPlan> = (1..=6).map(|n| tick_plan(n, false, false)).collect();
        assert!(p.iter().all(|t| t.work && t.taskbar));
        assert_eq!(p.iter().map(|t| t.windows).collect::<Vec<_>>(), [false, false, true, false, false, true]);
        // acabou de sair da tela cheia: relê tudo na hora
        assert_eq!(tick_plan(1, false, true), TickPlan { taskbar: true, work: true, windows: true });
    }

    #[test]
    fn tick_plan_fullscreen() {
        // tela cheia: nada de trabalho; a barra do Windows só de vez em quando
        let p: Vec<TickPlan> = (1..=10).map(|n| tick_plan(n, true, false)).collect();
        assert!(p.iter().all(|t| !t.work && !t.windows));
        assert_eq!(p.iter().filter(|t| t.taskbar).count(), 2);
        assert!(tick_plan(5, true, false).taskbar && !tick_plan(4, true, false).taskbar);
    }

    #[test]
    fn covers_monitor_rect() {
        let mon = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        assert!(covers_monitor(&mon, &mon));
        // jogo com borda passando um pouco da tela
        assert!(covers_monitor(&RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, &mon));
        // janela maximizada (sobra a barra) não é tela cheia
        assert!(!covers_monitor(&RECT { left: 0, top: 0, right: 1920, bottom: 1040 }, &mon));
        // outro monitor
        let second = RECT { left: 1920, top: 0, right: 3840, bottom: 1080 };
        assert!(!covers_monitor(&mon, &second));
        // monitor ainda não lido (vazio): nunca é tela cheia
        assert!(!covers_monitor(&mon, &RECT::default()));
    }

    #[test]
    fn pin_list() {
        let s = toggle_pin("", r"C:\Apps\Code.exe");
        let s = toggle_pin(&s, r"C:\Program Files\Google\Chrome\chrome.exe");
        assert_eq!(pins(&s).len(), 2);
        let s = toggle_pin(&s, r"c:\apps\code.EXE");
        assert_eq!(pins(&s), vec![r"C:\Program Files\Google\Chrome\chrome.exe".to_string()]);
        assert_eq!(norm(r#""C:/A/B.exe""#), r"c:\a\b.exe");
    }

    #[test]
    fn app_folders() {
        let p = folder_pin("Jogos", &[r"C:\Games\a.exe".to_string(), r"shell:AppsFolder\X_1!App".to_string()]);
        assert_eq!(p, r"@Jogos>C:\Games\a.exe>shell:AppsFolder\X_1!App");
        let (n, items) = folder_parse(&p).unwrap();
        assert_eq!(n, "Jogos");
        assert_eq!(items.len(), 2);
        // o nome não quebra o formato
        assert_eq!(folder_parse(&folder_pin("A>B|C", &[])).unwrap().0, "A B C");
        assert!(folder_parse(r"C:\x.exe").is_none());
        assert_eq!(pin_form(&p), p);
        // fica dentro da lista de fixados sem se misturar
        let list = format!(r"C:\a.exe|{p}|C:\b.exe");
        assert_eq!(pins(&list).len(), 3);
    }

    #[test]
    fn store_pins() {
        let old = r"C:\Program Files\WindowsApps\Claude_18.35363.0.0_x64__pzs8sxrjxfjjc\app\claude.exe";
        let new = r"C:\Program Files\WindowsApps\Claude_18.35363.2.0_x64__pzs8sxrjxfjjc\app\Claude.exe";
        assert_eq!(appx_family(old).as_deref(), Some("Claude_pzs8sxrjxfjjc"));
        // versões diferentes e a forma "shell:" são o mesmo app
        assert_eq!(app_key(old), app_key(new));
        assert_eq!(app_key(r"shell:AppsFolder\Claude_pzs8sxrjxfjjc!Claude"), app_key(new));
        assert_eq!(app_key(r"C:\Apps\Code.exe"), r"c:\apps\code.exe");
        assert_eq!(appx_family(r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.310.2586.0_x64__zpdnekdrzrea0\Spotify.exe").as_deref(), Some("SpotifyAB.SpotifyMusic_zpdnekdrzrea0"));
        // "İ" (2 → 3 bytes) e "K" do Kelvin (3 → 1) mudam de tamanho no to_lowercase: o corte
        // não pode desalinhar (antes caía no meio da letra e entrava em pânico)
        assert_eq!(appx_family("shell:AppsFolder\\\u{212A}_x!App").as_deref(), Some("\u{212A}_x"));
        assert_eq!(appx_family("C:\\Users\\\u{130}\\WindowsApps\\ã_1.0_x64__pub\\a.exe").as_deref(), Some("ã_pub"));
        let sem_manifesto = std::env::temp_dir().join("\u{130}\\WindowsApps\\ã_1.0_x64__pub\\a.exe").display().to_string();
        assert_eq!(appx_shell_path(&sem_manifesto), None);
        let man = r#"<Applications><Application Id="Claude" Executable="app\Claude.exe" EntryPoint="x"><Application Id="SshAskpass" Executable="app\ssh.exe">"#;
        assert_eq!(manifest_app_id(man, r"app\claude.exe").as_deref(), Some("Claude"));
        assert_eq!(manifest_app_id(man, r"app\ssh.exe").as_deref(), Some("SshAskpass"));
        assert_eq!(manifest_app_id(man, "outro.exe").as_deref(), Some("Claude"));
        let mut a = App::new("appx:spotifyab.spotifymusic_zpdnekdrzrea0".into(), String::new(), "Spotify".into(), true);
        assert_eq!(a.stem(), "spotifymusic");
        a.exe = r"c:\program files\windowsapps\spotifyab.spotifymusic_1_x64__z\spotify.exe".into();
        assert_eq!(a.stem(), "spotify");
        // pasta de versão nova (Discord: app-1.0.x)
        let dir = std::env::temp_dir().join("ilhota-repair-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("app-1.0.9200")).unwrap();
        std::fs::write(dir.join("app-1.0.9200").join("Discord.exe"), "x").unwrap();
        let gone = dir.join("app-1.0.9187").join("Discord.exe").display().to_string();
        assert_eq!(repair_path(&gone), Some(dir.join("app-1.0.9200").join("Discord.exe").display().to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extras() {
        let g = groups(r"Trabalho = code, C:\Apps\chrome.exe; Jogos=steam|discord ; vazio = ; =x");
        assert_eq!(g.len(), 2);
        assert_eq!(g[0], ("Trabalho".to_string(), vec!["code".to_string(), r"C:\Apps\chrome.exe".to_string()]));
        assert_eq!(g[1].1, vec!["steam", "discord"]);
        assert_eq!(clock_text(9, 5, 4, 4, 12, None), "9:05\nqui, 4 dez");
        assert_eq!(clock_text(18, 42, 0, 1, 1, Some(87)), "18:42\n1 jan · 87%");
        // dezembro de 2026 começa numa terça; fevereiro de 2028 tem 29 dias
        assert_eq!(month_grid(2026, 12), (31, 2));
        assert_eq!(month_grid(2028, 2).0, 29);
        assert_eq!(month_grid(2026, 2), (28, 0));
        assert_eq!(quick_actions("msedge", "e.exe")[0].2, "--inprivate");
        assert_eq!(quick_actions("firefox", "f.exe")[0].2, "-private-window");
        assert!(quick_actions("spotify", "s.exe").is_empty());
        assert_eq!(title_count("(3) WhatsApp"), 3);
        assert_eq!(title_count("[12] Caixa de entrada - Gmail"), 12);
        assert_eq!(title_count("(99+) Discord"), 99);
        assert_eq!(title_count("(beta) App"), 0);
        assert_eq!(title_count("Spotify"), 0);
        let mut a = App::new(r"c:\x\chrome.exe".into(), String::new(), "Chrome".into(), false);
        assert_eq!(a.load(), 0.0);
        a.cpu = 0.6;
        assert_eq!(a.load(), 0.6);
        a.cpu = 0.0;
        a.ram = 4096;
        assert_eq!(a.load(), 0.5);
    }

    #[test]
    fn matching_names() {
        let spotify = App::new(r"c:\users\x\appdata\roaming\spotify\spotify.exe".into(), String::new(), "Spotify".into(), false);
        assert!(spotify.matches("Spotify.exe"));
        assert!(spotify.matches("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(!spotify.matches("chrome"));
        let wa = App::new("uwp:whatsapp".into(), String::new(), "WhatsApp".into(), false);
        assert!(wa.matches("WhatsApp"));
        let chrome = App::new(r"c:\program files\google\chrome\application\chrome.exe".into(), String::new(), "Google Chrome".into(), false);
        assert!(chrome.matches("Google Chrome"));
        assert!(!chrome.matches(""));
        assert_eq!(abgr([1.0, 0.0, 0.0, 1.0], 1.0), 0xFF00_00FF);
        let dir = std::env::temp_dir().join("ilhota-dock-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "1").unwrap();
        std::fs::write(dir.join("b.crdownload"), "1").unwrap();
        std::fs::write(dir.join("desktop.ini"), "1").unwrap();
        let r = recent_files(&dir, 12);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].1, "a.txt");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
