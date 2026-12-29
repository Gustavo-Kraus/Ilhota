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

pub(crate) mod apps;
mod arrastar;
mod desenho;
mod ilha;
mod janela;
mod lista;
mod menus;
mod painel;
mod vidro;

pub use apps::{pins, toggle_pin};
// fora de `apps` só os testes usam: o caminho `dock_win::` continua valendo
#[allow(unused_imports)]
pub use apps::{appx_family, manifest_app_id};
pub use ilha::{bring, folder_key, nudge, nudge_download, open_nth, set_agenda, set_media, set_status, set_timer, BROWSERS};
use apps::{activate, app_key, app_name, big_icon, copy_into, file_image, folder_parse, folder_pin, launch, launch_args, lnk_target, norm, open_with, pin_form, recent_files, repair_path, to_trash, trash_has_items, trash_icon, win_key, window_icon, window_title};
use arrastar::DropT;
use janela::{blur_proc, genie_proc, panel_proc, proc_};
use menus::{confirma_forcar, context_menu, fit_text, is_own_exe, kill_exe, live_preview, own_explorer, popup, tray_apps, tray_menu};
use vidro::{make_blur, Glass};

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
    /// Fixado: `folder` e `existe` vêm do disco e são reaproveitados até `CHECA_PIN` (rede offline trava a UI).
    checado: Option<Instant>,
    existe: bool,
}

/// Quanto tempo vale a checagem do caminho fixado no disco.
const CHECA_PIN: std::time::Duration = std::time::Duration::from_secs(15);

impl App {
    /// Pasta de apps (como no celular): o clique mostra os apps dela.
    fn appfolder(&self) -> bool {
        self.path.starts_with('@')
    }

    fn new(key: String, path: String, name: String, pinned: bool) -> App {
        App { key, path, name, pinned, folder: false, wins: Vec::new(), launched: None, attention: None, focused: false, cur: 1.0, appear: 1.0, leaving: false, group: Vec::new(), newest: None, title_badge: 0, hung: false, cpu: 0.0, ram: 0, exe: String::new(), checado: None, existe: false }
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
    // hint curto ("e", "a") não pode casar com qualquer nome que tenha essa letra
    (stem.len() >= 3 && hint.contains(stem)) || (name.len() >= 3 && (hint.contains(name) || (hint.len() >= 3 && name.contains(hint))))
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
    /// Índice atual em `apps` (resolvido pela `key`, que não muda durante o arrasto).
    ai: usize,
    key: String,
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
    /// Membros de grupo fora da dock (e quando foi checado): o disco não é tocado a cada quadro.
    extra: Vec<String>,
    extra_em: Option<Instant>,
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

pub(crate) fn center_in(rc: &RECT, mon: &RECT) -> bool {
    let (cx, cy) = ((rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2);
    cx >= mon.left && cx < mon.right && cy >= mon.top && cy < mon.bottom
}

/// A janela de cima (ordem Z) que aparece em `mon`, ignorando as da Ilhota, as escondidas e
/// as "sempre no topo" pequenas (sobreposições). Serve quando o foco está em outra tela:
/// o vídeo em tela cheia continua lá, mesmo sem ser a janela da frente.
pub fn top_window_on(mon: &RECT) -> Option<HWND> {
    struct Busca {
        mon: RECT,
        pid: u32,
        achou: Option<HWND>,
    }
    unsafe extern "system" fn cada(h: HWND, lp: LPARAM) -> BOOL {
        let b = &mut *(lp.0 as *mut Busca);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
        let mut rc = RECT::default();
        if pid == b.pid || !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || ex & WS_EX_TOOLWINDOW.0 != 0 || cloaked != 0 || GetWindowRect(h, &mut rc).is_err() {
            return true.into();
        }
        let m = &b.mon;
        // pelo centro: janela maximizada na tela vizinha passa 8 px (borda invisível) para esta
        if !center_in(&rc, m) || (ex & WS_EX_TOPMOST.0 != 0 && !covers_monitor(&rc, m)) {
            return true.into();
        }
        let mut cls = [0u16; 32];
        let n = GetClassNameW(h, &mut cls);
        if ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&String::from_utf16_lossy(&cls[..n.max(0) as usize]).as_str()) {
            return true.into();
        }
        b.achou = Some(h);
        false.into()
    }
    let mut b = Busca { mon: *mon, pid: unsafe { GetCurrentProcessId() }, achou: None };
    unsafe {
        let _ = EnumWindows(Some(cada), LPARAM(&mut b as *mut Busca as isize));
    }
    b.achou
}

/// A janela que decide a tela cheia em `mon`: a da frente se estiver nesta tela; senão a de cima dela.
pub fn deciding_window(mon: &RECT) -> HWND {
    unsafe {
        let fg = GetForegroundWindow();
        let mut rc = RECT::default();
        let aqui = !fg.is_invalid() && GetWindowRect(fg, &mut rc).is_ok() && center_in(&rc, mon);
        if aqui {
            fg
        } else {
            top_window_on(mon).unwrap_or(fg)
        }
    }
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
        // a fonte só é lida na criação: sem isso, trocar a fonte exigia reiniciar
        d.r.set_font(&cfg.font_family);
        if let Some(p) = d.panel.as_mut() {
            p.r.set_font(&cfg.font_family);
        }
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
            // desliga a prévia ao vivo antes de destruir o painel (ela usa o hwnd dele)
            d.stop_live();
            if let Some(p) = d.panel.take() {
                // miniaturas do painel atual e as que ainda estão na animação de saída
                let live: &[isize] = match &p.mode {
                    Some(Mode::Peek { thumbs, .. }) => thumbs,
                    _ => &[],
                };
                for t in live.iter().chain(p.dying.iter()).filter(|t| **t != 0) {
                    let _ = DwmUnregisterThumbnail(*t);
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
        // sem destruir, a janela invisível ficaria viva (e se acumularia a cada mudança de config)
        let r = match Renderer::new(10, 10, scale, &cfg.font_family) {
            Ok(r) => r,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };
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
            extra: Vec::new(),
            extra_em: None,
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
            clock: String::new(),
            agenda: Vec::new(),
            player_slot: None,
            fit: 1.0,
            genie: None,
            timer: None,
            live: None,
            cpu_prev: std::collections::HashMap::new(),
            load_at: None,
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
            let _ = ShowWindowAsync(h, SW_MINIMIZE);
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

#[cfg(test)]
mod tests {
    use super::*;
    use super::apps::appx_shell_path;
    use super::menus::quick_actions;
    use super::vidro::abgr;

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
        // maximizada na tela da direita (caso real): a borda invisível entra 8 px aqui, mas não é desta tela
        assert!(!center_in(&RECT { left: 1912, top: -8, right: 3294, bottom: 776 }, &mon));
        assert!(center_in(&mon, &mon));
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
        // dica de uma letra (ex.: "e" de um aviso) não pode casar com qualquer app que tenha essa letra
        assert!(!chrome.matches("e"));
        assert!(!spotify.matches("e"));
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

#[cfg(test)]
mod diag {
    use super::*;
    fn info(h: HWND) -> String {
        unsafe {
            let mut cls = [0u16; 64];
            let n = GetClassNameW(h, &mut cls);
            let mut t = [0u16; 80];
            let tn = GetWindowTextW(h, &mut t);
            let mut rc = RECT::default();
            let _ = GetWindowRect(h, &mut rc);
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let style = GetWindowLongW(h, GWL_STYLE) as u32;
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            format!("{:?} pid={pid} cls={} title='{}' rc=({},{},{},{}) caption={} topmost={}", h.0, String::from_utf16_lossy(&cls[..n.max(0) as usize]), String::from_utf16_lossy(&t[..tn.max(0) as usize]), rc.left, rc.top, rc.right, rc.bottom, style & WS_CAPTION.0 == WS_CAPTION.0, ex & WS_EX_TOPMOST.0 != 0)
        }
    }
    /// `cargo test --release tela_cheia_ao_vivo -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn tela_cheia_ao_vivo() {
        unsafe {
            let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(primary, &mut mi);
            let m = mi.rcMonitor;
            println!("principal ({},{},{},{})", m.left, m.top, m.right, m.bottom);
            let mut last = String::new();
            for _ in 0..90 {
                let fg = GetForegroundWindow();
                let d = deciding_window(&m);
                let mut rc = RECT::default();
                let _ = GetWindowRect(d, &mut rc);
                let s = format!("frente: {}\n  decide: {} cobre={} quns={:?}", info(fg), info(d), covers_monitor(&rc, &m), SHQueryUserNotificationState().map(|q| q.0));
                if s != last {
                    println!("{s}");
                    last = s;
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
    }
}
