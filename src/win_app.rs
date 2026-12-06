use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::Instant;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_LAST_WRITE};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime};
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject, INFINITE};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP};
use windows::Win32::UI::Shell::{ShellExecuteW, SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
use windows::Win32::UI::WindowsAndMessaging::*;

use config::Config;
use media::{Cmd, Media, NowPlaying};
use render::Renderer;
use stats::Sampler;
use ui::{Action, OsdKind, Tab, Theme};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_FOREGROUND: u32 = WM_APP + 3;
const WM_CONFIG_CHANGED: u32 = WM_APP + 4;
/// wparam = tecla virtual de volume capturada pelo gancho.
const WM_VOLKEY: u32 = WM_APP + 5;
const HOTKEY_EXPLORER: i32 = 1;
const HOTKEY_LAUNCHER: i32 = 2;
const HOTKEY_OCR: i32 = 3;
const HOTKEY_COLOR: i32 = 4;
const HOTKEY_AUDIO: i32 = 5;
/// O índice do lançador terminou de montar.
const WM_LAUNCH_INDEX: u32 = WM_APP + 68;
const WM_CLIPBOARDUPDATE: u32 = 0x031D;
/// Algo mudou no celular (KDE Connect).
const WM_PHONE: u32 = WM_APP + 69;
const WM_UPDATE: u32 = WM_APP + 70;

const T_HOVER: usize = 2;
const T_LEAVE: usize = 3;
const T_TICK: usize = 4; // 1 s enquanto aberta: recursos + progresso da música
const T_CONFIG: usize = 5;
const T_MINUTE: usize = 6;
const T_FG_RECHECK: usize = 7;
const T_MARQUEE: usize = 8;
const T_OSD: usize = 9;
const T_LYRIC: usize = 10;
const T_FOCUS: usize = 11;
const T_REMIND: usize = 12;
const T_SAVE: usize = 13;
const T_GAME: usize = 14;
const T_CLAUDE: usize = 15;
const T_TRANSFER: usize = 17;
const T_QUICK: usize = 18;
const T_ACTIVITY: usize = 19;
const T_FACE: usize = 20;
const T_CAPTURE: usize = 22; // tenta ler a captura de novo (o recorte demora a soltar a imagem)
const T_CALL: usize = 21; // 1 s durante uma chamada (tempo na ilha fechada)
const T_LAYOUT: usize = 23; // layout de janelas: arruma de novo o que acabou de abrir
const T_PICKER: usize = 24; // conta-gotas esquecido aberto: fecha sozinho
/// Rodízio da ilha fechada: tempo da música e tempo do Claude.
const CLAUDE_MUSIC_MS: u32 = 7000;
const CLAUDE_SHOW_MS: u32 = 4500;

/// Valor animado de `from` para `to`.
#[derive(Clone, Copy)]
struct Tween {
    value: f32,
    from: f32,
    to: f32,
    start: Instant,
    active: bool,
    spring: bool,
}

impl Tween {
    fn new(v: f32, spring: bool) -> Self {
        Tween { value: v, from: v, to: v, start: Instant::now(), active: false, spring }
    }
    /// Devolve true se começou a animar.
    fn go(&mut self, to: f32) -> bool {
        if (self.to - to).abs() < f32::EPSILON && (self.active || (self.value - to).abs() < 0.001) {
            return false;
        }
        self.from = self.value;
        self.to = to;
        self.start = Instant::now();
        self.active = true;
        true
    }
    fn step(&mut self, dur: f32) {
        if !self.active {
            return;
        }
        let t = (self.start.elapsed().as_secs_f32() / dur.max(0.001)).min(1.0);
        let e = if self.spring && self.to > self.from { ease_out_back(t) } else { ease_out_cubic(t) };
        self.value = self.from + (self.to - self.from) * e;
        if t >= 1.0 {
            self.value = self.to;
            self.active = false;
        }
    }
}

struct App {
    hwnd: HWND,
    shadow_hwnd: HWND,
    cfg: Config,
    theme: Theme,
    r: Renderer,
    sr: Renderer,
    media: Media,
    now: Option<NowPlaying>,
    sampler: Sampler,
    open: Tween,
    mix: Tween,
    // pop-up de volume / brilho
    audio: Option<audio::Audio>,
    osd: Tween,
    osd_kind: OsdKind,
    osd_value: f32,
    osd_muted: bool,
    osd_glyph: char,
    osd_title: String,
    osd_sub: String,
    kb_hook: HHOOK,
    // Bluetooth, rede, notificações
    sys: sys::Sys,
    sys_state: sys::State,
    tab: Tab,
    /// Aba sugerida pelo último aviso (abrir a ilha logo depois vai direto para ela).
    tab_hint: Option<(Tab, Instant)>,
    notif_scroll: usize,
    // etapa 3
    weather: weather::WeatherHandle,
    weather_now: Option<weather::Weather>,
    lyr: lyrics::LyricsHandle,
    lyrics_now: Option<lyrics::Lyrics>,
    lyrics_mix: Tween,
    /// Ilha fechada mostrando o Claude (alterna com a música).
    claude_mix: Tween,
    /// Conversas do Claude Code trabalhando agora.
    claude_sess: Vec<ClaudeSess>,
    /// Vez do Claude no rodízio com a música.
    claude_turn: bool,
    /// Largura da ilha fechada (segue o texto, animada) e a que cabe a música.
    fit_w: Tween,
    music_w: f32,
    privacy: privacy::Privacy,
    in_use: privacy::InUse,
    shelf_items: Vec<std::path::PathBuf>,
    shelf_hover: bool,
    /// Apertou num item da prateleira (pode virar arrasto).
    shelf_press: Option<(ui::Action, POINT)>,
    /// Arrasto pronto para começar (fora do empréstimo do App).
    shelf_drag: Option<Vec<std::path::PathBuf>>,
    transfer_w: transfer::Watch,
    transfers: Vec<transfer::Transfer>,
    batteries: battery::Batteries,
    bat_list: Vec<battery::Dev>,
    /// Aparelhos que acabaram de conectar: o aviso ganha a bateria quando ela chegar.
    bat_connect: Vec<(String, Instant)>,
    bat_minutes: u32,
    timer_end: Option<Instant>,
    timer_paused: Option<u32>,
    timer_min: u32,
    sw_start: Option<Instant>,
    sw_acc: std::time::Duration,
    spotify: spotify::Spotify,
    spot: spotify::State,
    github: github::GitHub,
    gh_running: Vec<github::Run>,
    /// Atividades ao vivo: a lista compartilhada com a API e a cópia desenhada.
    acts: activity::Shared,
    act_list: Vec<activity::Activity>,
    /// Animações vivas rodando (no relógio de quadros).
    live_on: bool,
    live_last: Instant,
    frames: frames::Frames,
    live_start: Instant,
    eq: [f32; 3],
    /// Quadro só do conteúdo (a forma não mudou: sombra fica como está).
    skip_shadow: bool,
    cal: gcal::Calendar,
    cal_state: gcal::CalState,
    /// Avisos já mostrados: "id@instante".
    reminded: std::collections::HashSet<String>,
    /// Lembrete escolhido na Ilhota por evento: id → (minutos antes, repetir a cada).
    event_reminders: std::collections::HashMap<String, (u32, u32)>,
    api_q: Option<api::Queue>,
    focus_total: u32,
    /// Termina neste instante (rodando).
    focus_end: Option<Instant>,
    /// Segundos restantes quando pausado.
    focus_paused: Option<u32>,
    /// Pomodoro: o timer da vez é a pausa.
    focus_break: bool,
    /// Ciclos de foco concluídos (para a pausa longa).
    focus_done: u32,
    // painel de configurações
    set_view: settings::View,
    set_mix: Tween,
    /// 0 = aberta compacta (música), 1 = grande (aba com lista).
    size_mix: Tween,
    /// Janela no tamanho grande (painel aberto ou animando).
    set_big: bool,
    dragging: Option<u16>,
    /// Arrastando a ilha para outro lugar.
    mv: Option<MoveDrag>,
    /// O aviso na tela é do Claude (clique abre a janela dele).
    claude_notice: bool,
    /// Placar do time.
    football: football::Handle,
    discord: discord::Handle,
    discord_st: discord::State,
    football_now: Option<football::Match>,
    quotes: quotes::Handle,
    quotes_now: Vec<quotes::Quote>,
    home: home::Handle,
    home_now: Vec<home::Entity>,
    /// A próxima captura vira texto (OCR).
    ocr_pending: bool,
    ocr_result: std::sync::Arc<std::sync::Mutex<Option<std::result::Result<String, String>>>>,
    /// Resposta do Claude: (pergunta, resposta).
    ask_result: std::sync::Arc<std::sync::Mutex<Option<(String, std::result::Result<String, String>)>>>,
    /// Conta-gotas aberto: a janela invisível que pega o clique.
    picker: Option<HWND>,
    /// Cor no ícone do aviso (conta-gotas).
    swatch: Option<[f32; 4]>,
    /// Layout de janelas: (nome, passadas que faltam).
    layout_pass: Option<(String, u8)>,
    water_at: Option<Instant>,
    eyes_at: Option<Instant>,
    /// Vídeo em tela cheia: ilha fechada vira só o rostinho.
    video: bool,
    /// Placa de vídeo fora do jogo (aberta quando precisa).
    nvml: Option<gputemp::Nvml>,
    nvml_tried: bool,
    temps: Option<ui::Temps>,
    /// Último aviso de GPU quente (não repete em 10 min).
    temp_alert_at: Option<Instant>,
    /// Quando a Ilhota abriu.
    born: Instant,
    /// Uso do lançador e recentes do Windows.
    learn: launcher::Learn,
    /// O aviso na tela abre isto ao ser clicado (link da reunião, download pronto).
    notice_open: Option<String>,
    /// Aviso de notificação de um app: clicar traz a janela dele para frente.
    notice_app: Option<String>,
    pending_save: Vec<&'static str>,
    compose: Option<ui::Compose>,
    /// Lançador aberto (Alt+Espaço).
    launcher: Option<launcher::State>,
    indexer: launcher_sys::Indexer,
    /// Atalho do lançador que conseguiu registrar.
    launcher_key_text: String,
    /// Últimos textos copiados (só na memória).
    clips: Vec<String>,
    /// Celular (KDE Connect): serviço, cópia do estado e resposta sendo escrita.
    phone: Option<phone::Phone>,
    phone_devs: Vec<phone::Device>,
    phone_name: String,
    /// (aparelho, id da resposta, índice da notificação, texto, cursor)
    phone_reply: Option<(String, String, usize, String, usize)>,
    /// Mixer (aba Controles): chave de cada linha (vazio = sistema) e o que desenhar.
    mixer_keys: Vec<String>,
    mixer_rows: Vec<ui::MixerRow>,
    notes: notes::Store,
    /// Escrevendo nota nova: (texto, cursor).
    note_edit: Option<(String, usize)>,
    /// Usando o PC sem parar desde quando (para o lembrete de pausa).
    active_since: Option<Instant>,
    /// Último aviso de chuva (um por chuva, no máximo a cada 3 h).
    rain_alerted: Option<Instant>,
    /// Velocidade da rede (lida só com a ilha aberta).
    net: netspeed::Meter,
    /// Chamada em andamento: (app, desde quando).
    call: Option<(String, Instant)>,
    mic_muted: bool,
    /// Carregador na última leitura (para animar ao ligar).
    ac_online: Option<bool>,
    /// Captura pedida: esperando a imagem chegar na área de transferência.
    capture_pending: Option<Instant>,
    capture_tries: u8,
    /// Ticks seguidos com o mouse fora da ilha aberta (vigia do fechar).
    outside_ticks: u8,
    /// Lançador: cotações e traduções buscadas na internet.
    online: std::sync::Arc<std::sync::Mutex<Online>>,
    /// Atualização pelos Releases do GitHub (só na cópia instalada).
    updater: Option<update::Updater>,
    /// O aviso na tela é o de atualização pronta: clicar instala.
    update_notice: Option<std::path::PathBuf>,
    /// Atalho registrado agora (para saber quando a config mudou).
    hotkey_text: String,
    autostart: bool,
    /// Jogo em tela cheia na frente: a ilha vira a faixa de FPS.
    game: Option<Game>,
    // título rolando
    marquee_start: Option<Instant>,
    marquee_len: f32, // largura do texto + espaço (px)
    // ponteiro
    tracking: bool,
    hovering: bool,
    /// Rostinho da ilha fechada.
    face: face::Face,
    groove: face::Groove,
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

// O gancho de teclado roda na thread da UI, mas guardamos o alvo em atômicos para
// ele não precisar tocar no estado do App (tem que responder em microssegundos).
static HOOK_HWND: AtomicIsize = AtomicIsize::new(0);
static HOOK_ON: AtomicBool = AtomicBool::new(false);
/// Win+1…9 da dock ligado no gancho.
static HOOK_DOCK: AtomicBool = AtomicBool::new(false);
/// Win+E abre o nosso explorador.
static HOOK_EXPLORER: AtomicBool = AtomicBool::new(false);
const WM_WIN_E: u32 = WM_APP + 90;

unsafe extern "system" fn kb_hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && HOOK_EXPLORER.load(Ordering::Relaxed) {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        let m = wp.0 as u32;
        if k.vkCode == 0x45 && (m == WM_KEYDOWN || m == WM_SYSKEYDOWN) && k.flags.0 & LLKHF_INJECTED.0 == 0 {
            use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, GetAsyncKeyState, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
            let down = |v: VIRTUAL_KEY| (GetAsyncKeyState(v.0 as i32) as u16 & 0x8000) != 0;
            if (down(VK_LWIN) || down(VK_RWIN)) && !down(VK_SHIFT) && !down(VK_CONTROL) && !down(VK_MENU) {
                let h = HOOK_HWND.load(Ordering::Relaxed);
                let _ = PostMessageW(HWND(h as _), WM_WIN_E, WPARAM(0), LPARAM(0));
                keybd_event(0xE8, 0, Default::default(), 0);
                keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                return LRESULT(1);
            }
        }
    }
    if code == HC_ACTION as i32 && HOOK_DOCK.load(Ordering::Relaxed) {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        let vk = k.vkCode as u16;
        let m = wp.0 as u32;
        // Win+1…9: abre o app da posição N da dock (no lugar da barra do Windows)
        if (0x31..=0x39).contains(&vk) && (m == WM_KEYDOWN || m == WM_SYSKEYDOWN) && k.flags.0 & LLKHF_INJECTED.0 == 0 {
            use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, GetAsyncKeyState, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
            let down = |v: VIRTUAL_KEY| (GetAsyncKeyState(v.0 as i32) as u16 & 0x8000) != 0;
            if (down(VK_LWIN) || down(VK_RWIN)) && !down(VK_SHIFT) && !down(VK_CONTROL) && !down(VK_MENU) {
                let h = HOOK_HWND.load(Ordering::Relaxed);
                let _ = PostMessageW(HWND(h as _), dock_win::WM_DOCK, WPARAM(100 + (vk - 0x30) as usize), LPARAM(0));
                // tecla "vazia" para o Win solto não abrir o Iniciar
                keybd_event(0xE8, 0, Default::default(), 0);
                keybd_event(0xE8, 0, KEYEVENTF_KEYUP, 0);
                return LRESULT(1);
            }
        }
    }
    if code == HC_ACTION as i32 && HOOK_ON.load(Ordering::Relaxed) {
        let k = &*(lp.0 as *const KBDLLHOOKSTRUCT);
        let vk = k.vkCode as u16;
        if vk == VK_VOLUME_UP.0 || vk == VK_VOLUME_DOWN.0 || vk == VK_VOLUME_MUTE.0 {
            let m = wp.0 as u32;
            if m == WM_KEYDOWN || m == WM_SYSKEYDOWN {
                let h = HOOK_HWND.load(Ordering::Relaxed);
                let _ = PostMessageW(HWND(h as _), WM_VOLKEY, WPARAM(vk as usize), LPARAM(0));
            }
            return LRESULT(1); // engole a tecla: o Windows não mostra o pop-up dele
        }
    }
    CallNextHookEx(None, code, wp, lp)
}

/// Pasta Downloads (guardada na primeira vez).
fn downloads_dir() -> Option<std::path::PathBuf> {
    static DIR: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| explorer::fs::known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads)).clone()
}

fn ease_out_back(t: f32) -> f32 {
    let c1 = 1.2;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

/// Instante Unix de amanhã às 9h (hora local).
fn tomorrow_9(now: i64) -> i64 {
    let t = unsafe { GetLocalTime() };
    let since_midnight = t.wHour as i64 * 3600 + t.wMinute as i64 * 60 + t.wSecond as i64;
    now - since_midnight + 24 * 3600 + 9 * 3600
}

fn clock() -> (u16, u16, u16, u16, u16) {
    let t = unsafe { GetLocalTime() };
    (t.wHour, t.wMinute, t.wDay, t.wMonth, t.wDayOfWeek)
}

fn label(m: &NowPlaying) -> String {
    if m.artist.is_empty() {
        m.title.clone()
    } else {
        format!("{} · {}", m.title, m.artist)
    }
}

/// Tamanho da janela: cabe a ilha aberta (com folga para a mola) e a sombra.
fn window_size(cfg: &Config, s: f32, big: bool) -> (i32, i32) {
    let over = 1.08;
    let pad = if cfg.shadow { cfg.shadow_size * 1.3 } else { 0.0 } + cfg.notch_ear_radius + 4.0;
    let (ow, oh) = ui::max_open_size(cfg);
    let mut wl = ow.max(cfg.collapsed_media_width).max(cfg.collapsed_width).max(cfg.collapsed_lyrics_width).max(cfg.notice_width).max(if cfg.fit_text { cfg.collapsed_max_width } else { 0.0 });
    let mut hl = oh.max(cfg.collapsed_height);
    if big {
        wl = wl.max(settings::PANEL_W);
        hl = hl.max(settings::PANEL_H);
    }
    let w = (wl * over + pad * 2.0) * s;
    let top = if cfg.mode == config::Mode::Island { cfg.offset_y } else { 0.0 };
    let h = (hl * over + top + pad) * s;
    (w.ceil() as i32, h.ceil() as i32)
}

impl App {
    fn scale(&self) -> f32 {
        unsafe { GetDpiForWindow(self.hwnd) as f32 / 96.0 }.max(1.0)
    }

    fn layout(&mut self) {
        let s = self.scale();
        self.r.set_scale(s);
        self.sr.set_scale(s);
        let (w, h) = window_size(&self.cfg, s, self.set_big);
        let _ = self.r.resize(w, h);
        let _ = self.sr.resize(w, h);
        unsafe {
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            let m = mi.rcMonitor;
            let center = m.left + ((m.right - m.left) as f32 * self.cfg.position_x.clamp(0.0, 1.0)) as i32;
            self.win_x = (center - w / 2).clamp(m.left, (m.right - w).max(m.left));
            self.win_y = m.top;
        }
    }

    /// Onde a janela fica no modo jogo: no canto escolhido do monitor principal.
    fn strip_origin(&self) -> (i32, i32) {
        let pos = self.cfg.strip_position.as_str();
        let (w, h) = (self.r.width, self.r.height);
        let m = Self::primary_rect();
        let x = if pos.ends_with("left") {
            m.left
        } else if pos.ends_with("right") {
            m.right - w
        } else {
            self.win_x
        };
        let y = if pos.starts_with("bottom") { m.bottom - h } else { m.top };
        (x, y)
    }

    fn marquee_offset(&self) -> Option<f32> {
        let st = self.marquee_start?;
        let speed = self.cfg.marquee_speed.max(1.0) * self.r.scale;
        Some((st.elapsed().as_secs_f32() * speed) % self.marquee_len.max(1.0))
    }

    fn paint(&mut self) {
        self.push_dock_timer();
        if let Some(g) = &self.game {
            let fst = g.fps.as_ref().and_then(|f| f.stats(g.pid, 40));
            let label = match (&g.fps, g.err) {
                (Some(_), _) => Some(fst.as_ref().map(|v| format!("{:.0} FPS", v.fps)).unwrap_or_else(|| "— FPS".into())),
                (None, Some(fps::Error::AccessDenied)) => None, // sem permissão: só CPU/GPU/RAM
                _ => None,
            };
            let st = self.sampler.current;
            let ex = ui::StripExtra {
                gpu_temp: g.gpu_temp,
                voice: g.voice,
                low: if self.cfg.battery_notices { self.bat_list.iter().filter(|b| b.pct <= 15).map(|b| (b.name.clone(), b.pct)).collect() } else { Vec::new() },
                msg: g.msg.as_ref().map(|(m, _)| m.clone()),
                gpu_util: g.gpu_util,
                vram: g.vram,
                low1: fst.as_ref().and_then(|v| v.low1),
                frames: fst.map(|v| v.frames).unwrap_or_default(),
            };
            self.r.begin();
            ui::draw_strip(&mut self.r, &self.cfg, &self.theme, label.as_deref(), &st, &ex);
            let (gx, gy) = self.strip_origin();
            let _ = self.r.present(self.hwnd, gx, gy);
            self.sr.begin();
            let _ = self.sr.present(self.shadow_hwnd, gx, gy);
            self.hits.clear();
            return;
        }
        let now = self.now.clone();
        let stats = self.sampler.current;
        let now_ft = unsafe {
            let f = GetSystemTimeAsFileTime();
            ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64
        };
        let peek_only = self.cfg.auto_hide && !self.hovering && self.open.value <= 0.001 && !self.open.active && self.osd.value <= 0.001 && !self.osd.active;
        let claude_view = self.claude_top().map(|(c, others)| (c.project.clone(), c.text.clone(), c.waiting, others));
        let n_act = self.transfers.len() + self.gh_running.len() + self.act_list.len();
        let live_act = self.act_list.first().filter(|_| self.transfers.is_empty());
        let transfer_view = match (self.transfers.first(), self.gh_running.first()) {
            (None, _) if live_act.is_some() => {
                let a = live_act.unwrap();
                let detail = match a.progress {
                    Some(p) => format!("{:.0}%", p * 100.0),
                    None => mmss_u32(a.started.elapsed().as_secs() as u32),
                };
                let glyph = if a.icon.is_empty() { ui::G_ACTIVITY } else { ui::glyph_for(&a.icon) };
                Some((glyph, a.title.clone(), a.progress, detail, true, n_act - 1))
            }
            (Some(t), _) => {
                let detail = match t.pct {
                    Some(p) => format!("{:.0}%", p * 100.0),
                    None => {
                        let sp = transfer::speed_text(t.speed);
                        let sz = explorer::fs::size_text(t.bytes);
                        if sp.is_empty() { sz } else { format!("{sz} · {sp}") }
                    }
                };
                let name = if t.copy { t.name.clone() } else { format!("Baixando {}", t.name) };
                Some((if t.copy { ui::G_COPY } else { ui::G_DOWNLOAD }, name, t.pct, detail, t.copy, n_act - 1))
            }
            (None, Some(g)) => {
                let secs = g.started.elapsed().as_secs() as u32;
                Some((ui::G_CODE, format!("{} · {}", g.repo, g.name), None, mmss_u32(secs), false, n_act - 1))
            }
            (None, None) => None,
        };
        let pill_timer = self.pill_timer();
        let badge = self.badge();
        let countdown_now = self.countdown_now();
        let football_text = self.football_now.as_ref().map(football_line);
        let quotes_text = (!self.quotes_now.is_empty()).then(|| quotes::line(&self.quotes_now));
        let quick = self.quick_view();
        let spot_next = self.spot.next.clone();
        let spot_on = self.spot.connected && now.as_ref().is_some_and(|m| m.app.to_lowercase().contains("spotify"));
        let shelf_view = self.shelf_view();
        let mut bats = self.bat_list.clone();
        for d in self.phone_devs.iter().filter(|d| d.connected && d.paired) {
            if let Some((p, _)) = d.battery {
                bats.push(battery::Dev { name: d.name.clone(), pct: p.clamp(0, 100) as u8, kind: battery::Kind::Other });
            }
        }
        {
            let cv = claude_view.as_ref().map(|(p, t, w, o)| ui::ClaudeView { project: p, text: t, waiting: *w, others: *o });
            let tv = transfer_view.as_ref().map(|(gl, n, p, d, c, o)| ui::TransferView { glyph: *gl, name: n, pct: *p, detail: d, copy: *c, others: *o });
            let timer = pill_timer.active || badge.is_some();
            let (mw, sw) = ui::fit_widths(&mut self.r, &self.cfg, now.as_ref(), timer, cv, tv);
            let had_music = now.as_ref().is_some_and(|m| ui::has_media(&self.cfg, Some(m)));
            let target = if had_music { mw + (sw - mw) * self.claude_mix.value.clamp(0.0, 1.0) } else { sw };
            if mw != self.music_w {
                self.music_w = mw;
            }
            if self.fit_w.value <= 0.0 {
                self.fit_w = Tween::new(target, false); // primeira vez: sem animar
            } else if (target - self.fit_w.to).abs() >= 1.0 && self.fit_w.go(target) {
                self.start_anim();
            }
        }
        {
            // aba com lista abre maior; trocar de aba anima o tamanho (fechada: pula)
            let target = if ui::is_list_tab(&self.cfg, self.tab) { 1.0 } else { 0.0 };
            if self.open.value < 0.05 && !self.open.active {
                self.size_mix = Tween::new(target, true);
            } else if self.size_mix.go(target) {
                self.start_anim();
            }
        }
        let face_view = self.cfg.face.then(|| {
            let now = Instant::now();
            let low = stats.battery.is_some_and(|b| !b.charging && b.percent <= 15);
            let inputs = face::Inputs { hovering: self.hovering && self.open.value < 0.5, focus: self.focus_end.is_some(), low_battery: low, hour: clock().0, routine: self.cfg.face_routine, idle_secs: idle_secs(), sleep_after: self.cfg.face_sleep_min * 60 };
            let t = self.live_start.elapsed().as_secs_f32();
            let dancing = self.dancing();
            let mood = match (dancing, self.groove.mood(t)) {
                (true, Some(m)) if !inputs.hovering && !inputs.focus => m,
                _ => face::mood_for(&inputs),
            };
            self.face.set_mood(mood, now);
            let mut v = self.face.view(now);
            if self.cfg.face_weather {
                if let Some(w) = &self.weather_now {
                    v.sky = face::sky_for(w.code, w.temp, w.rain_in == Some(0));
                }
            }
            if dancing && self.live_on {
                v.bob = self.groove.bob(t);
                if !inputs.hovering {
                    v.look = self.groove.sway(t);
                }
            }
            v
        });
        // vídeo em tela cheia com a ilha fechada: só o rostinho, pílula pequena
        let face_only = self.video && self.open.to < 0.5 && self.set_mix.value <= 0.0;
        let face_cfg;
        let cfg_view: &Config = if face_only {
            face_cfg = Config { collapsed_width: 64.0, modules: config::Modules { clock: false, ..self.cfg.modules.clone() }, ..self.cfg.clone() };
            &face_cfg
        } else {
            &self.cfg
        };
        let (media_mix, claude_view, transfer_view, pill_timer, badge) = if face_only { (0.0, None, None, ui::Focus::default(), None) } else { (self.mix.value.max(self.claude_mix.value), claude_view, transfer_view, pill_timer, badge) };
        let frame = ui::Frame {
            cfg: cfg_view,
            theme: &self.theme,
            progress: self.open.value,
            // largura: o Claude precisa do espaço da ilha com música
            media_mix,
            media_w: self.fit_w.value,
            peek_only,
            media: if face_only { None } else { now.as_ref() },
            stats: &stats,
            sys: &self.sys_state,
            tab: self.tab,
            notif_scroll: self.notif_scroll,
            now_ft,
            clock: clock(),
            hovered: self.hovered,
            marquee: self.marquee_offset(),
            osd: self.osd.value,
            osd_kind: self.osd_kind,
            osd_value: self.osd_value,
            osd_muted: self.osd_muted,
            osd_glyph: self.osd_glyph,
            osd_title: &self.osd_title,
            osd_sub: &self.osd_sub,
            weather: self.weather_now.as_ref(),
            cal: &self.cal_state,
            lyrics: self.lyrics_now.as_ref(),
            lyrics_mix: if face_only { 0.0 } else { self.lyrics_mix.value },
            focus: self.focus_view(),
            settings_mix: self.set_mix.value,
            settings: &self.set_view,
            compose: self.compose.as_ref(),
            launcher: self.launcher.as_ref(),
            discord: self.cfg.discord.then_some(&self.discord_st),
            phone: self.cfg.phone.then(|| ui::PhoneView { devices: &self.phone_devs, my_name: &self.phone_name, reply: self.phone_reply.as_ref().map(|(_, _, i, t, c)| (*i, t.as_str(), *c)) }),
            claude: claude_view.as_ref().map(|(p, t, w, o)| ui::ClaudeView { project: p, text: t, waiting: *w, others: *o }),
            claude_mix: if face_only { 0.0 } else { self.claude_mix.value },
            live: self.live_on.then(|| ui::Live { t: self.live_start.elapsed().as_secs_f32(), eq: self.eq }),
            transfer: transfer_view.as_ref().map(|(gl, n, p, d, c, o)| ui::TransferView { glyph: *gl, name: n, pct: *p, detail: d, copy: *c, others: *o }),
            privacy: (self.cfg.privacy_dots && !self.in_use.cam.is_empty(), self.cfg.privacy_dots && !self.in_use.mic.is_empty()),
            shelf: &shelf_view,
            shelf_hover: self.shelf_hover,
            pill_timer,
            quick,
            batteries: &bats,
            activities: &self.act_list,
            spotify: spot_on.then(|| ui::SpotView { liked: self.spot.liked, next: spot_next.as_ref().map(|(a, b)| (a.as_str(), b.as_str())) }),
            face: face_view,
            size_mix: self.size_mix.value,
            mixer: &self.mixer_rows,
            notes: self.cfg.notes.then(|| ui::NotesView { items: &self.notes.items, input: self.note_edit.as_ref().map(|(t, c)| (t.as_str(), *c)), now: notes::now_unix() }),
            badge: badge.as_ref().map(|(g, t, hot)| ui::Badge { glyph: *g, text: t, hot: *hot }),
            join: self.join_index().map(|i| i as u8),
            temps: self.temps,
            call: self.call.as_ref().map(|(app, since)| ui::CallView { app, secs: since.elapsed().as_secs() as u32, mic_muted: self.mic_muted, cam: !self.in_use.cam.is_empty() }),
            net: if self.cfg.net_speed { self.net.rate } else { None },
            swatch: self.swatch,
            countdown: countdown_now.as_deref(),
            quotes: quotes_text.as_deref(),
            home: &self.home_now,
            football: football_text.as_deref(),
        };
        self.r.begin();
        self.hits = ui::draw(&mut self.r, &frame);
        if let Err(e) = self.r.present(self.hwnd, self.win_x, self.win_y) {
            eprintln!("present: {e:?}");
        }

        if self.skip_shadow {
            self.update_live();
            return;
        }
        // sombra numa janela separada que ignora o mouse
        self.sr.begin();
        if self.cfg.shadow && !peek_only {
            let s = self.sr.scale;
            let shape = if face_only {
                ui::island_shape(cfg_view, s, self.sr.width as f32, self.open.value, 0.0, self.fit_w.value, self.osd.value, self.osd_kind == OsdKind::Notice, 0.0, self.set_mix.value, self.size_mix.value)
            } else {
                ui::island_shape(&self.cfg, s, self.sr.width as f32, self.open.value, self.mix.value.max(self.claude_mix.value), self.fit_w.value, self.osd.value, self.osd_kind == OsdKind::Notice, self.lyrics_mix.value, self.set_mix.value, self.size_mix.value)
            };
            let k = 0.6 + 0.4 * self.open.value.clamp(0.0, 1.0);
            self.sr.shadow(&shape, self.cfg.shadow_size * s * k, self.cfg.shadow_opacity);
        }
        let _ = self.sr.present(self.shadow_hwnd, self.win_x, self.win_y);
        self.schedule_lyric();
        self.update_live();
    }

    // ---------- animações vivas ----------

    /// Precisa de quadros? Só com a ilha fechada à vista e algo se mexendo nela.
    fn live_wanted(&self) -> bool {
        if self.video && self.open.value < 0.05 {
            return self.face_visible() && self.face.animating(Instant::now());
        }
        if !self.cfg.animations || self.hidden || self.game.is_some() || self.open.value > 0.05 || self.set_mix.value > 0.0 || self.osd.value > 0.5 {
            return false;
        }
        let music = self.mix.value > 0.5 && self.now.as_ref().is_some_and(|m| m.playing && ui::has_media(&self.cfg, Some(m)));
        let claude = self.claude_mix.value > 0.01 && !self.claude_sess.is_empty();
        music || claude || !self.transfers.is_empty() || !self.gh_running.is_empty() || !self.act_list.is_empty() || (self.face_visible() && self.face.animating(Instant::now()))
    }

    /// Música tocando e o rostinho dançando no lugar das barrinhas?
    fn dancing(&self) -> bool {
        self.cfg.face && self.cfg.face_music && self.now.as_ref().is_some_and(|m| m.playing && ui::has_media(&self.cfg, Some(m)))
    }

    /// O rostinho está à vista? (ilha fechada parada: relógio ou música pausada)
    fn face_visible(&self) -> bool {
        if self.video {
            return self.cfg.face && !self.hidden && self.open.value <= 0.05 && self.osd.value <= 0.5 && self.set_mix.value <= 0.0;
        }
        if !self.cfg.face || self.hidden || self.game.is_some() || self.open.value > 0.05 || self.set_mix.value > 0.0 || self.osd.value > 0.5 || self.claude_mix.value > 0.01 || !self.transfers.is_empty() {
            return false;
        }
        let playing = self.now.as_ref().is_some_and(|m| m.playing && ui::has_media(&self.cfg, Some(m)));
        !playing && !self.pill_timer().active
    }

    /// Timer do rostinho: pisca/olha na hora certa e marca o próximo.
    fn face_tick(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, T_FACE);
        }
        let now = Instant::now();
        let wait = if self.face_visible() {
            if self.face.mood() == face::Mood::Asleep && self.cfg.face_routine && idle_secs() < self.cfg.face_sleep_min.max(1) * 60 {
                // acordou: susto rápido e volta ao normal
                self.face.react(face::Mood::Surprised, 1.4, now);
            }
            if self.face.tick(now) {
                self.update_live();
            } else if !self.animating() && !self.live_on {
                self.paint(); // fim de reação: volta ao humor normal
            }
            let w = self.face.next_wake(now).as_millis() as u32;
            if self.face.mood() == face::Mood::Asleep { w.min(5000) } else { w }
        } else {
            4000
        };
        unsafe {
            SetTimer(self.hwnd, T_FACE, wait.max(16), None);
        }
    }

    fn update_live(&mut self) {
        let want = self.live_wanted();
        if want != self.live_on {
            self.live_on = want;
            if !want {
                self.eq = [0.0; 3];
            }
            self.live_last = Instant::now();
        }
        self.frames.run(self.live_on || self.animating());
    }

    /// Um quadro da tela: avança as transições e as animações vivas.
    fn frame(&mut self) {
        self.frames.handled();
        if self.animating() {
            self.tick();
        }
        if self.live_on {
            self.face.tick(Instant::now());
            self.live_tick();
        }
        if !self.animating() && !self.live_on {
            self.frames.run(false);
        }
    }

    fn live_tick(&mut self) {
        // equalizador: nível real do som, cada barra com seu jeito
        let (l, r) = self.audio.as_ref().map(|a| a.peaks()).unwrap_or((0.0, 0.0));
        let t = self.live_start.elapsed().as_secs_f32();
        let base = [l, (l + r) * 0.5, r];
        // o mesmo jeito a 30 ou a 144 quadros por segundo
        let dt = self.live_last.elapsed().as_secs_f32().clamp(0.001, 0.1);
        if self.dancing() {
            self.groove.feed(t, l.max(r).sqrt(), dt);
        } else {
            self.groove.reset();
        }
        self.live_last = Instant::now();
        let attack = 1.0 - 0.4f32.powf(dt * 30.0);
        for i in 0..3 {
            let wob = 0.75 + 0.25 * (t * (7.0 + i as f32 * 2.3) + i as f32).sin();
            let target = (base[i].sqrt() * wob * 1.15).clamp(0.0, 1.0);
            // sobe rápido, desce devagar
            self.eq[i] = if target > self.eq[i] { self.eq[i] + (target - self.eq[i]) * attack } else { (self.eq[i] - 1.8 * dt).max(target) };
        }
        if !self.animating() {
            self.skip_shadow = true;
            self.paint();
            self.skip_shadow = false;
        } else {
            self.update_live();
        }
    }

    // ---------- foco ----------

    fn focus_left(&self) -> Option<u32> {
        match (self.focus_end, self.focus_paused) {
            (Some(end), _) => Some(end.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32),
            (None, Some(left)) => Some(left),
            _ => None,
        }
    }

    fn focus_view(&self) -> ui::Focus {
        match self.focus_left() {
            Some(left) => ui::Focus { left, running: self.focus_end.is_some(), active: true, brk: self.focus_break, done: self.focus_done },
            None => ui::Focus { left: self.cfg.focus_minutes * 60, running: false, active: false, brk: false, done: self.focus_done },
        }
    }

    fn toggle_focus(&mut self) {
        let now = Instant::now();
        if let Some(end) = self.focus_end.take() {
            self.focus_paused = Some(end.saturating_duration_since(now).as_secs_f32().ceil() as u32);
            unsafe {
                let _ = KillTimer(self.hwnd, T_FOCUS);
            }
        } else {
            let full = if self.focus_break { self.break_len() } else { self.cfg.focus_minutes.max(1) * 60 };
            let left = self.focus_paused.take().unwrap_or(full);
            self.focus_total = self.focus_total.max(left);
            self.focus_end = Some(now + std::time::Duration::from_secs(left as u64));
            unsafe { SetTimer(self.hwnd, T_FOCUS, 1000, None) };
        }
        self.paint();
    }

    /// Pausa do Pomodoro em segundos: longa a cada N ciclos.
    fn break_len(&self) -> u32 {
        let cycles = self.cfg.pomodoro_cycles.max(1);
        let long = self.focus_done > 0 && self.focus_done % cycles == 0;
        (if long { self.cfg.long_break_min } else { self.cfg.short_break_min }).max(1) * 60
    }

    fn reset_focus(&mut self) {
        self.focus_end = None;
        self.focus_paused = None;
        self.focus_break = false;
        self.focus_done = 0;
        unsafe {
            let _ = KillTimer(self.hwnd, T_FOCUS);
        }
        self.paint();
    }

    fn focus_tick(&mut self) {
        if self.focus_left() == Some(0) {
            self.focus_end = None;
            self.focus_paused = None;
            unsafe {
                let _ = KillTimer(self.hwnd, T_FOCUS);
                let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
            }
            if self.focus_break {
                self.focus_break = false;
                self.show_notice(ui::G_TIMER, "Pausa acabou".into(), "Clique em Foco para o próximo ciclo".into(), Tab::Controls);
                return;
            }
            self.focus_done += 1;
            let mins = self.cfg.focus_minutes;
            if !self.cfg.pomodoro {
                self.show_notice(ui::G_TIMER, "Foco concluído".into(), format!("{mins} minutos. Hora de uma pausa."), Tab::Controls);
                return;
            }
            self.focus_break = true;
            let b = self.break_len() / 60;
            let cycles = self.cfg.pomodoro_cycles.max(1);
            let n = (self.focus_done - 1) % cycles + 1;
            let kind = if b >= self.cfg.long_break_min.max(1) && self.cfg.long_break_min != self.cfg.short_break_min { "longa" } else { "curta" };
            self.show_notice(ui::G_TIMER, "Foco concluído".into(), format!("Ciclo {n} de {cycles} · pausa {kind} de {b} min"), Tab::Controls);
            if self.cfg.break_auto_start {
                self.toggle_focus();
            }
            return;
        }
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- letras ----------

    fn lyrics_visible(&self) -> bool {
        let playing = self.now.as_ref().is_some_and(|m| m.playing);
        playing && self.lyrics_now.is_some() && ((self.cfg.lyrics_in_island && self.open.value < 0.5) || (self.tab == Tab::Lyrics && self.open.value > 0.5))
    }

    /// Acorda só quando a próxima linha começa (nada de redesenhar à toa).
    fn schedule_lyric(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, T_LYRIC);
        }
        if !self.lyrics_visible() {
            return;
        }
        let (Some(l), Some(m)) = (&self.lyrics_now, &self.now) else { return };
        if let Some(secs) = l.until_next(m.position_now()) {
            let ms = (secs * 1000.0).ceil().clamp(30.0, 60_000.0) as u32;
            unsafe { SetTimer(self.hwnd, T_LYRIC, ms, None) };
        }
    }

    fn update_lyrics_mix(&mut self) {
        let playing = self.now.as_ref().is_some_and(|m| m.playing);
        let want = if self.cfg.lyrics_in_island && playing && self.lyrics_now.is_some() { 1.0 } else { 0.0 };
        if self.lyrics_mix.go(want) {
            self.start_anim();
        }
        if want > 0.5 {
            self.stop_marquee();
        }
    }

    fn lyrics_arrived(&mut self) {
        let l = self.lyr.state.lock().unwrap().clone();
        let current = self.now.as_ref().map(|m| lyrics::key(&m.title, &m.artist));
        self.lyrics_now = l.filter(|l| Some(&l.key) == current.as_ref());
        self.update_lyrics_mix();
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- agenda ----------

    /// Próximos eventos para o calendário do relógio da dock.
    fn push_agenda(&self) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let list = self
            .cal_state
            .events
            .iter()
            .filter(|e| e.end == 0 || e.end > now)
            .take(6)
            .map(|e| dock_win::Agenda { title: e.title.clone(), when: if e.day.is_empty() { format!("hoje {}", e.time) } else { format!("{} {}", e.day, e.time) }, link: e.link.clone() })
            .collect();
        dock_win::set_agenda(list);
    }

    /// Roda do mouse em cima de um app da dock: volume daquele app.
    fn dock_wheel(&mut self, delta: i32) {
        let hint = dock_win::WHEEL_APP.lock().unwrap().clone();
        let step = 0.02 * (delta as f32 / 120.0);
        let Some(a) = self.audio.as_ref() else { return };
        if let Some((v, m)) = a.change_app(&hint, step) {
            self.show_osd(OsdKind::AppVolume, v, m);
        }
    }

    fn calendar_changed(&mut self) {
        let (snapshot, created, open_link, edited) = {
            let mut g = self.cal.state.lock().unwrap();
            let created = g.created.take();
            let edited = g.edited.take();
            (g.clone(), created, g.open_link, edited)
        };
        self.cal_state = snapshot;
        self.push_agenda();
        match edited {
            Some(Ok((title, id, deleted))) => {
                let mut sub = if deleted { "Evento apagado".to_string() } else { "Evento salvo".to_string() };
                if let Some(c) = self.compose.take() {
                    if deleted {
                        self.event_reminders.remove(&id);
                    } else {
                        self.event_reminders.insert(id.clone(), (c.before, c.every));
                        sub = format!("Evento salvo · {}", compose::reminder_label(c.before, c.every));
                    }
                    save_event_reminders(&self.event_reminders);
                    self.end_keyboard();
                    self.close_settings();
                }
                self.show_notice(if deleted { ui::G_CHECK } else { ui::G_TODAY_PUB }, title, sub, Tab::Today);
            }
            Some(Err(e)) => {
                if let Some(cp) = self.compose.as_mut() {
                    cp.busy = false;
                    cp.confirm_delete = false;
                }
                self.show_notice(ui::G_WARN, "Não deu para mudar o evento".into(), e, Tab::Today);
            }
            None => {}
        }
        match created {
            Some(Ok((title, link, id))) => {
                let mut rem = String::new();
                if let Some(c) = self.compose.take() {
                    rem = compose::reminder_label(c.before, c.every);
                    if !id.is_empty() {
                        self.event_reminders.insert(id, (c.before, c.every));
                        save_event_reminders(&self.event_reminders);
                    }
                    self.end_keyboard();
                    self.close_settings();
                }
                let sub = match &link {
                    Some(l) => {
                        set_clipboard(l);
                        if open_link {
                            open_uri(l);
                        }
                        "Evento criado · link do Meet copiado".to_string()
                    }
                    None if rem.is_empty() => "Evento criado".to_string(),
                    None => format!("Evento criado · {rem}"),
                };
                self.show_notice(ui::G_TODAY_PUB, title, sub, Tab::Today);
            }
            Some(Err(e)) => {
                if let Some(cp) = self.compose.as_mut() {
                    cp.busy = false;
                }
                self.show_notice(ui::G_WARN, "Não deu para criar".into(), e, Tab::Today);
            }
            None => {}
        }
        self.refresh_calendar_label();
        self.check_reminders();
        if !self.animating() {
            self.paint();
        }
    }

    fn check_reminders(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, T_REMIND);
        }
        let now = gcal::now_unix();
        let mut next: Option<i64> = None;
        let events = self.cal_state.events.clone();
        let default = (self.cfg.calendar_reminder_min, self.cfg.calendar_reminder_repeat_min);
        for e in events.iter().filter(|e| e.start > 0) {
            let (before, every) = self.event_reminders.get(&e.id).copied().unwrap_or(default);
            let times = reminder_times(e.start, before, every);
            // só o aviso mais recente que venceu (ao acordar do sono, não dispara todos)
            let due = times.iter().rev().find(|t| now >= **t && now < **t + 90).copied();
            if let Some(t) = due {
                if self.reminded.insert(format!("{}@{t}", e.id)) {
                    let left = ((e.start - now) as f32 / 60.0).round().max(0.0) as i64;
                    let sub = if left <= 0 { format!("Começando agora · {}", e.time) } else { format!("Em {left} min · {}", e.time) };
                    self.show_notice(ui::G_TODAY_PUB, e.title.clone(), sub, Tab::Today);
                }
            }
            if let Some(t) = times.iter().find(|t| **t > now) {
                next = Some(next.map_or(*t, |n: i64| n.min(*t)));
            }
        }
        if let Some(at) = next {
            let ms = ((at - now) * 1000).clamp(1000, 30 * 60 * 1000) as u32;
            unsafe { SetTimer(self.hwnd, T_REMIND, ms, None) };
        }
    }

    // ---------- teclado (campos de texto) ----------

    /// A ilha nunca rouba o foco, exceto enquanto um campo de texto está ativo.
    fn begin_keyboard(&self) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as isize));
            let _ = SetForegroundWindow(self.hwnd);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd);
        }
    }

    fn end_keyboard(&self) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as isize);
        }
    }

    fn typing(&self) -> bool {
        self.set_view.editing.is_some() || self.compose.as_ref().is_some_and(|c| c.editing) || self.launcher.is_some() || self.phone_reply.is_some() || self.note_edit.is_some()
    }

    // ---------- novo evento / Meet ----------

    fn compose_action(&mut self, a: Action) {
        match a {
            Action::CalNew => {
                let (off, start_min) = gcal::next_slot();
                let (year, month, day) = gcal::date_after(off as i64);
                let before = self.cfg.calendar_reminder_min;
                let before = compose::BEFORE.iter().copied().min_by_key(|b| (*b as i64 - before as i64).abs()).unwrap_or(10);
                let every = compose::EVERY.iter().copied().min_by_key(|e| (*e as i64 - self.cfg.calendar_reminder_repeat_min as i64).abs()).unwrap_or(0);
                self.compose = Some(ui::Compose { year, month, day, view_year: year, view_month: month, start_min, dur: 30, before, every, meet: true, ..Default::default() });
                self.open_panel();
                self.compose_focus();
            }
            Action::CalJoin(i) => {
                if let Some(e) = self.cal_state.events.get(i as usize).filter(|e| !e.link.is_empty()) {
                    log(&format!("reunião: entrando em {}", e.title));
                    launcher_sys::open(&e.link);
                    self.animate_to(0.0);
                }
            }
            Action::CalEdit(i) => {
                let Some(e) = self.cal_state.events.get(i as usize).cloned().filter(|e| e.start > 0) else { return };
                let (year, month, day, start_min) = gcal::unix_to_local(e.start);
                let mins = ((e.end - e.start).max(0) / 60) as u32;
                let dur = compose::DURS.iter().copied().min_by_key(|d| (*d as i64 - mins as i64).abs()).unwrap_or(30);
                let default = (self.cfg.calendar_reminder_min, self.cfg.calendar_reminder_repeat_min);
                let (before, every) = self.event_reminders.get(&e.id).copied().unwrap_or(default);
                let before = compose::BEFORE.iter().copied().min_by_key(|b| (*b as i64 - before as i64).abs()).unwrap_or(10);
                let every = compose::EVERY.iter().copied().min_by_key(|v| (*v as i64 - every as i64).abs()).unwrap_or(0);
                let caret = e.title.chars().count();
                self.compose = Some(ui::Compose {
                    title: e.title.clone(),
                    caret,
                    year,
                    month,
                    day,
                    view_year: year,
                    view_month: month,
                    start_min,
                    dur,
                    before,
                    every,
                    meet: e.meet,
                    had_meet: e.meet,
                    edit_id: Some(e.id.clone()),
                    ..Default::default()
                });
                self.open_panel();
            }
            Action::ComposeDelete => {
                if let Some(c) = self.compose.as_mut() {
                    if let (Some(id), false) = (c.edit_id.clone(), c.busy) {
                        if c.confirm_delete {
                            c.busy = true;
                            c.editing = false;
                            let title = c.title.clone();
                            self.end_keyboard();
                            self.cal.send(gcal::Cmd::Delete(id, title));
                        } else {
                            c.confirm_delete = true;
                        }
                    }
                }
            }
            Action::CalMeetNow => {
                let now = gcal::now_unix();
                self.cal.send(gcal::Cmd::Create(gcal::NewEvent { title: "Reunião rápida".into(), start: now, end: now + 30 * 60, meet: true, open_link: true, before: 0 }));
                self.show_notice(ui::G_TODAY_PUB, "Criando Meet…".into(), "O link abre e vai para a área de transferência".into(), Tab::Today);
            }
            Action::ComposeTitle => self.compose_focus(),
            Action::ComposeDay(d) => {
                if let Some(c) = self.compose.as_mut() {
                    c.year = c.view_year;
                    c.month = c.view_month;
                    c.day = d as u32;
                }
            }
            Action::ComposeMonth(d) => {
                if let Some(c) = self.compose.as_mut() {
                    let idx = c.view_year * 12 + c.view_month as i64 - 1 + d as i64;
                    let (ty, tm, _) = gcal::today();
                    // não volta para antes do mês atual
                    if idx >= ty * 12 + tm as i64 - 1 {
                        c.view_year = idx.div_euclid(12);
                        c.view_month = (idx.rem_euclid(12) + 1) as u32;
                    }
                }
            }
            Action::ComposeTime(d) => {
                if let Some(c) = self.compose.as_mut() {
                    c.start_min = ((c.start_min as i32 + d as i32).rem_euclid(24 * 60)) as u32;
                }
            }
            Action::ComposeDur(i) => {
                if let Some(c) = self.compose.as_mut() {
                    c.dur = compose::DURS[i as usize % compose::DURS.len()];
                }
            }
            Action::ComposeBefore(i) => {
                if let Some(c) = self.compose.as_mut() {
                    c.before = compose::BEFORE[i as usize % compose::BEFORE.len()];
                    if c.before == 0 {
                        c.every = 0;
                    }
                }
            }
            Action::ComposeEvery(i) => {
                if let Some(c) = self.compose.as_mut() {
                    c.every = compose::EVERY[i as usize % compose::EVERY.len()];
                }
            }
            Action::ComposeMeet => {
                if let Some(c) = self.compose.as_mut() {
                    c.meet = !c.meet;
                }
            }
            Action::ComposeCancel => {
                self.compose = None;
                self.end_keyboard();
                self.close_settings();
            }
            Action::ComposeCreate => self.compose_submit(),
            _ => {}
        }
        self.paint();
    }

    fn compose_focus(&mut self) {
        if let Some(c) = self.compose.as_mut() {
            c.editing = true;
            c.caret = c.title.chars().count();
        }
        self.begin_keyboard();
    }

    fn compose_submit(&mut self) {
        let Some(c) = self.compose.as_mut() else { return };
        if c.title.trim().is_empty() || c.busy {
            return;
        }
        c.busy = true;
        c.editing = false;
        c.confirm_delete = false;
        let start = gcal::local_date_to_unix(c.year, c.month, c.day, c.start_min);
        if c.edit_id.is_none() && start < gcal::now_unix() - 60 {
            c.busy = false;
            return;
        }
        // editando: só pede Meet novo se o evento ainda não tinha
        let meet = c.meet && !(c.edit_id.is_some() && c.had_meet);
        let ev = gcal::NewEvent { title: c.title.trim().to_string(), start, end: start + c.dur as i64 * 60, meet, open_link: false, before: c.before };
        let edit = c.edit_id.clone();
        self.end_keyboard();
        match edit {
            Some(id) => self.cal.send(gcal::Cmd::Update(id, ev)),
            None => self.cal.send(gcal::Cmd::Create(ev)),
        }
    }

    // ---------- configurações na ilha ----------

    /// A ilha cresce para o tamanho de painel (configurações ou novo evento).
    fn open_panel(&mut self) {
        if !self.set_big {
            self.set_big = true;
            self.layout();
        }
        self.tab = Tab::Today;
        if self.set_mix.go(1.0) {
            self.start_anim();
        }
        self.animate_to(1.0);
    }

    fn open_settings(&mut self) {
        if self.compose.take().is_some() {
            self.end_keyboard();
        }
        if !self.set_big {
            self.set_big = true;
            self.layout();
        }
        self.tab = Tab::Settings;
        self.refresh_calendar_label();
        if self.set_mix.go(1.0) {
            self.start_anim();
        }
        self.animate_to(1.0);
    }

    fn close_settings(&mut self) {
        self.end_edit(true);
        self.dragging = None;
        unsafe {
            let _ = ReleaseCapture();
        }
        if self.tab == Tab::Settings {
            self.tab = Tab::Media;
        }
        if self.set_mix.go(0.0) {
            self.start_anim();
        }
        if !self.hovering {
            self.animate_to(0.0);
        }
    }

    fn settings_open(&self) -> bool {
        self.set_mix.to > 0.5
    }

    fn refresh_calendar_label(&mut self) {
        let c = &self.cal_state;
        self.set_view.calendar_label = if !c.configured {
            "Preencha o ID acima".into()
        } else if c.connecting {
            "Aguardando…".into()
        } else if c.connected {
            "Desconectar".into()
        } else {
            "Conectar".into()
        };
    }

    /// Troca uma chave: aplica já e agenda salvar no arquivo.
    fn apply_setting(&mut self, key: &'static str, val: serde_json::Value) {
        let Some(new) = settings::set(&self.cfg, key, val) else { return };
        if !self.pending_save.contains(&key) {
            self.pending_save.push(key);
        }
        self.apply_config(new);
        unsafe { SetTimer(self.hwnd, T_SAVE, 600, None) };
    }

    fn save_settings(&mut self) {
        if self.pending_save.is_empty() {
            return;
        }
        let keys = std::mem::take(&mut self.pending_save);
        if let Err(e) = settings::save(&self.cfg, &keys) {
            eprintln!("salvar config: {e}");
        }
    }

    fn settings_click(&mut self, a: Action, rect: render::Rect, x: f32) {
        match a {
            Action::SettingsClose => self.close_settings(),
            Action::SettingsCat(c) => {
                self.end_edit(true);
                self.set_view.cat = c as usize;
                self.set_view.scroll = 0.0;
                self.paint();
            }
            Action::SettingsItem(i) => {
                let it = &settings::ITEMS[i as usize];
                match it.kind {
                    settings::Kind::Toggle => {
                        let cur = settings::get(&self.cfg, it.key).as_bool().unwrap_or(false);
                        self.apply_setting(it.key, serde_json::Value::from(!cur));
                    }
                    settings::Kind::Button(settings::Btn::OpenFile) => {
                        self.save_settings();
                        open(&config::path());
                    }
                    settings::Kind::Button(settings::Btn::Defaults) => {
                        let _ = std::fs::write(config::path(), config::DEFAULT_FILE);
                        self.pending_save.clear();
                        self.reload_config();
                    }
                    settings::Kind::Button(settings::Btn::Spotify) => {
                        if self.spot.connected {
                            self.spotify.send(spotify::Cmd::Disconnect);
                        } else if self.cfg.spotify_client_id.trim().is_empty() {
                            self.show_notice(ui::G_INFO, "Spotify".into(), "Cole o Client ID do seu app do Spotify no campo acima".into(), self.tab);
                        } else {
                            self.save_settings();
                            self.spotify.send(spotify::Cmd::SetClient(self.cfg.spotify_client_id.clone()));
                            self.spotify.send(spotify::Cmd::Connect);
                            self.show_notice(ui::G_INFO, "Spotify".into(), "Termine o login no navegador".into(), self.tab);
                        }
                    }
                    settings::Kind::Button(settings::Btn::FpsPermission) => {
                        fps::request_permission();
                        self.show_notice(ui::G_INFO, "Permissão de FPS".into(), "Aceite no Windows e depois saia e entre na conta".into(), self.tab);
                    }
                    settings::Kind::Button(settings::Btn::Calendar) => {
                        if self.cal_state.connected {
                            self.cal.send(gcal::Cmd::Disconnect);
                        } else if self.cal_state.configured {
                            self.save_settings();
                            self.cal.send(gcal::Cmd::Connect);
                        }
                    }
                    _ => {}
                }
            }
            Action::SettingsChoice(i, j) => {
                let it = &settings::ITEMS[i as usize];
                if let settings::Kind::Choice(opts) = it.kind {
                    if let Some((v, _)) = opts.get(j as usize) {
                        self.apply_setting(it.key, serde_json::Value::from(*v));
                    }
                }
            }
            Action::SettingsPreset(i, j) => {
                let key = settings::ITEMS[i as usize].key;
                let presets = ["#5AC8FA", "#FF6B6B", "#FFD166", "#06D6A0", "#B388FF", "#FF8FAB", "#FFFFFF"];
                if let Some(p) = presets.get(j as usize) {
                    self.apply_setting(key, serde_json::Value::from(*p));
                }
            }
            Action::SettingsSlider(i) => self.slider_to(i, rect, x),
            Action::SettingsText(i) => self.begin_edit(i as usize),
            _ => {}
        }
    }

    fn slider_to(&mut self, i: u16, rect: render::Rect, x: f32) {
        let it = &settings::ITEMS[i as usize];
        if let settings::Kind::Slider { min, max, step } = it.kind {
            let inner = rect.inflate(-4.0 * self.r.scale);
            let frac = ((x - inner.x) / inner.w.max(1.0)).clamp(0.0, 1.0);
            let v = settings::slider_value(it.key, min + frac * (max - min), min, max, step);
            if settings::get(&self.cfg, it.key) != v {
                self.apply_setting(it.key, v);
            }
        }
    }

    // ---- campo de texto: precisa do teclado, então a ilha vira janela ativa ----

    fn begin_edit(&mut self, idx: usize) {
        if self.set_view.editing.as_ref().is_some_and(|(i, _, _)| *i == idx) {
            return;
        }
        self.end_edit(true);
        let text = settings::display(&settings::get(&self.cfg, settings::ITEMS[idx].key));
        let caret = text.chars().count();
        self.set_view.editing = Some((idx, text, caret));
        self.begin_keyboard();
        self.paint();
    }

    fn end_edit(&mut self, commit: bool) {
        let Some((idx, text, _)) = self.set_view.editing.take() else { return };
        self.end_keyboard();
        if commit {
            let it = &settings::ITEMS[idx];
            if let Some(v) = settings::text_value(it, &text) {
                if settings::get(&self.cfg, it.key) != v {
                    self.apply_setting(it.key, v);
                    self.save_settings();
                }
            }
        }
        self.paint();
    }

    fn key_char(&mut self, ch: u32) {
        if let Some((text, caret)) = self.note_edit.as_mut() {
            match ch {
                0x1B => {
                    self.note_edit = None;
                    self.end_keyboard();
                }
                0x0D => {
                    let t = std::mem::take(text);
                    *caret = 0;
                    if self.notes.add(&t) {
                        self.notes.save();
                    }
                }
                0x16 => {
                    if let Some(p) = clipboard_text() {
                        for c in p.chars().filter(|c| !c.is_control()) {
                            edit_char(text, caret, c as u32);
                        }
                    }
                }
                _ => edit_char(text, caret, ch),
            }
            self.paint();
            return;
        }
        if let Some(r) = self.phone_reply.as_mut() {
            match ch {
                0x1B => {
                    self.phone_reply = None;
                    self.end_keyboard();
                }
                0x0D => self.phone_send(),
                _ => edit_char(&mut r.3, &mut r.4, ch),
            }
            self.paint();
            return;
        }
        if self.launcher.is_some() {
            self.launcher_char(ch);
            return;
        }
        if let Some(c) = self.compose.as_mut().filter(|c| c.editing) {
            match ch {
                0x0D => self.compose_submit(),
                0x1B => {
                    c.editing = false;
                    self.end_keyboard();
                }
                _ => edit_char(&mut c.title, &mut c.caret, ch),
            }
            self.paint();
            return;
        }
        let Some((_, text, caret)) = self.set_view.editing.as_mut() else { return };
        match ch {
            0x08 => {
                // backspace
                if *caret > 0 {
                    let mut v: Vec<char> = text.chars().collect();
                    v.remove(*caret - 1);
                    *text = v.into_iter().collect();
                    *caret -= 1;
                }
            }
            0x16 => {
                // Ctrl+V
                if let Some(p) = clipboard_text() {
                    let p: String = p.chars().filter(|c| !c.is_control()).collect();
                    let mut v: Vec<char> = text.chars().collect();
                    let n = p.chars().count();
                    for (k, c) in p.chars().enumerate() {
                        v.insert(*caret + k, c);
                    }
                    *text = v.into_iter().collect();
                    *caret += n;
                }
            }
            0x0D => {
                self.end_edit(true);
                return;
            }
            0x1B => {
                self.end_edit(false);
                return;
            }
            c if c >= 0x20 => {
                if let Some(c) = char::from_u32(c) {
                    let mut v: Vec<char> = text.chars().collect();
                    if v.len() < 300 {
                        v.insert(*caret, c);
                        *text = v.into_iter().collect();
                        *caret += 1;
                    }
                }
            }
            _ => return,
        }
        self.paint();
    }

    fn key_down(&mut self, vk: u16) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_END, VK_HOME, VK_LEFT, VK_RIGHT};
        if self.launcher.is_some() {
            return self.launcher_key(vk);
        }
        if let Some((text, caret)) = self.note_edit.as_mut() {
            let n = text.chars().count();
            match vk {
                v if v == VK_LEFT.0 => *caret = caret.saturating_sub(1),
                v if v == VK_RIGHT.0 => *caret = (*caret + 1).min(n),
                v if v == VK_HOME.0 => *caret = 0,
                v if v == VK_END.0 => *caret = n,
                v if v == VK_DELETE.0 && *caret < n => {
                    let mut v: Vec<char> = text.chars().collect();
                    v.remove(*caret);
                    *text = v.into_iter().collect();
                }
                _ => return false,
            }
            self.paint();
            return true;
        }
        if let Some(r) = self.phone_reply.as_mut() {
            let n = r.3.chars().count();
            match vk {
                v if v == VK_LEFT.0 => r.4 = r.4.saturating_sub(1),
                v if v == VK_RIGHT.0 => r.4 = (r.4 + 1).min(n),
                v if v == VK_HOME.0 => r.4 = 0,
                v if v == VK_END.0 => r.4 = n,
                v if v == VK_DELETE.0 && r.4 < n => {
                    let mut v: Vec<char> = r.3.chars().collect();
                    v.remove(r.4);
                    r.3 = v.into_iter().collect();
                }
                _ => return false,
            }
            self.paint();
            return true;
        }
        let target = match self.compose.as_mut().filter(|c| c.editing) {
            Some(c) => Some((&mut c.title, &mut c.caret)),
            None => self.set_view.editing.as_mut().map(|(_, t, c)| (t, c)),
        };
        let Some((text, caret)) = target else { return false };
        let n = text.chars().count();
        match vk {
            v if v == VK_LEFT.0 => *caret = caret.saturating_sub(1),
            v if v == VK_RIGHT.0 => *caret = (*caret + 1).min(n),
            v if v == VK_HOME.0 => *caret = 0,
            v if v == VK_END.0 => *caret = n,
            v if v == VK_DELETE.0 => {
                if *caret < n {
                    let mut c: Vec<char> = text.chars().collect();
                    c.remove(*caret);
                    *text = c.into_iter().collect();
                }
            }
            _ => return false,
        }
        self.paint();
        true
    }

    // ---------- API local ----------

    fn api_notices(&mut self) {
        let Some(q) = &self.api_q else { return };
        let items: Vec<api::Notice> = q.lock().unwrap().drain(..).collect();
        let (acts, notices): (Vec<api::Notice>, Vec<api::Notice>) = items.into_iter().partition(|n| n.claude.is_some());
        if !acts.is_empty() {
            for a in acts.into_iter().filter_map(|n| n.claude) {
                self.claude_event(a);
            }
            self.update_claude();
        }
        if let Some(n) = notices.into_iter().last() {
            let from_claude = claude::is_claude(&n.icon);
            if from_claude {
                log(&format!("claude: {} | {}", n.title, n.body));
            }
            if from_claude {
                if !self.cfg.claude_notices {
                    return;
                }
                // "terminou" com o Claude na frente: você já está vendo
                if n.icon == claude::ICON_DONE && !self.cfg.claude_when_focused && claude_in_front() {
                    return;
                }
            }
            let tab = self.tab;
            let wait = n.icon == claude::ICON_WAIT;
            self.show_notice(ui::glyph_for(&n.icon), n.title, n.body, tab);
            self.claude_notice = from_claude;
            if wait {
                // pedido de atenção fica mais tempo
                unsafe { SetTimer(self.hwnd, T_OSD, (self.cfg.notice_ms * 3).max(8000), None) };
            }
        }
    }

    // ---------- bateria ----------

    fn battery_changed(&mut self) {
        let list = self.batteries.list.lock().unwrap().clone();
        self.bat_connect.retain(|(_, t)| t.elapsed().as_secs() < 40);
        for d in &list {
            let prev = self.bat_list.iter().find(|p| p.name == d.name);
            if let Some(pos) = self.bat_connect.iter().position(|(n, _)| n.eq_ignore_ascii_case(&d.name) || n.contains(&d.name) || d.name.contains(n.as_str())) {
                self.bat_connect.remove(pos);
                if self.cfg.notice_bluetooth {
                    self.show_notice(ui::G_BT, d.name.clone(), format!("Conectado · {}% de bateria", d.pct), Tab::Controls);
                }
            } else if self.cfg.battery_notices && d.pct <= 15 && prev.map_or(true, |p| p.pct > 15) {
                self.show_notice(ui::G_BATTERY, "Bateria fraca".into(), format!("{} · {}%", d.name, d.pct), Tab::Controls);
            }
        }
        if list != self.bat_list {
            log(&format!("bateria: {}", list.iter().map(|d| format!("{} {}%", d.name, d.pct)).collect::<Vec<_>>().join(", ")));
        }
        self.bat_list = list;
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- timer rápido e cronômetro ----------

    fn timer_left(&self) -> Option<u32> {
        match (self.timer_end, self.timer_paused) {
            (Some(end), _) => Some(end.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32),
            (None, Some(left)) => Some(left),
            _ => None,
        }
    }

    fn sw_secs(&self) -> Option<u32> {
        let run = self.sw_start.map(|t| t.elapsed()).unwrap_or_default();
        let total = self.sw_acc + run;
        (self.sw_start.is_some() || !total.is_zero()).then(|| total.as_secs() as u32)
    }

    fn quick_view(&self) -> ui::Quick {
        ui::Quick { timer: self.timer_left().map(|l| (self.timer_end.is_some(), l)), timer_min: self.timer_min, sw: self.sw_secs().map(|v| (self.sw_start.is_some(), v)) }
    }

    /// O relógio da ilha fechada: foco primeiro, depois timer, depois cronômetro.
    fn pill_timer(&self) -> ui::Focus {
        let f = self.focus_view();
        if f.active {
            return f;
        }
        if let Some(left) = self.timer_left() {
            return ui::Focus { left, running: self.timer_end.is_some(), active: true, ..Default::default() };
        }
        if let Some(v) = self.sw_secs() {
            return ui::Focus { left: v, running: self.sw_start.is_some(), active: true, ..Default::default() };
        }
        f
    }

    fn sync_quick_timer(&self) {
        unsafe {
            if self.timer_end.is_some() || self.sw_start.is_some() {
                SetTimer(self.hwnd, T_QUICK, 1000, None);
            } else {
                let _ = KillTimer(self.hwnd, T_QUICK);
            }
        }
    }

    fn toggle_timer(&mut self) {
        let now = Instant::now();
        if let Some(end) = self.timer_end.take() {
            self.timer_paused = Some(end.saturating_duration_since(now).as_secs_f32().ceil() as u32);
        } else {
            let left = self.timer_paused.take().unwrap_or(self.timer_min.max(1) * 60);
            self.timer_end = Some(now + std::time::Duration::from_secs(left as u64));
        }
        self.sync_quick_timer();
        self.paint();
    }

    fn reset_timer(&mut self) {
        self.timer_end = None;
        self.timer_paused = None;
        self.sync_quick_timer();
        self.paint();
    }

    fn toggle_stopwatch(&mut self) {
        match self.sw_start.take() {
            Some(t) => self.sw_acc += t.elapsed(),
            None => self.sw_start = Some(Instant::now()),
        }
        self.sync_quick_timer();
        self.paint();
    }

    fn reset_stopwatch(&mut self) {
        self.sw_start = None;
        self.sw_acc = std::time::Duration::ZERO;
        self.sync_quick_timer();
        self.paint();
    }

    fn quick_tick(&mut self) {
        if self.timer_end.is_some() && self.timer_left() == Some(0) {
            self.timer_end = None;
            self.timer_paused = None;
            unsafe {
                let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
            }
            let mins = self.timer_min;
            self.show_notice(ui::G_HOURGLASS, "Timer acabou".into(), format!("{mins} min"), Tab::Controls);
        }
        self.sync_quick_timer();
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- Spotify ----------

    fn spotify_changed(&mut self) {
        let played = self.spotify.state.lock().unwrap().played.take();
        match played {
            Some(spotify::Played::Playing(d)) => self.show_notice(ui::G_MUSIC, "Tocando".into(), d, Tab::Media),
            Some(spotify::Played::Open(uri, d, why)) => {
                launcher_sys::open(&uri);
                self.show_notice(ui::G_MUSIC, d, why, Tab::Media);
            }
            Some(spotify::Played::Failed(why)) => self.show_notice(ui::G_WARN, "Spotify".into(), why, Tab::Media),
            None => {}
        }
        let st = self.spotify.state.lock().unwrap().clone();
        if st.error.is_some() && st.error != self.spot.error {
            self.show_notice(ui::G_WARN, "Spotify".into(), st.error.clone().unwrap_or_default(), Tab::Media);
        }
        self.spot = st;
        self.refresh_spotify_label();
        if !self.animating() {
            self.paint();
        }
    }

    fn refresh_spotify_label(&mut self) {
        self.set_view.spotify_label = if self.spot.connected {
            "Desconectar".into()
        } else if self.cfg.spotify_client_id.trim().is_empty() {
            "Falta o Client ID".into()
        } else {
            "Conectar".into()
        };
    }

    // ---------- celular (KDE Connect) ----------

    /// Liga ou desliga o serviço conforme a config.
    fn update_phone(&mut self) {
        if !self.cfg.phone {
            if self.phone.take().is_some() {
                log("celular: desligado");
                explorer::set_phone(None);
            }
            self.phone_devs.clear();
            self.phone_reply = None;
            return;
        }
        if self.phone.is_some() {
            return;
        }
        let hwnd = self.hwnd.0 as isize;
        let dir = config::dir();
        let d2 = dir.clone();
        let store = phone::Storage {
            load: Box::new(move |k| std::fs::read_to_string(dir.join(k)).ok()),
            save: Box::new(move |k, v| {
                let _ = std::fs::create_dir_all(&d2);
                let _ = std::fs::write(d2.join(k), v);
            }),
            load_secret: Box::new(|k| gcal::load_secret(k)),
            save_secret: Box::new(|k, v| gcal::save_secret(k, v)),
        };
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Ilhota".into());
        let notify = Box::new(move || unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_PHONE, WPARAM(0), LPARAM(0));
        });
        match phone::start(&name, store, notify) {
            Ok(p) => {
                self.phone_name = p.state.lock().unwrap().my_name.clone();
                log(&format!("celular: ligado como \"{}\"", self.phone_name));
                explorer::set_phone(Some(p.handle()));
                self.phone = Some(p);
                self.phone_changed();
            }
            Err(e) => {
                log(&format!("celular: não ligou: {e}"));
                self.show_notice(ui::G_WARN, "Celular não ligou".into(), e, self.tab);
            }
        }
    }

    /// O aparelho mostrado na aba (o que pede atenção, senão o conectado).
    fn phone_current(&self) -> Option<&phone::Device> {
        let d = &self.phone_devs;
        d.iter().find(|d| d.connected && (d.pairing.is_some() || d.ringing.is_some())).or_else(|| d.iter().find(|d| d.connected)).or_else(|| d.first())
    }

    fn update_changed(&mut self) {
        let Some(u) = &self.updater else { return };
        let evs: Vec<update::Event> = u.events.lock().unwrap().drain(..).collect();
        for e in evs {
            match e {
                update::Event::Ready(v, path, notes) => {
                    let sub = if notes.is_empty() { "Clique para atualizar".to_string() } else { format!("{notes} · clique para atualizar") };
                    self.show_notice(ui::G_SYNC, format!("Ilhota {v} disponível"), sub, Tab::Media);
                    self.update_notice = Some(path);
                    // fica mais tempo que um aviso comum
                    unsafe {
                        SetTimer(self.hwnd, T_OSD, 12_000, None);
                    }
                }
                update::Event::UpToDate => self.show_notice(ui::G_SYNC, "Ilhota está atualizada".into(), format!("versão {}", update::CURRENT), Tab::Media),
                update::Event::Failed(e) => self.show_notice(ui::G_SYNC, "Não deu para procurar atualização".into(), e, Tab::Media),
            }
        }
    }

    fn discord_changed(&mut self) {
        let st = self.discord.snapshot();
        let was = std::mem::replace(&mut self.discord_st, st);
        // mutaram você pelo Discord (atalho, outro app): aviso rápido se a aba não está aberta
        let now = &self.discord_st;
        if self.cfg.discord && now.in_call() && was.in_call() && (now.mute != was.mute || now.deaf != was.deaf) && !(self.open.value > 0.5 && self.tab == Tab::Discord) {
            let (title, glyph) = match (now.deaf, now.mute) {
                (true, _) => ("Ensurdecido no Discord", ui::G_DEAF),
                (false, true) => ("Mutado no Discord", ui::G_MIC_OFF),
                _ => ("Microfone ligado no Discord", ui::G_MIC),
            };
            let sub = if now.channel.is_empty() { "Chamada privada".to_string() } else { now.channel.clone() };
            self.show_notice(glyph, title.into(), sub, Tab::Discord);
            return;
        }
        if self.cfg.discord {
            self.paint();
        }
    }

    fn phone_changed(&mut self) {
        let Some(p) = &self.phone else { return };
        let (devs, events) = {
            let mut st = p.state.lock().unwrap();
            (st.devices.clone(), std::mem::take(&mut st.events))
        };
        self.phone_devs = devs;
        for e in events {
            use phone::Event as E;
            let (glyph, title, sub, long) = match e {
                E::Notif { app, title, text, .. } => {
                    if !self.cfg.phone_notices {
                        continue;
                    }
                    let t = if title.is_empty() { app.clone() } else { title };
                    // "WhatsApp · Chego em 10 min": dá para saber de onde veio
                    let sub = match (app.is_empty() || app == t, text.is_empty()) {
                        (_, true) => app,
                        (true, false) => text,
                        (false, false) => format!("{app} · {text}"),
                    };
                    let long = sub.chars().count() > 40;
                    (ui::G_PHONE, t, sub, long)
                }
                E::Ringing { who } => (ui::G_CALL, format!("{who} ligando"), "Celular · aba Celular silencia".into(), true),
                E::Missed { who } => (ui::G_CALL, "Ligação perdida".into(), who, false),
                E::PairRequest { device, code } => (ui::G_PHONE, format!("{device} quer parear"), format!("Código {code} · confirme na aba Celular"), true),
                E::Paired { device } => (ui::G_CHECK, "Celular pareado".into(), device, false),
                E::Unpaired { device } => (ui::G_INFO, "Pareamento desfeito".into(), device, false),
                E::Ping { device } => (ui::G_PHONE, "Ping".into(), device, false),
                E::LowBattery { device, pct } => (ui::G_BATTERY, "Bateria fraca".into(), format!("{device} · {pct}%"), false),
            };
            log(&format!("celular: {title} | {}", sub.chars().take(60).collect::<String>()));
            self.show_notice(glyph, title, sub, Tab::Phone);
            if long {
                unsafe { SetTimer(self.hwnd, T_OSD, (self.cfg.notice_ms * 3).max(8000), None) };
            }
        }
        if !self.animating() {
            self.paint();
        }
    }

    fn phone_send(&mut self) {
        let Some((dev, rid, _, text, _)) = self.phone_reply.take() else { return };
        self.end_keyboard();
        if !text.trim().is_empty() {
            if let Some(p) = &self.phone {
                p.send(phone::Cmd::Reply { device: dev, reply_id: rid, text: text.trim().to_string() });
            }
            self.show_notice(ui::G_CHECK, "Resposta enviada".into(), text.chars().take(60).collect(), Tab::Phone);
        }
        self.paint();
    }

    // ---------- lançador ----------

    fn toggle_launcher(&mut self) {
        if self.launcher.is_some() {
            self.close_launcher();
        } else {
            self.open_launcher();
        }
    }

    fn open_launcher(&mut self) {
        if self.hidden || self.game.is_some() {
            return;
        }
        if self.settings_open() {
            self.end_edit(true);
        }
        if self.compose.take().is_some() {
            self.end_keyboard();
        }
        self.launcher = Some(launcher::State::default());
        self.learn.top = if self.cfg.launcher_recent && self.cfg.launcher_learn { 3 } else { 0 };
        self.learn.pins = launcher::pins_from(&self.cfg.launcher_pins);
        self.learn.recent = if self.cfg.launcher_recent { launcher_sys::recent_files(4) } else { Vec::new() };
        self.learn.layouts = layouts::names();
        self.learn.countdowns = self.countdowns();
        self.launcher_search();
        if !self.set_big {
            self.set_big = true;
            self.layout();
        }
        if self.set_mix.go(1.0) {
            self.start_anim();
        }
        self.animate_to(1.0);
        self.begin_keyboard();
        let hwnd = self.hwnd.0 as isize;
        self.indexer.refresh(move || unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_LAUNCH_INDEX, WPARAM(0), LPARAM(0));
        });
    }

    fn close_launcher(&mut self) {
        if self.launcher.take().is_none() {
            return;
        }
        self.end_keyboard();
        self.r.remove_prefix("lnch:");
        if self.tab == Tab::Settings {
            self.tab = Tab::Media;
        }
        if self.set_mix.go(0.0) {
            self.start_anim();
        }
        self.animate_to(0.0);
    }

    /// Refaz a lista de resultados (texto mudou ou o índice ficou pronto).
    fn launcher_search(&mut self) {
        let query = self.launcher.as_ref().map(|l| l.query.clone()).unwrap_or_default();
        let extra = self.online_item(&query);
        let Some(l) = self.launcher.as_mut() else { return };
        let idx = self.indexer.index.lock().unwrap();
        let empty = launcher::Index::default();
        let index = idx.as_ref().map(|(i, _)| i).unwrap_or(&empty);
        let clips: &[String] = if self.cfg.launcher_clipboard { &self.clips } else { &[] };
        // aprender desligado: os recentes ainda aparecem, mas sem o peso do uso
        let no_usage;
        let learn = if self.cfg.launcher_learn {
            &self.learn
        } else {
            no_usage = launcher::Learn { recent: self.learn.recent.clone(), ..Default::default() };
            &no_usage
        };
        l.results = launcher::search_with(&l.query, index, clips, learn);
        drop(idx);
        if let Some(it) = extra {
            l.results.insert(0, it);
            l.results.truncate(launcher::MAX_RESULTS);
        }
        l.sel = l.sel.min(l.results.len().saturating_sub(1));
        // ícones dos programas e arquivos que vão aparecer
        let targets: Vec<String> = l.results.iter().filter(|i| matches!(i.kind, launcher::Kind::App | launcher::Kind::File | launcher::Kind::Folder)).map(|i| i.target.clone()).collect();
        let size = (24.0 * self.scale()).round() as i32;
        for t in targets {
            let key = ui::launcher_icon_key(&t);
            if !self.r.has_image(&key) {
                match launcher_sys::icon(&t, size.max(16)) {
                    Some(bmp) => {
                        self.r.add_hbitmap(&key, bmp);
                    }
                    None => self.r.add_marker(&key),
                }
            }
        }
        if !self.animating() {
            self.paint();
        }
    }

    fn launcher_char(&mut self, ch: u32) {
        let Some(l) = self.launcher.as_mut() else { return };
        if let Some(ans) = &l.answer {
            match ch {
                0x1B => {
                    l.answer = None;
                    self.paint();
                    return;
                }
                0x0D => {
                    if let (Some(t), false) = (ans.text.clone(), ans.error) {
                        set_clipboard(&t);
                        self.close_launcher();
                        self.show_notice(ui::G_COPY, "Resposta copiada".into(), t.chars().take(60).collect(), self.tab);
                    }
                    return;
                }
                _ => l.answer = None, // digitou: volta para a busca
            }
        }
        match ch {
            0x1B => return self.close_launcher(),
            0x0D if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0 as i32) } < 0 => return self.launcher_extra(LaunchExtra::CopyPath),
            0x0D => return self.launcher_run(false),
            0x10 => return self.launcher_extra(LaunchExtra::Shelf), // Ctrl+P
            0x04 => return self.launcher_extra(LaunchExtra::Pin),   // Ctrl+D
            0x0A => return self.launcher_run(true), // Ctrl+Enter
            0x7F => {
                // Ctrl+Backspace: apaga a palavra
                let v: Vec<char> = l.query.chars().collect();
                let mut i = l.caret;
                while i > 0 && v[i - 1] == ' ' {
                    i -= 1;
                }
                while i > 0 && v[i - 1] != ' ' {
                    i -= 1;
                }
                l.query = v[..i].iter().chain(v[l.caret..].iter()).collect();
                l.caret = i;
            }
            0x01 => {
                // Ctrl+A: limpa
                l.query.clear();
                l.caret = 0;
            }
            _ => edit_char(&mut l.query, &mut l.caret, ch),
        }
        l.sel = 0;
        self.launcher_search();
    }

    fn launcher_key(&mut self, vk: u16) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_TAB, VK_UP};
        let Some(l) = self.launcher.as_mut() else { return false };
        let n = l.query.chars().count();
        let count = l.results.len();
        match vk {
            v if v == VK_DOWN.0 || v == VK_TAB.0 => l.sel = if count == 0 { 0 } else { (l.sel + 1) % count },
            v if v == VK_UP.0 => l.sel = if count == 0 { 0 } else { (l.sel + count - 1) % count },
            v if v == VK_LEFT.0 => l.caret = l.caret.saturating_sub(1),
            v if v == VK_RIGHT.0 => l.caret = (l.caret + 1).min(n),
            v if v == VK_HOME.0 => l.caret = 0,
            v if v == VK_END.0 => l.caret = n,
            v if v == VK_DELETE.0 => {
                if l.caret < n {
                    let mut v: Vec<char> = l.query.chars().collect();
                    v.remove(l.caret);
                    l.query = v.into_iter().collect();
                    l.sel = 0;
                    self.launcher_search();
                    return true;
                }
            }
            _ => return false,
        }
        self.paint();
        true
    }

    /// Shift+Enter copia o caminho, Ctrl+P guarda na Prateleira, Ctrl+D fixa nos favoritos.
    fn launcher_extra(&mut self, what: LaunchExtra) {
        use launcher::Kind;
        let Some(item) = self.launcher.as_ref().and_then(|l| l.results.get(l.sel)).cloned() else { return };
        let is_path = matches!(item.kind, Kind::File | Kind::Folder | Kind::App) && !item.target.starts_with("shell:");
        if !is_path {
            return;
        }
        // recentes do Windows são atalhos .lnk: usa o destino quando der
        let path = launcher_sys::resolve(&item.target);
        match what {
            LaunchExtra::CopyPath => {
                set_clipboard(&path);
                self.close_launcher();
                self.show_notice(ui::G_COPY, "Caminho copiado".into(), path.chars().take(60).collect(), self.tab);
            }
            LaunchExtra::Shelf => {
                self.close_launcher();
                shelf::merge(&mut self.shelf_items, vec![std::path::PathBuf::from(&path)]);
                shelf::save(&self.shelf_items);
                self.show_notice(ui::G_SHELF, "Na Prateleira".into(), item.title.clone(), Tab::Shelf);
            }
            LaunchExtra::Pin => {
                let (pins, on) = launcher::toggle_pin(&self.cfg.launcher_pins, &path);
                self.cfg.launcher_pins = pins;
                self.learn.pins = launcher::pins_from(&self.cfg.launcher_pins);
                self.pending_save.push("launcher_pins");
                self.save_settings();
                self.launcher_search();
                let msg = if on { "Fixado nos favoritos" } else { "Saiu dos favoritos" };
                if let Some(l) = self.launcher.as_mut() {
                    l.sel = l.results.iter().position(|i| i.target == path || i.target == item.target).unwrap_or(0);
                }
                log(&format!("lançador: {msg}: {path}"));
                self.paint();
            }
        }
    }

    /// Enter: abre/roda o resultado escolhido. `alt` (Ctrl+Enter): mostra na pasta.
    fn launcher_run(&mut self, alt: bool) {
        use launcher::{Cmd, Kind};
        use media::Cmd as Cmd_;
        let Some(item) = self.launcher.as_ref().and_then(|l| l.results.get(l.sel)).cloned() else { return };
        if let Kind::Command(Cmd::Ask(q)) = &item.kind {
            return self.ask_start(q.clone()); // a resposta aparece no próprio lançador
        }
        self.close_launcher();
        log(&format!("lançador: {:?} {}", std::mem::discriminant(&item.kind), item.title));
        // recentes do Windows (.lnk) não contam: o atalho muda de nome a cada uso
        if self.cfg.launcher_learn && item.sub != "Recente" {
            self.learn.usage.record(&item, notes::now_unix());
            self.learn.usage.save(&config::dir().join("lancador.json"));
        }
        match item.kind {
            Kind::App => launcher_sys::open(&item.target),
            Kind::File | Kind::Folder if alt => {
                let p = std::path::Path::new(&item.target);
                explorer::open_folder(p.parent().unwrap_or(p), Some(p));
            }
            Kind::Folder if std::path::Path::new(&item.target).is_dir() => explorer::open_folder(std::path::Path::new(&item.target), None),
            Kind::File | Kind::Folder => launcher_sys::open(&item.target),
            Kind::Answer | Kind::Clip => {
                set_clipboard(&item.target);
                let shown: String = item.target.chars().take(60).collect();
                self.show_notice(ui::G_COPY, "Copiado".into(), shown, self.tab);
            }
            Kind::Web => launcher_sys::open(&launcher::web_url(&self.cfg.launcher_search_url, &item.target)),
            Kind::Site => launcher_sys::open(&item.target),
            Kind::Command(c) => match c {
                Cmd::Timer(0) => self.toggle_timer(),
                Cmd::Timer(m) => {
                    self.timer_min = m;
                    self.timer_end = None;
                    self.timer_paused = None;
                    self.toggle_timer();
                }
                Cmd::Focus => self.toggle_focus(),
                Cmd::Stopwatch => self.toggle_stopwatch(),
                Cmd::PlayPause => self.media.send(Cmd_::TogglePlay),
                Cmd::Next => self.media.send(Cmd_::Next),
                Cmd::Prev => self.media.send(Cmd_::Prev),
                Cmd::Settings => self.open_settings(),
                Cmd::Explorer => explorer::toggle(self.theme.accent),
                Cmd::Shelf => {
                    self.tab = Tab::Shelf;
                    self.animate_to(1.0);
                }
                Cmd::Capture => self.start_capture(),
                Cmd::Profile(p) => self.set_profile(p),
                Cmd::Remind(at, text) => {
                    if self.notes.add(&text) {
                        if let Some(n) = self.notes.items.first_mut() {
                            n.remind_at = Some(at);
                        }
                        self.notes.save();
                        log(&format!("lembrete: {text} em {} s", at - notes::now_unix()));
                        self.show_notice(ui::G_BELL, "Lembrete criado".into(), format!("{text} · {}", item.sub), Tab::Notes);
                    }
                }
                Cmd::Join => match self.join_index().and_then(|i| self.cal_state.events.get(i)).cloned() {
                    Some(e) => {
                        log(&format!("reunião: entrando em {}", e.title));
                        launcher_sys::open(&e.link);
                    }
                    None => self.show_notice(ui::G_CAM, "Nenhuma reunião agora".into(), "Só as da agenda, com link, perto da hora".into(), Tab::Today),
                },
                Cmd::Spotify(q) => {
                    if self.spot.connected {
                        self.spotify.send(spotify::Cmd::Play(q.clone()));
                    } else {
                        // sem login: abre a busca no app do Spotify
                        launcher_sys::open(&format!("spotify:search:{}", q.replace(' ', "%20")));
                    }
                }
                Cmd::Lock => {
                    let _ = std::process::Command::new("rundll32.exe").args(["user32.dll,LockWorkStation"]).spawn();
                }
                Cmd::Ocr => self.start_ocr(),
                Cmd::ColorPick => self.start_picker(),
                Cmd::AudioOut(w) => self.switch_output(&w),
                Cmd::LayoutSave(n) => {
                    let count = layouts::save(&n);
                    log(&format!("layout: salvou {n} ({count} janelas)"));
                    self.show_notice(ui::G_WINDOWS, format!("Layout \"{n}\" salvo"), format!("{count} janelas · \"layout {n}\" arruma de novo"), self.tab);
                }
                Cmd::LayoutLoad(n) => self.load_layout(&n),
                Cmd::LayoutDelete(n) => {
                    if layouts::delete(&n) {
                        self.show_notice(ui::G_WINDOWS, format!("Layout \"{n}\" apagado"), String::new(), self.tab);
                    }
                }
                Cmd::Ask(_) => {}
            },
        }
    }

    /// Algo foi copiado: guarda o texto (respeita quem pede para não guardar,
    /// como gerenciadores de senha).
    fn clipboard_changed(&mut self) {
        if let Some(t) = self.capture_pending {
            if t.elapsed() > std::time::Duration::from_secs(180) {
                self.capture_pending = None;
            } else if !self.try_capture() {
                // o recorte às vezes avisa antes de a imagem estar pronta
                self.capture_tries = 0;
                unsafe { SetTimer(self.hwnd, T_CAPTURE, 300, None) };
            }
        }
        if !self.cfg.launcher_clipboard {
            return;
        }
        if clipboard_private() {
            return;
        }
        let Some(t) = clipboard_text() else { return };
        if t.trim().is_empty() || t.len() > 20_000 {
            return;
        }
        self.clips.retain(|c| *c != t);
        self.clips.insert(0, t);
        self.clips.truncate(30);
    }

    // ---------- atividades ao vivo ----------

    fn activity_changed(&mut self) {
        let (list, ended) = {
            let mut st = self.acts.lock().unwrap();
            (st.list.clone(), std::mem::take(&mut st.ended))
        };
        for e in ended {
            log(&format!("atividade: {} → {:?} ({})", e.title, e.how, activity::took_text(e.took)));
            let glyph = if e.how == activity::End::Done { ui::G_CHECK } else { ui::G_ERROR };
            let detail = if e.detail.is_empty() && !e.took.is_zero() { activity::took_text(e.took) } else { e.detail.clone() };
            self.show_notice(glyph, e.title, detail, Tab::Media);
        }
        let had = !self.act_list.is_empty();
        if list.len() > self.act_list.len() {
            if let Some(n) = list.last() {
                log(&format!("atividade: começou {} ({})", n.id, n.title));
            }
        }
        self.act_list = list;
        self.push_dock();
        unsafe {
            if self.act_list.is_empty() {
                let _ = KillTimer(self.hwnd, T_ACTIVITY);
            } else if !had {
                SetTimer(self.hwnd, T_ACTIVITY, 1000, None);
            }
        }
        if self.act_list.is_empty() && self.tab == Tab::Activity {
            self.tab = Tab::Media;
        }
        self.update_claude();
        self.update_live();
        if !self.animating() {
            self.paint();
        }
    }

    /// A cada segundo enquanto há atividade: tira as abandonadas e atualiza o tempo.
    fn activity_tick(&mut self) {
        if self.acts.lock().unwrap().prune() {
            self.activity_changed();
            return;
        }
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- GitHub ----------

    fn github_changed(&mut self) {
        let (running, done, err) = {
            let mut st = self.github.state.lock().unwrap();
            (st.running.clone(), std::mem::take(&mut st.done), st.error.clone())
        };
        for d in done {
            log(&format!("github: {} · {} → {}", d.repo, d.name, d.conclusion));
            let (glyph, title) = match d.conclusion.as_str() {
                "success" => (ui::G_CHECK, format!("{} passou", d.name)),
                "cancelled" => (ui::G_INFO, format!("{} cancelado", d.name)),
                _ => (ui::G_ERROR, format!("{} falhou", d.name)),
            };
            let _ = d.ok;
            self.show_notice(glyph, title, d.repo.clone(), Tab::Media);
        }
        if let Some(e) = err {
            log(&e);
        }
        if running != self.gh_running {
            self.gh_running = running;
            self.update_claude();
        }
    }

    // ---------- câmera e microfone ----------

    /// Timer, foco ou cronômetro no relógio da dock.
    fn push_dock_timer(&self) {
        if !self.cfg.dock {
            return;
        }
        let f = self.focus_view();
        let t = if f.active {
            let total = if f.brk { self.break_len() } else { self.cfg.focus_minutes.max(1) * 60 };
            Some((f.left, Some(total), if f.brk { "pausa" } else { "foco" }, f.running))
        } else if let Some(l) = self.timer_left() {
            Some((l, Some(self.timer_min.max(1) * 60), "timer", self.timer_end.is_some()))
        } else {
            self.sw_secs().map(|v| (v, None, "cronômetro", self.sw_start.is_some()))
        };
        dock_win::set_timer(t.map(|(left, total, what, running)| {
            let time = if left >= 3600 { format!("{}:{:02}:{:02}", left / 3600, left / 60 % 60, left % 60) } else { format!("{}:{:02}", left / 60, left % 60) };
            let label = if running { what.to_string() } else { format!("{what} · parado") };
            let frac = total.map(|t| 1.0 - left as f32 / t.max(1) as f32);
            (time, label, frac)
        }));
    }

    fn privacy_changed(&mut self) {
        let now = self.privacy.state.lock().unwrap().clone();
        if self.cfg.notice_privacy {
            let new_cam: Vec<String> = now.cam.iter().filter(|a| !self.in_use.cam.contains(a)).cloned().collect();
            let new_mic: Vec<String> = now.mic.iter().filter(|a| !self.in_use.mic.contains(a)).cloned().collect();
            if !new_cam.is_empty() {
                self.show_notice(ui::G_CAM, "Câmera em uso".into(), new_cam.join(", "), Tab::Media);
            } else if !new_mic.is_empty() {
                self.show_notice(ui::G_MIC, "Microfone em uso".into(), new_mic.join(", "), Tab::Media);
            }
        }
        if now != self.in_use {
            log(&format!("privacidade: câmera {:?} · microfone {:?}", now.cam, now.mic));
        }
        self.in_use = now;
        self.push_dock();
        self.update_call();
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- prateleira ----------

    fn shelf_view(&mut self) -> Vec<ui::ShelfItem> {
        if self.tab != Tab::Shelf || self.open.value <= 0.0 {
            return self.shelf_items.iter().map(|_| ui::ShelfItem { name: String::new(), key: String::new() }).collect();
        }
        let mut out = Vec::with_capacity(self.shelf_items.len());
        for p in &self.shelf_items {
            let key = format!("shelf:{}", p.display());
            if !self.r.has_image(&key) {
                let (icon, _) = explorer::shell::icon_and_type(p, p.is_dir(), true);
                if let Some(h) = icon {
                    self.r.add_hicon(&key, h);
                    explorer::shell::destroy_icon(h);
                }
            }
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string());
            out.push(ui::ShelfItem { name, key });
        }
        out
    }

    fn shelf_msg(&mut self, wp: usize) {
        if !self.cfg.shelf || self.hidden || self.game.is_some() {
            return;
        }
        match wp {
            1 => {
                self.shelf_hover = true;
                if !self.settings_open() {
                    self.tab = Tab::Shelf;
                    self.tab_hint = None;
                    unsafe {
                        let _ = KillTimer(self.hwnd, T_LEAVE);
                    }
                    self.animate_to(1.0);
                }
            }
            2 => {
                let new = shelf::take_dropped();
                log(&format!("prateleira: +{} item(ns)", new.len()));
                shelf::merge(&mut self.shelf_items, new);
                shelf::save(&self.shelf_items);
                self.shelf_hover = false;
                self.mouse_leave();
            }
            _ => {
                self.shelf_hover = false;
                self.mouse_leave();
            }
        }
        if !self.animating() {
            self.paint();
        }
    }

    fn shelf_paths(&self, act: ui::Action) -> Vec<std::path::PathBuf> {
        match act {
            ui::Action::ShelfOpen(i) => self.shelf_items.get(i as usize).cloned().into_iter().collect(),
            ui::Action::ShelfAll => self.shelf_items.clone(),
            _ => Vec::new(),
        }
    }

    /// Voltou do arrasto: tira o que foi movido para outro lugar.
    fn after_shelf_drag(&mut self) {
        self.shelf_items.retain(|p| p.exists());
        shelf::save(&self.shelf_items);
        self.hovered = None;
        self.mouse_leave();
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- downloads e cópias ----------

    /// Manda para a dock: notificações por app e barras de progresso.
    fn push_dock(&self) {
        if !self.cfg.dock {
            return;
        }
        let mut badges: Vec<(String, u32)> = Vec::new();
        for n in self.sys_state.notifs.iter().filter(|n| !n.app.is_empty()) {
            match badges.iter_mut().find(|b| b.0 == n.app) {
                Some(b) => b.1 += 1,
                None => badges.push((n.app.clone(), 1)),
            }
        }
        let mut progress: Vec<(Vec<String>, Option<f32>)> = Vec::new();
        for t in &self.transfers {
            if t.copy {
                progress.push((vec!["explorer".into()], t.pct));
            } else {
                let mut who: Vec<String> = downloads_dir().map(|d| dock_win::folder_key(&d)).into_iter().collect();
                who.extend(dock_win::BROWSERS.iter().map(|b| b.to_string()));
                progress.push((who, t.pct));
            }
        }
        for a in &self.act_list {
            let who = if a.id.starts_with("steam-") {
                "steam"
            } else if a.id.starts_with("epic-") {
                "epicgameslauncher"
            } else {
                continue;
            };
            progress.push((vec![who.into()], a.progress));
        }
        dock_win::set_status(dock_win::Status { badges, progress, cam: self.in_use.cam.clone(), mic: self.in_use.mic.clone() });
    }

    fn poll_transfers(&mut self) {
        if !self.cfg.transfers {
            unsafe {
                let _ = KillTimer(self.hwnd, T_TRANSFER);
            }
            if !self.transfers.is_empty() {
                self.transfers.clear();
                self.update_claude();
            }
            return;
        }
        let (list, done) = self.transfer_w.poll();
        let changed = list.len() != self.transfers.len() || list.iter().zip(&self.transfers).any(|(a, b)| a.key != b.key || a.bytes != b.bytes || a.pct != b.pct);
        for t in list.iter().filter(|t| !self.transfers.iter().any(|o| o.key == t.key)) {
            log(&format!("transferência: começou {}", t.name));
        }
        self.transfers = list;
        for d in done {
            match &d {
                transfer::Finished::Download(p) => {
                    log(&format!("transferência: download concluído {}", p.display()));
                    if let Some(dl) = downloads_dir() {
                        dock_win::nudge_download(&dl.display().to_string());
                    }
                }
                transfer::Finished::Copy => log("transferência: cópia concluída"),
            }
            if !self.cfg.notice_transfers {
                continue;
            }
            match d {
                transfer::Finished::Download(path) => {
                    if self.cfg.downloads_to_shelf && path.exists() {
                        shelf::merge(&mut self.shelf_items, vec![path.clone()]);
                        shelf::save(&self.shelf_items);
                    }
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    self.show_notice(ui::G_DOWNLOAD, "Download concluído".into(), format!("{name} · clique para abrir"), Tab::Media);
                    self.notice_open = Some(path.display().to_string());
                }
                transfer::Finished::Copy => self.show_notice(ui::G_COPY, "Cópia concluída".into(), String::new(), Tab::Media),
            }
        }
        unsafe {
            if self.transfers.is_empty() {
                let _ = KillTimer(self.hwnd, T_TRANSFER);
            } else {
                SetTimer(self.hwnd, T_TRANSFER, 700, None);
            }
        }
        if changed {
            self.update_claude();
            self.push_dock();
        }
    }

    // ---------- Claude trabalhando ----------

    fn claude_event(&mut self, a: claude::Activity) {
        let key = if a.session.is_empty() { a.project.clone() } else { a.session.clone() };
        if a.state == "done" {
            self.claude_sess.retain(|c| c.key != key);
            return;
        }
        let waiting = a.state == "waiting";
        match self.claude_sess.iter_mut().find(|c| c.key == key) {
            Some(c) => {
                c.text = a.text;
                c.waiting = waiting;
                c.updated = Instant::now();
                if !a.project.is_empty() {
                    c.project = a.project;
                }
            }
            None => self.claude_sess.push(ClaudeSess { key, project: a.project, text: a.text, waiting, updated: Instant::now() }),
        }
    }

    /// Conversa mostrada (pedindo permissão primeiro, senão a mais recente) e quantas outras.
    fn claude_top(&self) -> Option<(&ClaudeSess, usize)> {
        let best = self.claude_sess.iter().max_by_key(|c| (c.waiting, c.updated))?;
        Some((best, self.claude_sess.len() - 1))
    }

    /// Decide se a ilha fechada mostra o Claude: sempre sem música; com música, em rodízio.
    fn update_claude(&mut self) {
        // conversa sem notícia há 20 min: o Claude foi fechado sem avisar
        self.claude_sess.retain(|c| c.updated.elapsed().as_secs() < 20 * 60);
        let active = (self.cfg.claude_activity && !self.claude_sess.is_empty()) || !self.transfers.is_empty() || !self.gh_running.is_empty() || !self.act_list.is_empty();
        let has_music = self.now.as_ref().is_some_and(|m| ui::has_media(&self.cfg, Some(m)));
        let waiting = self.claude_sess.iter().any(|c| c.waiting);
        let target = if !active {
            unsafe {
                let _ = KillTimer(self.hwnd, T_CLAUDE);
            }
            self.claude_turn = false;
            0.0
        } else if !has_music || waiting {
            unsafe {
                let _ = KillTimer(self.hwnd, T_CLAUDE);
            }
            self.claude_turn = false;
            1.0
        } else {
            if self.claude_mix.to < 0.5 && !self.claude_turn {
                // começa o rodízio pela música
                unsafe { SetTimer(self.hwnd, T_CLAUDE, CLAUDE_MUSIC_MS, None) };
            }
            if self.claude_turn { 1.0 } else { 0.0 }
        };
        if self.claude_mix.go(target) {
            self.start_anim();
        } else if !self.animating() {
            self.paint();
        }
    }

    fn claude_rotate(&mut self) {
        self.claude_turn = !self.claude_turn;
        unsafe { SetTimer(self.hwnd, T_CLAUDE, if self.claude_turn { CLAUDE_SHOW_MS } else { CLAUDE_MUSIC_MS }, None) };
        self.update_claude();
    }

    fn animating(&self) -> bool {
        self.open.active || self.mix.active || self.osd.active || self.lyrics_mix.active || self.claude_mix.active || self.set_mix.active || self.fit_w.active || self.size_mix.active
    }

    fn start_anim(&self) {
        self.frames.run(true);
    }

    fn animate_to(&mut self, target: f32) {
        if self.open.go(target) {
            self.start_anim();
        }
        if target > 0.5 {
            if let Some((tab, when)) = self.tab_hint.take() {
                if when.elapsed().as_secs_f32() < 8.0 {
                    self.tab = tab;
                }
            }
            self.stop_marquee();
            self.sampler.sample();
            unsafe { SetTimer(self.hwnd, T_TICK, 1000, None) };
        }
    }

    fn tick(&mut self) {
        let dur = self.cfg.animation_ms.max(1) as f32 / 1000.0;
        self.open.step(dur);
        self.mix.step(dur);
        self.osd.step(dur * 0.8);
        self.lyrics_mix.step(dur);
        self.claude_mix.step(dur);
        self.fit_w.step(dur);
        self.set_mix.step(dur);
        self.size_mix.step(dur);
        if !self.animating() {
            unsafe {
                if self.open.to < 0.5 {
                    let _ = KillTimer(self.hwnd, T_TICK);
                    self.net.reset();
                }
            }
            if self.set_big && self.set_mix.value <= 0.0 {
                self.set_big = false; // devolve a memória da janela grande
                self.layout();
            }
            if self.open.value < 0.01 && self.hovering {
                self.start_marquee(); // terminou de fechar com o ponteiro em cima
            }
        }
        self.paint();
    }

    /// Começa o letreiro se o título não cabe. Para sozinho depois de N voltas.
    fn start_marquee(&mut self) {
        if !self.cfg.marquee || self.open.value > 0.01 || self.lyrics_mix.to > 0.5 {
            return;
        }
        let Some(m) = self.now.as_ref().filter(|m| ui::has_media(&self.cfg, Some(m))) else { return };
        let s = self.r.scale;
        let shape = ui::island_shape(&self.cfg, s, self.r.width as f32, 0.0, 1.0, self.music_w, 0.0, false, 0.0, 0.0, 0.0);
        let boxw = ui::collapsed_title_box(shape.rect, s, self.pill_timer().active || self.badge().is_some()).w;
        let text = label(m);
        let tw = self.r.text_width(&text, ui::COLLAPSED_TITLE_SIZE * s, true);
        if tw <= boxw {
            self.stop_marquee();
            return;
        }
        self.marquee_len = tw + ui::MARQUEE_GAP * s;
        if self.marquee_start.is_none() {
            self.marquee_start = Some(Instant::now());
            unsafe { SetTimer(self.hwnd, T_MARQUEE, 33, None) };
        }
    }

    fn stop_marquee(&mut self) {
        if self.marquee_start.take().is_some() {
            unsafe {
                let _ = KillTimer(self.hwnd, T_MARQUEE);
            }
        }
    }

    fn marquee_tick(&mut self) {
        let Some(st) = self.marquee_start else { return };
        let speed = self.cfg.marquee_speed.max(1.0) * self.r.scale;
        let total = self.marquee_len * self.cfg.marquee_loops.max(1) as f32 / speed;
        if st.elapsed().as_secs_f32() >= total {
            self.stop_marquee();
        }
        if !self.animating() {
            self.paint();
        }
    }

    fn reload_config(&mut self) {
        // mudanças do painel ainda não salvas vão primeiro para o arquivo; senão o
        // recarregamento desfaria o que acabou de ser ligado
        self.save_settings();
        let (cfg, err) = config::load();
        if let Some(e) = err {
            eprintln!("config: {e}");
        }
        // a pasta também tem outros arquivos (log, token): nada mudou, nada faz
        if serde_json::to_value(&cfg).ok() == serde_json::to_value(&self.cfg).ok() {
            return;
        }
        self.apply_config(cfg);
    }

    fn apply_config(&mut self, cfg: Config) {
        dock_win::configure(self.hwnd, &cfg);
        self.push_agenda();
        if let Some(m) = self.now.as_ref() {
            dock_win::set_media(&m.app, &m.title, m.art.clone(), m.art_id, m.playing);
        }
        if cfg.spotify_client_id != self.cfg.spotify_client_id {
            self.spotify.send(spotify::Cmd::SetClient(cfg.spotify_client_id.clone()));
        }
        if cfg.github_repos != self.cfg.github_repos || cfg.github_token != self.cfg.github_token || cfg.github_status != self.cfg.github_status {
            self.github.send(github::Cmd::Config { repos: github::parse_repos(&cfg.github_repos), token: cfg.github_token.clone(), on: cfg.github_status });
        }
        if cfg.timer_minutes != self.cfg.timer_minutes {
            self.timer_min = cfg.timer_minutes.max(1);
        }
        shelf::ENABLED.store(cfg.shelf, std::sync::atomic::Ordering::Relaxed);
        games::ENABLED.store(cfg.game_downloads, std::sync::atomic::Ordering::Relaxed);
        self.frames.set_fps(cfg.fps);
        self.theme = Theme::from(&cfg);
        self.r.set_font(&cfg.font_family);
        if cfg.weather_city != self.cfg.weather_city {
            self.weather.set_place(&cfg.weather_city);
            if cfg.weather_city.trim().is_empty() {
                self.weather_now = None;
            }
        }
        if discord_keys(&cfg) != discord_keys(&self.cfg) {
            let (id, secret) = discord_keys(&cfg);
            self.discord.send(discord::Cmd::Config(id, secret));
        }
        if home_settings(&cfg) != home_settings(&self.cfg) {
            self.home.set(home_settings(&cfg));
        }
        if cfg.quotes != self.cfg.quotes || cfg.quote_alerts != self.cfg.quote_alerts {
            self.quotes.set(&cfg.quotes, &cfg.quote_alerts);
        }
        if cfg.football_team != self.cfg.football_team || cfg.football_leagues != self.cfg.football_leagues {
            self.football.set(&cfg.football_team, &cfg.football_leagues);
            if cfg.football_team.trim().is_empty() {
                self.football_now = None;
            }
        }
        if cfg.google_client_id != self.cfg.google_client_id || cfg.google_client_secret != self.cfg.google_client_secret {
            self.cal.send(gcal::Cmd::Configure(cfg.google_client_id.clone(), cfg.google_client_secret.clone()));
        }
        let phone_toggled = cfg.phone != self.cfg.phone;
        let lyrics_turned_on = cfg.lyrics && !self.cfg.lyrics;
        if !cfg.lyrics {
            self.lyrics_now = None;
            self.lyr.clear();
        }
        if self.tab != Tab::Settings && !ui::visible_tabs(&cfg, !self.act_list.is_empty()).iter().any(|(t, _)| *t == self.tab) {
            self.tab = Tab::Media;
        }
        self.cfg = cfg;
        self.update_app_accent();
        self.update_call();
        if lyrics_turned_on {
            self.request_lyrics();
        }
        self.update_lyrics_mix();
        let hotkey_changed = self.hotkey_text != hotkeys_key(&self.cfg);
        if self.autostart != self.cfg.start_with_windows {
            self.autostart = self.cfg.start_with_windows;
            install::set_autostart(self.autostart);
        }
        self.layout();
        explorer::set_defaults(self.cfg.own_explorer, self.theme.accent);
        self.update_hook();
        if hotkey_changed {
            self.hotkey_text = hotkeys_key(&self.cfg);
            self.update_hotkey();
        }
        if phone_toggled {
            self.update_phone();
        }
        if let Some(u) = &self.updater {
            u.auto.store(self.cfg.auto_update, std::sync::atomic::Ordering::Relaxed);
        }
        self.check_fullscreen();
        self.paint();
    }

    /// Registra os atalhos globais: explorador (Alt+X) e lançador (Alt+Espaço).
    fn update_hotkey(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(self.hwnd, HOTKEY_EXPLORER);
            let _ = UnregisterHotKey(self.hwnd, HOTKEY_LAUNCHER);
            for id in [HOTKEY_OCR, HOTKEY_COLOR, HOTKEY_AUDIO] {
                let _ = UnregisterHotKey(self.hwnd, id);
            }
        }
        // OCR, conta-gotas e saída de som (vazio = sem atalho)
        for (id, key, what) in [(HOTKEY_OCR, self.cfg.ocr_hotkey.clone(), "texto da tela"), (HOTKEY_COLOR, self.cfg.color_hotkey.clone(), "conta-gotas"), (HOTKEY_AUDIO, self.cfg.audio_out_hotkey.clone(), "saída de som")] {
            let Some((mods, vk)) = parse_hotkey(key.trim()) else { continue };
            if unsafe { RegisterHotKey(self.hwnd, id, mods | MOD_NOREPEAT, vk as u32).is_err() } {
                log(&format!("atalho {key} ({what}) já está em uso"));
            }
        }
        // Alt+Espaço é o padrão, mas o PowerToys Run também usa: tenta os vizinhos
        let wanted = self.cfg.launcher_hotkey.trim().to_string();
        let mut tries = vec![wanted.clone()];
        if wanted.eq_ignore_ascii_case("Alt+Space") {
            tries.extend(["Win+Alt+Space".to_string(), "Ctrl+Alt+Space".to_string()]);
        }
        let mut got = None;
        for k in tries.iter().filter(|k| !k.is_empty()) {
            if let Some((mods, vk)) = parse_hotkey(k) {
                if unsafe { RegisterHotKey(self.hwnd, HOTKEY_LAUNCHER, mods | MOD_NOREPEAT, vk as u32).is_ok() } {
                    got = Some(k.clone());
                    break;
                }
            }
        }
        self.launcher_key_text = got.clone().unwrap_or_default();
        match got {
            Some(k) if k != wanted => {
                log(&format!("lançador: {wanted} já está em uso (PowerToys?); usando {k}"));
                self.show_notice(ui::G_INFO, format!("Lançador: {}", key_label(&k)), format!("{} já é de outro programa", key_label(&wanted)), self.tab);
            }
            Some(k) => log(&format!("lançador: atalho {k}")),
            None if !wanted.is_empty() => {
                log(&format!("lançador: atalho {wanted} já está em uso"));
                self.show_notice(ui::G_WARN, format!("Atalho {} já está em uso", key_label(&wanted)), "Escolha outro em Configurações → Avançado".into(), self.tab);
            }
            None => {}
        }
        let Some((mods, vk)) = parse_hotkey(&self.cfg.explorer_hotkey) else { return };
        let ok = unsafe { RegisterHotKey(self.hwnd, HOTKEY_EXPLORER, mods | MOD_NOREPEAT, vk as u32).is_ok() };
        if !ok {
            let k = self.cfg.explorer_hotkey.clone();
            self.show_notice(ui::G_WARN, format!("Atalho {k} já está em uso"), "Escolha outro em Configurações → Avançado".into(), self.tab);
        }
    }

    /// Liga/desliga a captura das teclas de volume conforme a config.
    fn update_hook(&mut self) {
        let vol = self.cfg.replace_volume_keys && self.audio.is_some();
        let keys = self.cfg.dock && self.cfg.dock_hotkeys;
        HOOK_ON.store(vol, Ordering::Relaxed);
        HOOK_DOCK.store(keys, Ordering::Relaxed);
        HOOK_EXPLORER.store(self.cfg.own_explorer, Ordering::Relaxed);
        let want = vol || keys || self.cfg.own_explorer;
        unsafe {
            if want && self.kb_hook.is_invalid() {
                let hinst = GetModuleHandleW(None).unwrap_or_default();
                self.kb_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook), hinst, 0).unwrap_or_default();
            } else if !want && !self.kb_hook.is_invalid() {
                let _ = UnhookWindowsHookEx(self.kb_hook);
                self.kb_hook = HHOOK::default();
            }
        }
    }

    fn show_osd(&mut self, kind: OsdKind, value: f32, muted: bool) {
        let enabled = match kind {
            OsdKind::Volume | OsdKind::AppVolume => self.cfg.osd_volume,
            OsdKind::Brightness => self.cfg.osd_brightness,
            OsdKind::Notice => true,
            OsdKind::Charge => self.cfg.charge_animation,
        };
        if !enabled || self.hidden {
            return;
        }
        let changed = self.osd_kind != kind || (self.osd_value - value).abs() > 0.001 || self.osd_muted != muted;
        self.osd_kind = kind;
        self.osd_value = value;
        self.osd_muted = muted;
        if self.osd.go(1.0) {
            self.start_anim();
        }
        let ms = match kind {
            OsdKind::Notice => self.cfg.notice_ms,
            OsdKind::Charge => self.cfg.osd_ms.max(2600),
            _ => self.cfg.osd_ms,
        };
        unsafe { SetTimer(self.hwnd, T_OSD, ms.max(200), None) };
        if changed && !self.animating() {
            self.paint();
        }
    }

    fn show_notice(&mut self, glyph: char, title: String, sub: String, tab: Tab) {
        let urgent = glyph == ui::G_CALL; // ligação no celular sempre aparece
        // foco do Pomodoro: só o que importa (chamada, lembrete, agenda, timer, o que você pediu)
        let focusing = self.cfg.focus_silence && self.focus_end.is_some() && !self.focus_break;
        if focusing && ![ui::G_CALL, ui::G_TIMER, ui::G_BELL, ui::G_TODAY_PUB, ui::G_COPY, ui::G_CAPTURE, ui::G_CAM].contains(&glyph) {
            log(&format!("aviso silenciado (foco): {title}"));
            return;
        }
        if !urgent && (self.cfg.profile == "jogo" || (self.cfg.quiet_in_games && self.game.is_some())) {
            log(&format!("aviso silenciado: {title}"));
            return;
        }
        // no jogo a ilha é só a faixa: o aviso aparece nela por uns segundos
        if let Some(g) = self.game.as_mut() {
            let _ = glyph;
            g.msg = Some((if sub.is_empty() { title } else { format!("{title} · {sub}") }, Instant::now() + std::time::Duration::from_secs(6)));
            self.paint();
            return;
        }
        self.claude_notice = false;
        self.swatch = None;
        self.notice_open = None;
        self.notice_app = None;
        self.update_notice = None;
        {
            let low = title.to_lowercase();
            let mood = if self.cfg.face_routine && (glyph == ui::G_DOWNLOAD || glyph == ui::G_CHECK || glyph == ui::G_BALL) && !low.contains("falhou") {
                face::Mood::Party
            } else if glyph == ui::G_CHECK {
                face::Mood::Happy
            } else if ["falhou", "erro", "não deu", "não consegui"].iter().any(|k| low.contains(k)) {
                face::Mood::Stressed
            } else {
                face::Mood::Surprised
            };
            // dura o aviso e mais um pouco depois que ele recolhe
            self.face.react(mood, self.cfg.notice_ms as f32 / 1000.0 + 2.5, Instant::now());
            unsafe {
                SetTimer(self.hwnd, T_FACE, 50, None);
            }
        }
        self.osd_glyph = glyph;
        self.osd_title = title;
        self.osd_sub = sub;
        self.tab_hint = Some((tab, Instant::now()));
        // força redesenho mesmo se o pop-up já estava aberto com outro texto
        self.osd_kind = OsdKind::Notice;
        self.osd_value = -1.0;
        self.show_osd(OsdKind::Notice, 0.0, false);
    }

    fn sys_changed(&mut self) {
        let (snapshot, events) = {
            let mut st = self.sys.state.lock().unwrap();
            let ev: Vec<sys::Event> = st.events.drain(..).collect();
            (st.clone(), ev)
        };
        self.sys_state = snapshot;
        self.push_dock();
        let max_scroll = self.sys_state.notifs.len().saturating_sub(ui::notif_rows(&self.cfg));
        self.notif_scroll = self.notif_scroll.min(max_scroll);
        for e in events {
            match e {
                sys::Event::BtConnected(name) => {
                    // a bateria chega uns segundos depois de conectar
                    self.bat_connect.push((name.clone(), Instant::now()));
                    self.batteries.refresh(4000);
                    self.batteries.refresh(12000);
                    if self.cfg.notice_bluetooth {
                        self.show_notice(ui::G_BT, name, "Conectado".into(), Tab::Controls);
                    }
                }
                sys::Event::BtDisconnected(name) if self.cfg.notice_bluetooth => self.show_notice(ui::G_BT, name, "Desconectado".into(), Tab::Controls),
                sys::Event::Notification(n) if self.cfg.notice_notifications => {
                    let title = if n.app.is_empty() { n.title.clone() } else { format!("{} · {}", n.app, n.title) };
                    self.show_notice(ui::G_BELL, title, n.body.clone(), Tab::Notifs);
                    self.notice_app = Some(n.app.clone()).filter(|a| !a.is_empty());
                    dock_win::nudge(&n.app);
                }
                _ => {}
            }
        }
        if !self.animating() {
            self.paint();
        }
    }

    fn volume_key(&mut self, vk: u16) {
        let Some(a) = self.audio.as_ref() else { return };
        if vk == VK_VOLUME_UP.0 {
            a.change(0.02);
        } else if vk == VK_VOLUME_DOWN.0 {
            a.change(-0.02);
        } else if vk == VK_VOLUME_MUTE.0 {
            a.toggle_mute();
        }
        // mostra já (no 100% o Windows não manda evento, nada mudou)
        if let Some((v, m)) = a.get() {
            self.show_osd(OsdKind::Volume, v, m);
        }
    }

    fn wheel(&mut self, delta: i16) {
        if self.settings_open() && self.compose.is_some() {
            return;
        }
        if self.settings_open() {
            let s = self.r.scale;
            let max = settings::max_scroll(self.set_view.cat, s);
            self.set_view.scroll = (self.set_view.scroll - delta as f32 / 120.0 * 40.0 * s).clamp(0.0, max);
            self.paint();
            return;
        }
        if self.open.value > 0.5 && self.tab == Tab::Notifs {
            let max = self.sys_state.notifs.len().saturating_sub(ui::notif_rows(&self.cfg));
            self.notif_scroll = if delta < 0 { (self.notif_scroll + 1).min(max) } else { self.notif_scroll.saturating_sub(1) };
            self.paint();
            return;
        }
        if self.open.value > 0.5 && self.tab == Tab::Controls && self.hovered == Some(Action::QuickTimer) {
            if self.timer_end.is_none() && self.timer_paused.is_none() {
                let step = if self.timer_min >= 15 { 5 } else { 1 };
                let up = delta > 0;
                self.timer_min = if up { (self.timer_min + step).min(180) } else { self.timer_min.saturating_sub(step).max(1) };
                if !up && self.timer_min > 15 && self.timer_min % 5 != 0 {
                    self.timer_min -= self.timer_min % 5;
                }
                self.paint();
            }
            return;
        }
        if !self.cfg.wheel_volume {
            return;
        }
        let step = 0.02 * (delta as f32 / 120.0);
        let Some(a) = self.audio.as_ref() else { return };
        if self.cfg.wheel_target == config::WheelTarget::App {
            if let Some(app) = self.now.as_ref().map(|m| m.app.clone()).filter(|s| !s.is_empty()) {
                if let Some((v, m)) = a.change_app(&app, step) {
                    self.show_osd(OsdKind::AppVolume, v, m);
                    return;
                }
            }
        }
        a.change(step);
        if let Some((v, m)) = a.get() {
            self.show_osd(OsdKind::Volume, v, m);
        }
    }

    /// Lê os apps com som (mixer da aba Controles). O sistema vem primeiro.
    fn refresh_mixer(&mut self) {
        let Some(au) = self.audio.as_ref() else {
            self.mixer_rows.clear();
            self.mixer_keys.clear();
            return;
        };
        let mut keys = vec![String::new()];
        let (v, m) = au.get().unwrap_or((0.0, false));
        let mut rows = vec![ui::MixerRow { name: "Sistema".into(), volume: v, muted: m }];
        for (k, name, v, m) in au.app_sessions() {
            keys.push(k);
            rows.push(ui::MixerRow { name, volume: v, muted: m });
        }
        self.mixer_keys = keys;
        self.mixer_rows = rows;
    }

    /// Chuva chegando em até 30 min: um aviso por chuva (de novo só depois de 3 h).
    fn rain_check(&mut self) {
        if !self.cfg.rain_alert {
            return;
        }
        let Some(mins) = self.weather_now.as_ref().and_then(|w| w.rain_in) else { return };
        if mins > 30 || self.rain_alerted.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3 * 3600)) {
            return;
        }
        self.rain_alerted = Some(Instant::now());
        let title = if mins == 0 { "Começou a chover".to_string() } else { format!("Chuva em ~{mins} min") };
        let place = self.weather_now.as_ref().map(|w| w.place.clone()).unwrap_or_default();
        let sub = if place.is_empty() { "Bom levar um guarda-chuva".to_string() } else { format!("{place} · bom levar um guarda-chuva") };
        self.show_notice(ui::G_RAIN, title, sub, Tab::Today);
    }

    /// Uso contínuo: parar 5 min zera; passou de `break_minutes`, aviso de pausa.
    fn break_check(&mut self) {
        let idle = std::time::Duration::from_secs(idle_secs() as u64);
        let now = Instant::now();
        if idle >= std::time::Duration::from_secs(5 * 60) {
            self.active_since = None;
            self.water_at = None;
            self.eyes_at = None;
            return;
        }
        self.body_check(now);
        if !self.cfg.break_reminder {
            self.active_since = None;
            return;
        }
        let since = *self.active_since.get_or_insert(now);
        let limit = std::time::Duration::from_secs(self.cfg.break_minutes.max(5) as u64 * 60);
        // jogo em tela cheia: espera acabar (o aviso sai na faixa e atrapalha)
        if now.duration_since(since) >= limit && self.game.is_none() {
            self.active_since = Some(now);
            let mins = self.cfg.break_minutes.max(5);
            self.face.react(face::Mood::Sleepy, 12.0, now);
            self.show_notice(ui::G_EYE, "Hora de uma pausa".into(), format!("{mins} min direto · olhe para longe por 20 s"), Tab::Media);
        }
    }

    // ---------- reunião, carregador, captura, cor por app, perfis ----------

    /// Água e 20-20-20: contam o uso contínuo; não aparecem em jogo, vídeo, reunião nem foco.
    fn body_check(&mut self, now: Instant) {
        let quiet = self.game.is_some() || self.video || self.call.is_some() || self.hidden || (self.focus_end.is_some() && !self.focus_break);
        let due = |at: &mut Option<Instant>, mins: u32| -> bool {
            if mins == 0 {
                *at = None;
                return false;
            }
            let t = *at.get_or_insert(now);
            if now.duration_since(t).as_secs() >= mins as u64 * 60 {
                *at = Some(now);
                return !quiet;
            }
            false
        };
        let water = due(&mut self.water_at, self.cfg.water_min);
        let eyes = due(&mut self.eyes_at, self.cfg.eyes_min);
        if water {
            self.show_notice(ui::G_RAIN, "Hora de beber água".into(), format!("Um copo agora · a cada {} min", self.cfg.water_min), self.tab);
        } else if eyes {
            self.show_notice(ui::G_EYE, "20-20-20".into(), "Olhe para algo a uns 6 metros por 20 segundos".into(), self.tab);
        }
    }

    /// Contagens da config que ainda vão chegar (nome, dias).
    fn countdowns(&self) -> Vec<(String, i64)> {
        let t = unsafe { GetLocalTime() };
        countdown::upcoming(&self.cfg.countdowns, (t.wYear as i64, t.wMonth as i64, t.wDay as i64))
    }

    /// A contagem mais perto, se faltar até `countdown_days`.
    fn countdown_now(&self) -> Option<String> {
        if self.cfg.countdowns.trim().is_empty() {
            return None;
        }
        self.countdowns().into_iter().find(|(_, d)| *d <= self.cfg.countdown_days as i64).map(|(n, d)| countdown::label(&n, d))
    }

    /// Placar novo: atualiza a ilha e avisa começo, gol e fim.
    fn home_changed(&mut self) {
        let (list, rang, err) = {
            let mut st = self.home.state.lock().unwrap();
            (st.entities.clone(), std::mem::take(&mut st.rang), st.error.clone())
        };
        if err.is_some() && list.is_empty() {
            log(&format!("home assistant: {}", err.as_deref().unwrap_or("")));
        }
        self.home_now = list;
        for name in rang {
            log(&format!("campainha: {name}"));
            self.face.react(face::Mood::Surprised, 3.0, Instant::now());
            self.show_notice(ui::G_BELL, "Tocaram a campainha".into(), name, Tab::Controls);
        }
        self.paint();
    }

    fn quotes_changed(&mut self) {
        self.quotes_now = self.quotes.state.lock().unwrap().clone();
        let hits: Vec<(quotes::Alert, quotes::Quote)> = std::mem::take(&mut *self.quotes.alerts.lock().unwrap());
        for (r, q) in hits {
            log(&format!("cotação: {} {} {}", q.code, if r.above { ">" } else { "<" }, r.limit));
            let what = if r.above { "subiu" } else { "caiu" };
            let lim = quotes::money(&quotes::Quote { value: r.limit, ..q.clone() });
            self.show_notice(ui::G_CHART, format!("{} {what}: {}", q.code, quotes::money(&q)), format!("Passou de {lim} · {} hoje", quotes::change(&q)), Tab::Today);
        }
        self.layout();
    }

    fn football_changed(&mut self) {
        self.football_now = self.football.state.lock().unwrap().clone();
        let evs: Vec<(football::Event, football::Match)> = std::mem::take(&mut *self.football.events.lock().unwrap());
        for (e, m) in evs {
            log(&format!("futebol: {e:?} {}", m.score()));
            match e {
                football::Event::Kickoff => self.show_notice(ui::G_BALL, format!("Começou: {} × {}", m.home, m.away), m.league.clone(), Tab::Today),
                football::Event::Goal(true) => {
                    self.show_notice(ui::G_BALL, format!("GOL do {}!", m.mine()), format!("{} · {}", m.score(), m.clock), Tab::Today);
                }
                football::Event::Goal(false) => {
                    let other = if m.mine_home { &m.away } else { &m.home };
                    self.show_notice(ui::G_INFO, format!("Gol do {other}"), format!("{} · {}", m.score(), m.clock), Tab::Today);
                    self.face.react(face::Mood::Worried, 6.0, Instant::now());
                }
                football::Event::Final => {
                    let (a, b) = m.goals();
                    let how = if a > b { "Vitória" } else if a < b { "Derrota" } else { "Empate" };
                    self.show_notice(ui::G_BALL, format!("Fim de jogo · {how}"), m.score(), Tab::Today);
                    if a < b {
                        self.face.react(face::Mood::Worried, 6.0, Instant::now());
                    }
                }
            }
        }
        self.layout();
        if !self.animating() {
            self.paint();
        }
    }

    /// Texto do recorte pronto.
    fn ocr_done(&mut self) {
        let Some(r) = self.ocr_result.lock().unwrap().take() else { return };
        match r {
            Ok(t) if !t.trim().is_empty() => {
                set_clipboard(&t);
                let lines = t.lines().count();
                let first: String = t.lines().next().unwrap_or("").chars().take(50).collect();
                log(&format!("ocr: {lines} linha(s)"));
                let sub = if lines > 1 { format!("{first}… ({lines} linhas)") } else { first };
                self.show_notice(ui::G_COPY, "Texto copiado".into(), sub, self.tab);
            }
            Ok(_) => self.show_notice(ui::G_INFO, "Nenhum texto no recorte".into(), "Tente uma área maior ou com mais contraste".into(), self.tab),
            Err(e) => {
                log(&format!("ocr: falhou: {e}"));
                self.show_notice(ui::G_WARN, "Não consegui ler o texto".into(), "Instale um idioma com reconhecimento de texto no Windows".into(), self.tab);
            }
        }
    }

    /// "? pergunta" no lançador: manda para o Claude numa thread.
    fn ask_start(&mut self, q: String) {
        let Some(l) = self.launcher.as_mut() else { return };
        if self.cfg.claude_api_key.trim().is_empty() {
            l.answer = Some(launcher::Answer { question: q, text: Some("Coloque a chave da API do Claude em Configurações → Avançado (claude_api_key).".into()), error: true });
            self.paint();
            return;
        }
        l.answer = Some(launcher::Answer { question: q.clone(), text: None, error: false });
        log("claude: pergunta enviada");
        let (key, model, out, hwnd) = (self.cfg.claude_api_key.clone(), self.cfg.claude_model.clone(), self.ask_result.clone(), self.hwnd.0 as isize);
        let _ = std::thread::Builder::new().name("ask".into()).spawn(move || {
            let r = ask::ask(&key, &model, &q);
            *out.lock().unwrap() = Some((q, r));
            crate::platform::post(hwnd, ask::WM_ASK, 0, 0);
        });
        self.paint();
    }

    fn ask_done(&mut self) {
        let Some((q, r)) = self.ask_result.lock().unwrap().take() else { return };
        if let Err(e) = &r {
            log(&format!("claude: {e}"));
        }
        match self.launcher.as_mut().and_then(|l| l.answer.as_mut()).filter(|a| a.question == q) {
            Some(a) => {
                a.error = r.is_err();
                a.text = Some(r.unwrap_or_else(|e| e));
                self.paint();
            }
            // fechou o lançador antes: mostra num aviso
            None => {
                if let Ok(t) = r {
                    self.show_notice(ui::G_STAR, "Claude respondeu".into(), t.chars().take(70).collect(), self.tab);
                }
            }
        }
    }

    /// Troca a saída de som: `want` vazio = a próxima.
    fn switch_output(&mut self, want: &str) {
        let list = audio::outputs();
        match audio::choose(&list, want, &self.cfg.audio_outputs) {
            Some(i) if audio::set_output(&list[i].id) => {
                log(&format!("som: saída -> {}", list[i].name));
                self.show_notice(ui::G_SPEAKER, "Saída de som".into(), list[i].name.clone(), Tab::Controls);
            }
            Some(_) => self.show_notice(ui::G_WARN, "Não deu para trocar a saída".into(), "O Windows recusou".into(), Tab::Controls),
            None if want.trim().is_empty() => self.show_notice(ui::G_SPEAKER, "Só tem uma saída de som".into(), list.iter().find(|o| o.default).map(|o| o.name.clone()).unwrap_or_default(), Tab::Controls),
            None => self.show_notice(ui::G_SPEAKER, format!("Não achei \"{want}\""), list.iter().map(|o| o.name.clone()).collect::<Vec<_>>().join(" · ").chars().take(70).collect(), Tab::Controls),
        }
    }

    /// Layout de janelas: arruma agora e, se abriu programas, de novo daqui a pouco.
    fn load_layout(&mut self, name: &str) {
        match layouts::restore(name, self.cfg.layout_launch) {
            Some((moved, opened)) => {
                log(&format!("layout: {name}: {moved} janelas, abrindo {opened}"));
                let sub = if opened > 0 { format!("{moved} janelas no lugar · abrindo {opened}") } else { format!("{moved} janelas no lugar") };
                self.show_notice(ui::G_WINDOWS, format!("Layout \"{name}\""), sub, self.tab);
                if opened > 0 {
                    self.layout_pass = Some((name.to_string(), 2));
                    unsafe { SetTimer(self.hwnd, T_LAYOUT, 3500, None) };
                }
            }
            None => self.show_notice(ui::G_WINDOWS, format!("Não achei o layout \"{name}\""), "Digite: salvar layout nome".into(), self.tab),
        }
    }

    fn layout_tick(&mut self) {
        let Some((name, left)) = self.layout_pass.take() else {
            unsafe {
                let _ = KillTimer(self.hwnd, T_LAYOUT);
            }
            return;
        };
        let _ = layouts::restore(&name, false);
        if left > 1 {
            self.layout_pass = Some((name, left - 1));
            unsafe { SetTimer(self.hwnd, T_LAYOUT, 5000, None) };
        } else {
            unsafe {
                let _ = KillTimer(self.hwnd, T_LAYOUT);
            }
        }
    }

    /// Conta-gotas: janela invisível na tela toda que pega o clique.
    fn start_picker(&mut self) {
        if self.picker.is_some() {
            return;
        }
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cls = w!("IlhotaConta");
            let wc = WNDCLASSW { lpfnWndProc: Some(picker_proc), hInstance: hinst.into(), lpszClassName: cls, hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(), ..Default::default() };
            RegisterClassW(&wc); // já registrada: tudo bem
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
            let Ok(hw) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW, cls, w!(""), WS_POPUP, x, y, w, h, None, None, hinst, None) else { return };
            // quase transparente: dá para ver tudo, mas o clique vem para cá
            let _ = SetLayeredWindowAttributes(hw, windows::Win32::Foundation::COLORREF(0), 1, LWA_ALPHA);
            let _ = ShowWindow(hw, SW_SHOW);
            let _ = SetForegroundWindow(hw);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hw);
            self.picker = Some(hw);
            SetTimer(self.hwnd, T_PICKER, 30_000, None);
        }
        log("conta-gotas: aberto");
        self.show_notice(ui::G_COLOR, "Conta-gotas".into(), "Clique para copiar · Esc sai".into(), self.tab);
        self.picker_update();
    }

    /// Cor sob o mouse: (r, g, b).
    fn pixel_under_mouse() -> (u8, u8, u8) {
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let dc = windows::Win32::Graphics::Gdi::GetDC(None);
            let c = windows::Win32::Graphics::Gdi::GetPixel(dc, p.x, p.y).0;
            windows::Win32::Graphics::Gdi::ReleaseDC(None, dc);
            ((c & 0xff) as u8, ((c >> 8) & 0xff) as u8, ((c >> 16) & 0xff) as u8)
        }
    }

    fn picker_update(&mut self) {
        if self.picker.is_none() {
            return;
        }
        let (r, g, b) = Self::pixel_under_mouse();
        self.osd_glyph = ui::G_COLOR;
        self.osd_title = format!("#{r:02X}{g:02X}{b:02X}");
        self.osd_sub = format!("rgb({r}, {g}, {b}) · clique copia · Esc sai");
        self.swatch = Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]);
        // segura o aviso aberto enquanto escolhe
        unsafe { SetTimer(self.hwnd, T_OSD, 60_000, None) };
        if !self.animating() {
            self.paint();
        }
    }

    fn picker_done(&mut self, copy: bool) {
        let Some(hw) = self.picker.take() else { return };
        let (r, g, b) = Self::pixel_under_mouse();
        unsafe {
            let _ = KillTimer(self.hwnd, T_PICKER);
            let _ = DestroyWindow(hw);
        }
        if copy {
            let hex = format!("#{r:02X}{g:02X}{b:02X}");
            set_clipboard(&hex);
            log(&format!("conta-gotas: {hex}"));
            self.show_notice(ui::G_COLOR, format!("{hex} copiado"), format!("rgb({r}, {g}, {b})"), self.tab);
            self.swatch = Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]);
        } else {
            self.swatch = None;
            unsafe { SetTimer(self.hwnd, T_OSD, 200, None) };
        }
        self.paint();
    }

    /// Selo da ilha fechada: chamada (vermelho) > timer > evento chegando.
    fn badge(&self) -> Option<(char, String, bool)> {
        if let Some((_, since)) = &self.call {
            let g = if self.mic_muted { ui::G_MIC_OFF } else { ui::G_MIC };
            return Some((g, mmss_u32(since.elapsed().as_secs() as u32), true));
        }
        if let Some(m) = self.football_now.as_ref().filter(|m| m.phase == football::Phase::Live) {
            return Some((ui::G_BALL, format!("{} {}×{} {}", m.home_abbr, m.hs, m.aws, m.away_abbr), false));
        }
        if self.pill_timer().active {
            return None;
        }
        let now = gcal::now_unix();
        let limit = self.cfg.event_countdown_min as i64 * 60;
        let left = self.cal_state.events.iter().filter(|e| e.start > now).map(|e| e.start - now).min();
        if let Some(left) = left.filter(|l| limit > 0 && *l <= limit) {
            return Some((ui::G_TODAY_PUB, format!("{} min", (left + 59) / 60), false));
        }
        // cotação escolhida para o selo
        let code = quotes::codes(&self.cfg.quote_badge).into_iter().next()?;
        let q = self.quotes_now.iter().find(|q| q.code == code)?;
        Some((ui::G_CHART, quotes::money(q).replace("US$ ", "$").replace("€ ", "€"), false))
    }

    /// Lê a placa de vídeo (abre a NVML na primeira vez).
    fn sample_temps(&mut self) {
        if self.nvml.is_none() && !self.nvml_tried {
            self.nvml_tried = true;
            self.nvml = gputemp::Nvml::open();
        }
        self.temps = self.nvml.as_ref().map(|n| ui::Temps { gpu_c: n.temp(), gpu_util: n.util(), vram: n.vram() });
    }

    /// Uma vez por minuto: GPU passou do limite? (fora do jogo; no jogo a faixa já fica vermelha)
    fn temp_check(&mut self) {
        let limit = self.cfg.temp_alert_c;
        if limit == 0 {
            return;
        }
        self.sample_temps();
        let Some(c) = self.temps.and_then(|t| t.gpu_c) else { return };
        if c < limit || self.temp_alert_at.is_some_and(|t| t.elapsed().as_secs() < 600) {
            return;
        }
        self.temp_alert_at = Some(Instant::now());
        log(&format!("gpu quente: {c} °C"));
        self.show_notice(ui::G_WARN, format!("GPU quente: {c} °C"), format!("Passou de {limit} °C · veja a ventilação"), Tab::Controls);
    }

    /// Primeiro uso do dia (a partir das 5h): agenda, clima e tarefas.
    fn morning_check(&mut self) {
        if !self.cfg.morning_summary || self.hidden || self.game.is_some() || self.video {
            return;
        }
        let t = unsafe { GetLocalTime() };
        if t.wHour < 5 {
            return;
        }
        let today = format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay);
        let file = config::dir().join("resumo-do-dia.txt");
        if std::fs::read_to_string(&file).ok().as_deref().map(str::trim) == Some(today.as_str()) {
            return;
        }
        // espera a agenda chegar (até uns minutos depois de abrir) e alguém estar usando o PC
        let idle = unsafe {
            use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
            let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
            if GetLastInputInfo(&mut li).as_bool() { windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(li.dwTime) / 1000 } else { 0 }
        };
        let waiting_cal = self.cal_state.connected && self.cal_state.events.is_empty() && self.born.elapsed().as_secs() < 180;
        if idle > 120 || waiting_cal {
            return;
        }
        let _ = std::fs::write(&file, &today);
        let (title, mut sub) = morning_text(t.wHour as u32, &self.cal_state.events, self.weather_now.as_ref(), self.notes.items.iter().filter(|n| !n.done).count(), gcal::now_unix());
        if let Some(c) = self.countdown_now() {
            sub = format!("{sub} · {c}");
        }
        log(&format!("resumo do dia: {sub}"));
        self.show_notice(ui::G_TODAY_PUB, title, sub, Tab::Today);
    }

    /// Evento com link que já dá para entrar: de 15 min antes até o fim.
    fn join_index(&self) -> Option<usize> {
        let now = gcal::now_unix();
        self.cal_state.events.iter().position(|e| !e.link.is_empty() && e.start > 0 && now >= e.start - 15 * 60 && now < e.end.max(e.start + 60))
    }

    /// N min antes de uma reunião com link: aviso que entra com um clique.
    fn join_check(&mut self) {
        let before = self.cfg.meeting_join_min as i64 * 60;
        if before == 0 {
            return;
        }
        let now = gcal::now_unix();
        let Some(e) = self.cal_state.events.iter().find(|e| !e.link.is_empty() && e.start > 0 && now >= e.start - before && now < e.start + 5 * 60).cloned() else { return };
        if !self.reminded.insert(format!("join:{}@{}", e.id, e.start)) {
            return;
        }
        let left = ((e.start - now) as f32 / 60.0).round() as i64;
        let when = if left <= 0 { "Começando agora".to_string() } else { format!("Em {left} min") };
        self.show_notice(ui::G_CAM, format!("Entrar: {}", e.title), format!("{when} · clique para entrar"), Tab::Today);
        self.notice_open = Some(e.link.clone());
    }

    /// Microfone em uso por um app de chamada = reunião.
    fn update_call(&mut self) {
        let app = if self.cfg.meeting_mode { self.in_use.mic.iter().find(|a| is_call_app(a)).cloned() } else { None };
        match (app, self.call.is_some()) {
            (Some(a), false) => {
                log(&format!("chamada: começou ({a})"));
                self.call = Some((call_name(&a), Instant::now()));
                self.mic_muted = audio::mic_mute(false).unwrap_or(false);
                unsafe { SetTimer(self.hwnd, T_CALL, 1000, None) };
            }
            (None, true) => {
                if let Some((a, since)) = self.call.take() {
                    log(&format!("chamada: terminou ({a}, {})", mmss_u32(since.elapsed().as_secs() as u32)));
                }
                unsafe {
                    let _ = KillTimer(self.hwnd, T_CALL);
                }
            }
            _ => {}
        }
    }

    /// Mudou a energia: ligar o carregador anima a carga.
    fn power_changed(&mut self) {
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut st = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut st) }.is_err() {
            return;
        }
        let has_battery = st.BatteryFlag != 128 && st.BatteryFlag != 255 && st.BatteryLifePercent <= 100;
        let ac = st.ACLineStatus == 1;
        let was = self.ac_online.replace(ac);
        if has_battery && ac && was == Some(false) && !self.hidden && self.game.is_none() {
            self.sampler.sample();
            self.show_osd(OsdKind::Charge, st.BatteryLifePercent as f32 / 100.0, false);
        }
    }

    /// Recorte que vira texto: mesma captura, mas a imagem vai para o OCR.
    fn start_ocr(&mut self) {
        self.ocr_pending = true;
        self.start_snip();
    }

    /// Recorte do Windows; a imagem vem pela área de transferência.
    fn start_capture(&mut self) {
        if !self.cfg.quick_capture {
            return;
        }
        self.ocr_pending = false;
        self.start_snip();
    }

    fn start_snip(&mut self) {
        if !self.cfg.launcher_clipboard {
            unsafe {
                let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(self.hwnd);
            }
        }
        self.capture_pending = Some(Instant::now());
        self.animate_to(0.0);
        open_uri("ms-screenclip:");
    }

    /// Lê a imagem da captura e guarda na Prateleira. `false` = ainda não chegou.
    fn try_capture(&mut self) -> bool {
        if self.capture_pending.is_none() {
            return true;
        }
        if self.ocr_pending {
            let Some(bytes) = capture::clipboard_image() else { return false };
            self.capture_pending = None;
            self.ocr_pending = false;
            unsafe {
                let _ = KillTimer(self.hwnd, T_CAPTURE);
            }
            let (out, hwnd) = (self.ocr_result.clone(), self.hwnd.0 as isize);
            let _ = std::thread::Builder::new().name("ocr".into()).spawn(move || {
                *out.lock().unwrap() = Some(ocr::recognize(&bytes));
                crate::platform::post(hwnd, ocr::WM_OCR, 0, 0);
            });
            return true;
        }
        let st = unsafe { GetLocalTime() };
        let stamp = format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
        let Some(p) = capture::save_clipboard_image(&stamp) else { return false };
        self.capture_pending = None;
        unsafe {
            let _ = KillTimer(self.hwnd, T_CAPTURE);
        }
        log(&format!("captura: {}", p.display()));
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        shelf::merge(&mut self.shelf_items, vec![p]);
        shelf::save(&self.shelf_items);
        self.show_notice(ui::G_CAPTURE, "Captura na Prateleira".into(), name, Tab::Shelf);
        true
    }

    /// O Windows às vezes não avisa que o mouse saiu (depois de clicar e soltar
    /// fora, por exemplo) e a ilha ficava aberta. Com ela aberta, confere a cada
    /// segundo; dois seguidos com o mouse fora = saiu.
    fn leave_watchdog(&mut self) {
        let busy = self.open.to < 0.5 || self.mv.is_some() || self.dragging.is_some() || self.shelf_drag.is_some() || self.shelf_hover;
        if busy || self.settings_open() || self.compose.is_some() || self.launcher.is_some() || self.phone_reply.is_some() || self.note_edit.is_some() {
            self.outside_ticks = 0;
            return;
        }
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let s = self.r.scale;
        let shape = ui::island_shape(&self.cfg, s, self.r.width as f32, self.open.value, self.mix.value.max(self.claude_mix.value), self.fit_w.value, self.osd.value, self.osd_kind == OsdKind::Notice, self.lyrics_mix.value, self.set_mix.value, self.size_mix.value);
        let r = shape.rect;
        let m = 8.0 * s;
        let (x, y) = ((p.x - self.win_x) as f32, (p.y - self.win_y) as f32);
        let inside = x >= r.x - m && x <= r.x + r.w + m && y >= r.y - m && y <= r.y + r.h + m;
        if inside {
            self.outside_ticks = 0;
            return;
        }
        self.outside_ticks += 1;
        if self.outside_ticks >= 2 {
            self.outside_ticks = 0;
            log("vigia: mouse fora da ilha sem aviso do Windows, fechando");
            self.mouse_leave();
        }
    }

    /// Cor de destaque do app em foco (ou a do config).
    fn update_app_accent(&mut self) {
        let base = Theme::from(&self.cfg).accent;
        let col = if self.cfg.app_accent {
            unsafe {
                let mut pid = 0u32;
                GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
                foreground_exe(pid).and_then(|exe| app_color(&self.cfg.app_colors, &exe))
            }
        } else {
            None
        };
        let new = col.unwrap_or(base);
        if new != self.theme.accent {
            self.theme.accent = new;
            if !self.animating() {
                self.paint();
            }
        }
    }

    fn set_profile(&mut self, p: &str) {
        let (title, sub) = match p {
            "trabalho" => ("Perfil Trabalho", "Abas de trabalho"),
            "jogo" => ("Perfil Jogo", "Poucas abas e avisos quietos"),
            _ => ("Perfil Normal", "Todas as abas e avisos"),
        };
        // aviso antes de trocar (no perfil Jogo ele já sairia quieto)
        self.show_notice(ui::G_CHECK, title.into(), sub.into(), Tab::Media);
        self.cfg.profile = p.to_string();
        if let Err(e) = settings::save(&self.cfg, &["profile"]) {
            eprintln!("salvar perfil: {e}");
        }
        if self.tab != Tab::Settings && !ui::visible_tabs(&self.cfg, !self.act_list.is_empty()).iter().any(|(t, _)| *t == self.tab) {
            self.tab = Tab::Media;
        }
        self.paint();
    }

    /// Resposta online do lançador (moeda ou tradução): pronta, ou "buscando…"
    /// enquanto uma thread pega na internet e pede outra busca ao terminar.
    fn online_item(&mut self, q: &str) -> Option<launcher::Item> {
        let wait = |title: &str, sub: String| launcher::Item { kind: launcher::Kind::Answer, title: title.into(), sub, target: String::new() };
        let hwnd = self.hwnd.0 as isize;
        let notify = move || unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_LAUNCH_INDEX, WPARAM(0), LPARAM(0));
        };
        if self.cfg.currency {
            if let Some((num, from, to)) = launcher::currency_query(q) {
                let mut o = self.online.lock().unwrap();
                if let Some((rates, at)) = &o.rates {
                    if at.elapsed() < std::time::Duration::from_secs(6 * 3600) {
                        return Some(launcher::currency_answer(num, from, to, rates).unwrap_or_else(|| wait("Sem cotação para essa moeda", format!("{from} → {to}"))));
                    }
                }
                if let Some(e) = &o.rates_err {
                    if e.1.elapsed() < std::time::Duration::from_secs(60) {
                        return Some(wait("Não deu para buscar a cotação", e.0.clone()));
                    }
                }
                if !o.rates_busy {
                    o.rates_busy = true;
                    let online = self.online.clone();
                    std::thread::spawn(move || {
                        let res = fetch_rates();
                        let mut o = online.lock().unwrap();
                        o.rates_busy = false;
                        match res {
                            Ok(r) => o.rates = Some((r, Instant::now())),
                            Err(e) => o.rates_err = Some((e, Instant::now())),
                        }
                        drop(o);
                        notify();
                    });
                }
                return Some(wait("Buscando cotação…", format!("{} {from} → {to}", launcher::money_text(num))));
            }
        }
        if self.cfg.translate {
            if let Some((from, to, text)) = launcher::translate_query(q) {
                let key = format!("{from}|{to}|{text}");
                let langs = format!("{} → {}", launcher::lang_name(from), launcher::lang_name(to));
                let mut o = self.online.lock().unwrap();
                if let Some(res) = o.translations.get(&key) {
                    return Some(match res {
                        Ok(t) => launcher::Item { kind: launcher::Kind::Answer, title: t.clone(), sub: format!("{langs} · Enter copia"), target: t.clone() },
                        Err(e) => wait("Não deu para traduzir", e.clone()),
                    });
                }
                o.latest = key.clone();
                if o.busy.insert(key.clone()) {
                    let online = self.online.clone();
                    std::thread::spawn(move || {
                        // espera parar de digitar; se o texto mudou, desiste
                        std::thread::sleep(std::time::Duration::from_millis(650));
                        if online.lock().unwrap().latest != key {
                            online.lock().unwrap().busy.remove(&key);
                            return;
                        }
                        let res = fetch_translation(from, to, &text);
                        let mut o = online.lock().unwrap();
                        o.busy.remove(&key);
                        if o.translations.len() > 200 {
                            o.translations.clear();
                        }
                        o.translations.insert(key, res);
                        drop(o);
                        notify();
                    });
                }
                return Some(wait("Traduzindo…", langs));
            }
        }
        None
    }

    /// Lembretes das notas que venceram.
    fn notes_due(&mut self) {
        let due = self.notes.due(notes::now_unix());
        if due.is_empty() {
            return;
        }
        self.notes.save();
        let title = if due.len() == 1 { "Lembrete".to_string() } else { format!("{} lembretes", due.len()) };
        self.show_notice(ui::G_BELL, title, due.join(" · "), Tab::Notes);
    }

    fn schedule_minute(&self) {
        let t = unsafe { GetLocalTime() };
        let ms = (60 - t.wSecond as u32) * 1000 - t.wMilliseconds as u32 + 50;
        unsafe { SetTimer(self.hwnd, T_MINUTE, ms, None) };
    }

    fn check_fullscreen(&mut self) {
        let fs = is_fullscreen(self.hwnd, self.shadow_hwnd);
        let rule = foreground_app_hidden(&self.cfg.hide_for_apps);
        // vídeo em tela cheia: nem faixa nem some; fica o rostinho
        let video = self.cfg.video_face && fs && !rule && foreground_app_hidden(&self.cfg.video_apps);
        if video != self.video {
            self.video = video;
            log(if video { "tela cheia: vídeo (só o rostinho)" } else { "tela cheia: saiu do vídeo" });
            if video {
                self.stop_marquee();
                self.animate_to(0.0);
            }
            self.paint();
        }
        let full = self.cfg.hide_in_fullscreen && fs && !video;
        let strip = full && !rule && self.cfg.fullscreen_mode == config::FullscreenMode::Strip;
        if strip {
            self.enter_game();
        } else {
            self.exit_game();
        }
        let hide = (full && !strip) || rule;
        if hide != self.hidden {
            self.hidden = hide;
            if hide {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                    let _ = ShowWindow(self.shadow_hwnd, SW_HIDE);
                }
            } else {
                show_windows(self.hwnd, self.shadow_hwnd);
            }
        }
    }

    // ---------- modo jogo (faixa de FPS) ----------

    fn enter_game(&mut self) {
        let pid = unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
            pid
        };
        if self.game.as_ref().is_some_and(|g| g.pid == pid) {
            return;
        }
        let (fps, err) = match fps::Fps::start() {
            Ok(f) => (Some(f), None),
            Err(e) => (None, Some(e)),
        };
        // desliga a sessão antiga antes (se trocou de jogo)
        self.game = None;
        let nvml = gputemp::Nvml::open();
        let gpu_temp = nvml.as_ref().and_then(|n| n.temp());
        let name = foreground_exe(pid).map(|n| game_name(&n)).unwrap_or_default();
        self.game = Some(Game { pid, fps, err, nvml, gpu_temp, gpu_util: None, vram: None, voice: None, msg: None, ticks: 0, name, started: Instant::now(), fps_sum: 0.0, fps_n: 0, low_sum: 0.0, low_n: 0 });
        unsafe {
            // o clique passa direto para o jogo
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | WS_EX_TRANSPARENT.0 as isize);
            SetTimer(self.hwnd, T_GAME, 250, None);
        }
        self.sampler.sample();
        self.paint();
    }

    fn exit_game(&mut self) {
        let Some(g) = self.game.take() else { return };
        let summary = self.cfg.game_summary.then(|| session_text(&g.name, g.started.elapsed().as_secs(), g.fps_avg(), g.low_avg())).flatten();
        unsafe {
            let _ = KillTimer(self.hwnd, T_GAME);
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_TRANSPARENT.0 as isize));
        }
        self.paint();
        drop(g);
        if let Some((title, sub)) = summary {
            log(&format!("sessão de jogo: {title} · {sub}"));
            self.show_notice(ui::G_GAME, title, sub, Tab::Controls);
        }
    }

    /// 4× por segundo: quem fala no Discord; 1× por segundo: CPU, GPU, FPS.
    fn game_tick(&mut self) {
        let in_call = self.in_use.mic.iter().any(|a| a.to_lowercase().contains("discord"));
        let voice = if in_call { Some(self.audio.as_ref().and_then(|a| a.app_peak("Discord")).is_some_and(|p| p > 0.015)) } else { None };
        let Some(g) = self.game.as_mut() else { return };
        g.ticks += 1;
        let mut dirty = g.voice != voice;
        g.voice = voice;
        if g.msg.as_ref().is_some_and(|(_, until)| Instant::now() >= *until) {
            g.msg = None;
            dirty = true;
        }
        // gráfico dos quadros: redesenha a cada passo (4x por segundo)
        if self.cfg.strip_graph && g.fps.is_some() {
            dirty = true;
        }
        if g.ticks % 4 == 0 {
            // para o resumo da sessão
            if let Some(st) = g.fps.as_ref().and_then(|f| f.stats(g.pid, 0)) {
                g.fps_sum += st.fps as f64;
                g.fps_n += 1;
                if let Some(l) = st.low1 {
                    g.low_sum += l as f64;
                    g.low_n += 1;
                }
            }
            g.gpu_temp = g.nvml.as_ref().and_then(|n| n.temp());
            g.gpu_util = g.nvml.as_ref().and_then(|n| n.util());
            g.vram = if self.cfg.strip_vram { g.nvml.as_ref().and_then(|n| n.vram()) } else { None };
            self.sampler.sample();
            dirty = true;
        }
        if dirty {
            self.paint();
        }
    }

    fn media_changed(&mut self) {
        let n = self.media.state.lock().unwrap().clone();
        let old_label = self.now.as_ref().map(label);
        if n.as_ref().map(|m| m.art_id) != self.now.as_ref().map(|m| m.art_id) && n.as_ref().and_then(|m| m.art.as_ref()).is_none() {
            self.r.clear_image();
        }
        self.now = n;
        match self.now.as_ref() {
            Some(m) => dock_win::set_media(&m.app, &m.title, m.art.clone(), m.art_id, m.playing),
            None => dock_win::set_media("", "", None, 0, false),
        }
        let target = if ui::has_media(&self.cfg, self.now.as_ref()) { 1.0 } else { 0.0 };
        if self.mix.go(target) {
            self.start_anim();
        }
        let song_changed = self.now.as_ref().map(label) != old_label;
        if song_changed && self.spot.connected && self.now.as_ref().is_some_and(|m| m.app.to_lowercase().contains("spotify")) {
            self.spotify.send(spotify::Cmd::Refresh);
        }
        if song_changed {
            self.stop_marquee();
            self.lyrics_now = None;
            self.request_lyrics();
            if target > 0.5 {
                self.start_marquee();
            }
        }
        self.update_lyrics_mix();
        if !self.animating() {
            self.paint();
        }
        if !self.claude_sess.is_empty() {
            self.update_claude(); // música começou/parou: muda o rodízio
        }
    }

    fn request_lyrics(&mut self) {
        if !self.cfg.lyrics {
            return;
        }
        if let Some(m) = self.now.as_ref().filter(|m| !m.title.is_empty()) {
            self.lyr.request(lyrics::Query { title: m.title.clone(), artist: m.artist.clone(), album: m.album.clone(), duration: m.duration });
        }
    }

    fn mouse_move(&mut self, x: f32, y: f32) {
        if self.face_visible() {
            // os olhinhos seguem o mouse (relativo ao meio da ilha)
            let rel = (x - self.r.width as f32 / 2.0) / (70.0 * self.scale());
            if self.face.follow(Some(rel), Instant::now()) {
                self.update_live();
                if !self.live_on && !self.animating() {
                    self.paint();
                }
            }
        }
        let _ = y;
        if self.drag(x) || self.move_drag() {
            return;
        }
        if let Some((act, start)) = self.shelf_press {
            let mut p = POINT::default();
            let down = unsafe {
                let _ = GetCursorPos(&mut p);
                windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON.0 as i32) < 0
            };
            if !down {
                self.shelf_press = None;
            } else if (((p.x - start.x).pow(2) + (p.y - start.y).pow(2)) as f32).sqrt() > 6.0 * self.scale() {
                self.shelf_press = None;
                let items = self.shelf_paths(act);
                if !items.is_empty() {
                    self.shelf_drag = Some(items);
                }
                return;
            }
        }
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
                if !self.video {
                    SetTimer(self.hwnd, T_HOVER, self.cfg.hover_delay_ms.max(1), None);
                }
            }
            self.start_marquee();
            if self.cfg.auto_hide && self.open.value < 0.01 {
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
            if !self.animating() {
                self.paint();
            }
        }
    }

    fn mouse_leave(&mut self) {
        self.face.follow(None, Instant::now());
        self.tracking = false;
        self.hovering = false;
        self.hovered = None;
        unsafe {
            let _ = KillTimer(self.hwnd, T_HOVER);
        }
        if self.settings_open() || self.compose.is_some() || self.launcher.is_some() || self.phone_reply.is_some() || self.note_edit.is_some() {
            self.paint(); // painel/formulário fica aberto até fechar
            return;
        }
        unsafe {
            SetTimer(self.hwnd, T_LEAVE, self.cfg.leave_delay_ms.max(1), None);
        }
    }

    fn mouse_down(&mut self, x: f32, y: f32) {
        if let Some((_, act @ (Action::ShelfOpen(_) | Action::ShelfAll))) = self.hits.iter().find(|(r, _)| r.contains(x, y)).copied() {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            self.shelf_press = Some((act, p));
            return;
        }
        if let Some((rect, Action::SettingsSlider(i))) = self.hits.iter().find(|(r, _)| r.contains(x, y)).copied() {
            self.dragging = Some(i);
            unsafe {
                SetCapture(self.hwnd);
            }
            self.slider_to(i, rect, x);
            return;
        }
        if !self.cfg.lock_position && !self.typing() && self.game.is_none() {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
                SetCapture(self.hwnd);
            }
            self.mv = Some(MoveDrag { start: p, win: (self.win_x, self.win_y), active: false });
        }
    }

    fn primary_rect() -> RECT {
        unsafe {
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            mi.rcMonitor
        }
    }

    /// Arrastando a ilha: segue o mouse (gruda no meio da tela).
    fn move_drag(&mut self) -> bool {
        let Some(mut m) = self.mv else { return false };
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let s = self.scale();
        let (dx, dy) = (p.x - m.start.x, p.y - m.start.y);
        if !m.active {
            if ((dx * dx + dy * dy) as f32).sqrt() < 6.0 * s {
                return false;
            }
            m.active = true;
            self.mv = Some(m);
            unsafe {
                let _ = KillTimer(self.hwnd, T_HOVER);
            }
        }
        let mon = Self::primary_rect();
        let w = self.r.width;
        let mut x = (m.win.0 + dx).clamp(mon.left, (mon.right - w).max(mon.left));
        let mid = (mon.left + mon.right) / 2;
        if ((x + w / 2) - mid).abs() < (16.0 * s) as i32 {
            x = mid - w / 2;
        }
        let y = if self.cfg.mode == config::Mode::Island {
            let up = (self.cfg.offset_y * s) as i32;
            let down = ((80.0 - self.cfg.offset_y).max(0.0) * s) as i32;
            mon.top + dy.clamp(-up, down)
        } else {
            m.win.1
        };
        if (x, y) != (self.win_x, self.win_y) {
            self.win_x = x;
            self.win_y = y;
            self.paint();
        }
        true
    }

    /// Soltou: guarda a posição nova no config.
    fn finish_move(&mut self) {
        let s = self.scale();
        let mon = Self::primary_rect();
        let w = self.r.width;
        let pos = ((self.win_x + w / 2 - mon.left) as f32 / (mon.right - mon.left).max(1) as f32).clamp(0.0, 1.0);
        let pos = (pos * 1000.0).round() / 1000.0;
        let dy = self.win_y - mon.top;
        if self.cfg.mode == config::Mode::Island && dy != 0 {
            let off = (self.cfg.offset_y + dy as f32 / s).clamp(0.0, 80.0).round();
            self.apply_setting("offset_y", serde_json::Value::from(off));
        }
        self.apply_setting("position_x", serde_json::Value::from(pos));
    }

    fn drag(&mut self, x: f32) -> bool {
        let Some(i) = self.dragging else { return false };
        if let Some((rect, _)) = self.hits.iter().find(|(_, a)| *a == Action::SettingsSlider(i)).copied() {
            self.slider_to(i, rect, x);
        }
        true
    }

    fn click(&mut self, x: f32, y: f32) {
        self.shelf_press = None;
        if let Some(m) = self.mv.take() {
            unsafe {
                let _ = ReleaseCapture();
            }
            if m.active {
                self.finish_move();
                return;
            }
        }
        if self.dragging.take().is_some() {
            unsafe {
                let _ = ReleaseCapture();
            }
            self.save_settings();
            return;
        }
        let hit = self.hits.iter().find(|(r, _)| r.contains(x, y)).copied();
        if self.set_view.editing.is_some() && !matches!(hit, Some((_, Action::SettingsText(_)))) {
            self.end_edit(true);
        }
        if self.compose.as_ref().is_some_and(|c| c.editing) && !matches!(hit, Some((_, Action::ComposeTitle))) {
            if let Some(c) = self.compose.as_mut() {
                c.editing = false;
            }
            self.end_keyboard();
        }
        if self.note_edit.is_some() && !matches!(hit, Some((_, Action::NoteNew))) {
            self.note_edit = None;
            self.end_keyboard();
        }
        let Some((rect, a)) = hit else {
            // clique no aviso de atualização: instala
            if self.update_notice.is_some() && self.osd.value > 0.3 && self.osd_kind == OsdKind::Notice {
                if let Some(p) = self.update_notice.take() {
                    update::apply(&p);
                }
                return;
            }
            // aviso com destino (reunião, download): abre
            if self.notice_open.is_some() && self.osd.value > 0.3 && self.osd_kind == OsdKind::Notice {
                if let Some(t) = self.notice_open.take() {
                    launcher_sys::open(&t);
                }
                if self.osd.go(0.0) {
                    self.start_anim();
                }
                return;
            }
            // aviso de notificação: traz o app dela para frente
            if self.notice_app.is_some() && self.osd.value > 0.3 && self.osd_kind == OsdKind::Notice {
                if let Some(app) = self.notice_app.take() {
                    if dock_win::bring(&app) {
                        if self.osd.go(0.0) {
                            self.start_anim();
                        }
                        return;
                    }
                }
            }
            // clique no aviso do Claude: abre a janela dele
            if self.claude_notice && self.osd.value > 0.3 && self.osd_kind == OsdKind::Notice {
                self.claude_notice = false;
                claude::focus_window();
                if self.osd.go(0.0) {
                    self.start_anim();
                }
                return;
            }
            if self.open.value < 0.5 {
                // a ilha fechada mostrava uma atividade: abre direto nela
                if !self.act_list.is_empty() && self.transfers.is_empty() && self.claude_mix.value > 0.5 && self.claude_top().is_none() {
                    self.tab = Tab::Activity;
                }
                self.animate_to(1.0);
            }
            return;
        };
        if matches!(
            a,
            Action::SettingsClose | Action::SettingsCat(_) | Action::SettingsItem(_) | Action::SettingsSlider(_) | Action::SettingsChoice(..) | Action::SettingsText(_) | Action::SettingsPreset(..)
        ) {
            self.settings_click(a, rect, x);
            return;
        }
        if matches!(
            a,
            Action::CalNew
                | Action::CalEdit(_)
                | Action::CalJoin(_)
                | Action::ComposeDelete
                | Action::CalMeetNow
                | Action::ComposeTitle
                | Action::ComposeDay(_)
                | Action::ComposeMonth(_)
                | Action::ComposeTime(_)
                | Action::ComposeDur(_)
                | Action::ComposeBefore(_)
                | Action::ComposeEvery(_)
                | Action::ComposeMeet
                | Action::ComposeCancel
                | Action::ComposeCreate
        ) {
            self.compose_action(a);
            return;
        }
        match a {
            Action::MixerSet(i) => {
                let inner = rect.inflate(-4.0 * self.r.scale);
                let v = ((x - inner.x) / inner.w.max(1.0)).clamp(0.0, 1.0);
                let v = (v * 50.0).round() / 50.0;
                if let (Some(au), Some(key)) = (self.audio.as_ref(), self.mixer_keys.get(i as usize)) {
                    if key.is_empty() {
                        au.set(v);
                    } else {
                        au.set_app(key, Some(v), false);
                    }
                }
                self.refresh_mixer();
                self.paint();
            }
            Action::MixerMute(i) => {
                if let (Some(au), Some(key)) = (self.audio.as_ref(), self.mixer_keys.get(i as usize)) {
                    if key.is_empty() {
                        au.toggle_mute();
                    } else {
                        au.set_app(key, None, true);
                    }
                }
                self.refresh_mixer();
                self.paint();
            }
            Action::NoteNew => {
                if self.note_edit.is_none() {
                    self.note_edit = Some((String::new(), 0));
                    self.begin_keyboard();
                }
                self.paint();
            }
            Action::NoteToggle(i) => {
                self.notes.toggle(i as usize);
                self.notes.save();
                self.paint();
            }
            Action::NoteRemind(i) => {
                let now = notes::now_unix();
                self.notes.cycle_reminder(i as usize, now, tomorrow_9(now));
                self.notes.save();
                self.paint();
            }
            Action::NoteRemove(i) => {
                self.notes.remove(i as usize);
                self.notes.save();
                self.paint();
            }
            Action::MicMute => {
                if let Some(m) = audio::mic_mute(true) {
                    self.mic_muted = m;
                }
                self.paint();
            }
            Action::Capture => self.start_capture(),
            Action::NoteClearDone => {
                self.notes.items.retain(|n| !n.done);
                self.notes.save();
                self.paint();
            }
            Action::Prev => self.media.send(Cmd::Prev),
            Action::TogglePlay => self.media.send(Cmd::TogglePlay),
            Action::Next => self.media.send(Cmd::Next),
            Action::Seek => {
                if let Some(m) = &self.now {
                    let inner = rect.inflate(-3.0 * self.r.scale);
                    let frac = ((x - inner.x) / inner.w.max(1.0)).clamp(0.0, 1.0) as f64;
                    self.media.send(Cmd::Seek(frac * m.duration));
                }
            }
            Action::Tab(Tab::Settings) => self.open_settings(),
            Action::Tab(tab) => {
                self.tab = tab;
                self.hovered = None;
                if tab == Tab::Controls {
                    self.refresh_mixer();
                }
                if tab == Tab::Today && self.cal_state.connected && self.cal_state.error.is_some() {
                    self.cal.send(gcal::Cmd::Refresh); // tenta de novo na hora
                }
                self.paint();
            }
            Action::ToggleBt => self.sys.send(sys::Cmd::ToggleBt),
            Action::ToggleWifi => self.sys.send(sys::Cmd::ToggleWifi),
            Action::OpenTaskMgr => launcher_sys::open("taskmgr.exe"),
            Action::OpenNet | Action::OpenNotifSettings => {
                if let Some(page) = a.settings_page() {
                    open_uri(page);
                }
            }
            Action::NotifRemove(id) => self.sys.send(sys::Cmd::RemoveNotif(id)),
            Action::ShelfOpen(i) => {
                if let Some(p) = self.shelf_items.get(i as usize) {
                    explorer::shell::open(p);
                }
            }
            Action::ShelfRemove(i) => {
                if (i as usize) < self.shelf_items.len() {
                    self.shelf_items.remove(i as usize);
                    shelf::save(&self.shelf_items);
                }
            }
            Action::ShelfClear => {
                self.shelf_items.clear();
                shelf::save(&self.shelf_items);
            }
            Action::ShelfAll => {}
            Action::QuickTimer => self.toggle_timer(),
            Action::HomeToggle(i) => {
                if let Some(e) = self.home_now.get(i as usize) {
                    self.home.toggle(&e.id);
                }
            }
            Action::DiscordConnect => self.discord.send(discord::Cmd::Connect),
            Action::DiscordMute => self.discord.send(discord::Cmd::ToggleMute),
            Action::DiscordDeaf => self.discord.send(discord::Cmd::ToggleDeaf),
            Action::DiscordForget => self.discord.send(discord::Cmd::Forget),
            Action::DiscordPortal => open_uri(discord::PORTAL),
            Action::PhoneFind => {
                if let Some(p) = &self.phone {
                    p.send(phone::Cmd::Announce);
                }
            }
            Action::PhonePair | Action::PhoneAccept | Action::PhoneReject | Action::PhoneUnpair | Action::PhoneMute => {
                let Some(d) = self.phone_current() else { return };
                let id = d.id.clone();
                if let Some(p) = &self.phone {
                    p.send(match a {
                        Action::PhonePair => phone::Cmd::Pair(id),
                        Action::PhoneAccept => phone::Cmd::Accept(id),
                        Action::PhoneReject => phone::Cmd::Reject(id),
                        Action::PhoneUnpair => phone::Cmd::Unpair(id),
                        _ => phone::Cmd::Mute(id),
                    });
                }
            }
            Action::PhoneDismiss(i) => {
                if let Some(d) = self.phone_current() {
                    if let Some(n) = d.notifs.get(i as usize) {
                        let (dev, id) = (d.id.clone(), n.id.clone());
                        if let Some(p) = &self.phone {
                            p.send(phone::Cmd::Dismiss { device: dev, id });
                        }
                    }
                }
            }
            Action::PhoneReply(i) => {
                if let Some(d) = self.phone_current() {
                    if let Some(rid) = d.notifs.get(i as usize).and_then(|n| n.reply_id.clone()) {
                        self.phone_reply = Some((d.id.clone(), rid, i as usize, String::new(), 0));
                        self.begin_keyboard();
                    }
                }
            }
            Action::PhoneSend => self.phone_send(),
            Action::LaunchItem(i) => {
                if let Some(l) = self.launcher.as_mut() {
                    l.sel = i as usize;
                }
                self.launcher_run(false);
            }
            Action::ActButton(i, b) => {
                if let Some(act) = self.act_list.get(i as usize) {
                    if let Some(btn) = act.buttons.get(b as usize) {
                        if !btn.open.is_empty() {
                            open_uri(&btn.open);
                        }
                        log(&format!("atividade: {} · clicou {}", act.id, btn.id));
                        self.acts.lock().unwrap().click(&act.id, &btn.id);
                    }
                }
            }
            Action::ActDismiss(i) => {
                if let Some(act) = self.act_list.get(i as usize) {
                    let id = act.id.clone();
                    self.acts.lock().unwrap().dismiss(&id);
                    self.activity_changed();
                }
            }
            Action::Stopwatch => self.toggle_stopwatch(),
            Action::SpotLike => self.spotify.send(spotify::Cmd::ToggleLike),
            Action::NotifClear => {
                self.notif_scroll = 0;
                self.sys.send(sys::Cmd::ClearNotifs);
            }
            Action::ToggleFocus => self.toggle_focus(),
            Action::ConnectCalendar => self.cal.send(gcal::Cmd::Connect),
            Action::OpenConfig => open(&config::path()),
            Action::LyricSeek(i) => {
                if let Some(t) = self.lyrics_now.as_ref().and_then(|l| l.lines.get(i as usize)).map(|(t, _)| *t) {
                    self.media.send(Cmd::Seek(t.max(0.0)));
                }
            }
            _ => {}
        }
    }

    /// Botão direito: abre a página do Windows correspondente.
    fn right_click(&mut self, x: f32, y: f32) {
        match self.hits.iter().find(|(r, _)| r.contains(x, y)).copied() {
            Some((_, Action::ToggleFocus)) => self.reset_focus(),
            Some((_, Action::QuickTimer)) => self.reset_timer(),
            Some((_, Action::Stopwatch)) => self.reset_stopwatch(),
            Some((_, a)) => {
                if let Some(page) = a.settings_page() {
                    open_uri(page);
                }
            }
            None if !self.settings_open() => self.open_settings(),
            None => {}
        }
    }
}

fn show_windows(main: HWND, shadow: HWND) {
    unsafe {
        let _ = ShowWindow(shadow, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(main, SW_SHOWNOACTIVATE);
        let f = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(main, HWND_TOPMOST, 0, 0, 0, 0, f);
        let _ = SetWindowPos(shadow, main, 0, 0, 0, 0, f); // sombra logo abaixo da ilha
    }
}

/// Regra por app: o programa da janela da frente está na lista `hide_for_apps`?
fn foreground_app_hidden(list: &str) -> bool {
    let names: Vec<String> = list.split([',', ';', ' ']).map(|n| n.trim().trim_end_matches(".exe").to_lowercase()).filter(|n| !n.is_empty()).collect();
    if names.is_empty() {
        return false;
    }
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        let Some(exe) = foreground_exe(pid) else { return false };
        names.iter().any(|n| *n == exe)
    }
}

struct ClaudeSess {
    key: String,
    project: String,
    text: String,
    waiting: bool,
    updated: Instant,
}

#[derive(Clone, Copy)]
struct MoveDrag {
    start: POINT,
    win: (i32, i32),
    active: bool,
}

/// A janela da frente é o app do Claude.
fn claude_in_front() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        foreground_exe(pid).as_deref() == Some("claude")
    }
}

/// Respostas online do lançador.
#[derive(Default)]
struct Online {
    /// Quanto 1 USD vale em cada moeda, e quando buscou.
    rates: Option<(std::collections::HashMap<String, f64>, Instant)>,
    rates_busy: bool,
    rates_err: Option<(String, Instant)>,
    /// "de|para|texto" → tradução.
    translations: std::collections::HashMap<String, std::result::Result<String, String>>,
    /// Última tradução pedida (as outras threads desistem).
    latest: String,
    busy: std::collections::HashSet<String>,
}

fn fetch_rates() -> std::result::Result<std::collections::HashMap<String, f64>, String> {
    let r = http::get("https://open.er-api.com/v6/latest/USD", &[])?;
    let j = r.json().ok_or("resposta inválida")?;
    let rates = j.get("rates").and_then(|v| v.as_object()).ok_or("sem cotações")?;
    Ok(rates.iter().filter_map(|(k, v)| Some((k.clone(), v.as_f64()?))).collect())
}

fn fetch_translation(from: &str, to: &str, text: &str) -> std::result::Result<String, String> {
    let url = format!("https://api.mymemory.translated.net/get?q={}&langpair={from}%7C{to}", http::encode(text));
    let r = http::get(&url, &[])?;
    let j = r.json().ok_or("resposta inválida")?;
    let t = j.pointer("/responseData/translatedText").and_then(|v| v.as_str()).ok_or("sem tradução")?;
    if t.trim().is_empty() || t.contains("MYMEMORY WARNING") {
        return Err("limite do serviço de tradução".into());
    }
    Ok(t.to_string())
}

/// Apps que usam o microfone para chamada (navegadores: Meet, Teams web...).
fn is_call_app(name: &str) -> bool {
    let n = name.to_lowercase();
    ["teams", "zoom", "slack", "skype", "webex", "whatsapp", "telegram", "signal", "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc", "meet", "facetime", "lync"].iter().any(|k| n.contains(k))
}

/// Nome bonito do app da chamada.
fn call_name(name: &str) -> String {
    let n = name.to_lowercase();
    let known = [("teams", "Teams"), ("zoom", "Zoom"), ("discord", "Discord"), ("slack", "Slack"), ("whatsapp", "WhatsApp"), ("msedge", "Edge"), ("chrome", "Chrome"), ("firefox", "Firefox"), ("brave", "Brave"), ("telegram", "Telegram"), ("webex", "Webex"), ("skype", "Skype")];
    if let Some((_, pretty)) = known.iter().find(|(k, _)| n.contains(k)) {
        return pretty.to_string();
    }
    let mut c = name.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// "spotify=#1DB954, discord=#5865F2" → cor do `exe` (sem .exe, minúsculas).
fn app_color(list: &str, exe: &str) -> Option<render::Color> {
    list.split([',', ';']).find_map(|pair| {
        let (name, col) = pair.split_once('=')?;
        (name.trim().trim_end_matches(".exe").eq_ignore_ascii_case(exe)).then(|| config::parse_color(col.trim()))
    })
}

fn foreground_exe(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        let file = path.rsplit('\\').next().unwrap_or(&path).to_lowercase();
        Some(file.trim_end_matches(".exe").to_string())
    }
}

fn is_fullscreen(own: HWND, shadow: HWND) -> bool {
    unsafe {
        // a tela do recorte (Win+Shift+S) cobre tudo, mas não é jogo; e janela
        // escondida ou "cloaked" que ficou com o foco também não conta
        let fg = GetForegroundWindow();
        if !fg.0.is_null() && fg != own && fg != shadow && !counts_as_fullscreen(fg) {
            return false;
        }
        if let Ok(st) = SHQueryUserNotificationState() {
            if st == QUNS_RUNNING_D3D_FULL_SCREEN || st == QUNS_PRESENTATION_MODE {
                return true;
            }
        }
        if fg.0.is_null() || fg == own || fg == shadow {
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

/// `false` para janelas que nunca são jogo/vídeo: o recorte de tela e janelas
/// que não estão visíveis de verdade.
fn counts_as_fullscreen(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(h, windows::Win32::Graphics::Dwm::DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
        if cloaked != 0 {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        !foreground_exe(pid).is_some_and(|e| is_snip_tool(&e))
    }
}

fn is_snip_tool(exe: &str) -> bool {
    matches!(exe, "screenclippinghost" | "snippingtool" | "screensketch")
}

unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let h = HWND_MAIN.with(|h| *h.borrow());
    let _ = PostMessageW(HWND(h as _), WM_FOREGROUND, WPARAM(0), LPARAM(0));
}

/// Uma janela apareceu: se for o progresso de cópia do Explorer, consulta.
unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, h: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    if id_object != 0 || id_child != 0 {
        return; // só janelas (OBJID_WINDOW, CHILDID_SELF)
    }
    let mut buf = [0u16; 64];
    let n = GetClassNameW(h, &mut buf) as usize;
    if String::from_utf16_lossy(&buf[..n]) == transfer::COPY_CLASS {
        let main = HWND_MAIN.with(|h| *h.borrow());
        let _ = PostMessageW(HWND(main as _), transfer::WM_TRANSFER, WPARAM(0), LPARAM(0));
    }
}

fn mmss_u32(v: u32) -> String {
    if v >= 3600 {
        format!("{}:{:02}:{:02}", v / 3600, v / 60 % 60, v % 60)
    } else {
        format!("{}:{:02}", v / 60, v % 60)
    }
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

#[derive(Clone, Copy)]
enum LaunchExtra {
    CopyPath,
    Shelf,
    Pin,
}

struct Game {
    pid: u32,
    fps: Option<fps::Fps>,
    err: Option<fps::Error>,
    nvml: Option<gputemp::Nvml>,
    gpu_temp: Option<u32>,
    gpu_util: Option<f32>,
    vram: Option<(u64, u64)>,
    /// Em chamada no Discord: `Some(alguém falando agora)`.
    voice: Option<bool>,
    /// Aviso que chegou durante o jogo, até quando fica.
    msg: Option<(String, Instant)>,
    ticks: u32,
    /// Para o resumo ao sair: nome, início e somas de FPS / 1% low.
    name: String,
    started: Instant,
    fps_sum: f64,
    fps_n: u32,
    low_sum: f64,
    low_n: u32,
}

impl Game {
    fn fps_avg(&self) -> Option<f32> {
        (self.fps_n > 0).then(|| (self.fps_sum / self.fps_n as f64) as f32)
    }
    fn low_avg(&self) -> Option<f32> {
        (self.low_n > 0).then(|| (self.low_sum / self.low_n as f64) as f32)
    }
}

/// "timberborn" → "Timberborn"; "cs2" → "Cs2".
fn game_name(exe: &str) -> String {
    let mut c = exe.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Resumo ao sair do jogo; sessões curtas (menos de 2 min) não contam.
fn session_text(name: &str, secs: u64, fps: Option<f32>, low: Option<f32>) -> Option<(String, String)> {
    if secs < 120 {
        return None;
    }
    let mins = secs / 60;
    let took = if mins >= 60 { format!("{} h {:02} min", mins / 60, mins % 60) } else { format!("{mins} min") };
    let title = if name.is_empty() { format!("Sessão de jogo: {took}") } else { format!("{name}: {took}") };
    let sub = match (fps, low) {
        (Some(f), Some(l)) => format!("Média {f:.0} FPS · 1% low {l:.0}"),
        (Some(f), None) => format!("Média {f:.0} FPS"),
        _ => "Bom jogo!".to_string(),
    };
    Some((title, sub))
}

/// Título e linha do resumo da manhã.
fn morning_text(hour: u32, events: &[gcal::Event], wx: Option<&weather::Weather>, todo: usize, now: i64) -> (String, String) {
    let title = if hour < 12 { "Bom dia" } else if hour < 18 { "Boa tarde" } else { "Boa noite" }.to_string();
    let mut parts: Vec<String> = Vec::new();
    let today: Vec<&gcal::Event> = events.iter().filter(|e| e.day.is_empty() && (e.start == 0 || e.end > now)).collect();
    match today.iter().find(|e| e.start > now) {
        Some(e) if today.len() > 1 => parts.push(format!("{} eventos · {} {}", today.len(), e.time, e.title)),
        Some(e) => parts.push(format!("{} {}", e.time, e.title)),
        None if today.is_empty() => parts.push("Agenda livre hoje".into()),
        None => parts.push(format!("{} evento(s) hoje", today.len())),
    }
    if let Some(w) = wx {
        parts.push(format!("{:.0}° {}", w.temp, w.describe().to_lowercase()));
    }
    if todo > 0 {
        parts.push(if todo == 1 { "1 tarefa".into() } else { format!("{todo} tarefas") });
    }
    (title, parts.join(" · "))
}

/// "Alt+X", "Ctrl+Shift+E", "Win+F1" → (modificadores, tecla virtual).
/// "Win+Alt+Space" → "Win+Alt+Espaço" (para mostrar).
fn key_label(k: &str) -> String {
    k.split('+').map(|p| if p.trim().eq_ignore_ascii_case("space") { "Espaço" } else { p.trim() }).collect::<Vec<_>>().join("+")
}

/// Os dois atalhos juntos (para saber se mudou algum).
fn hotkeys_key(cfg: &Config) -> String {
    format!("{}|{}|{}|{}|{}", cfg.explorer_hotkey, cfg.launcher_hotkey, cfg.ocr_hotkey, cfg.color_hotkey, cfg.audio_out_hotkey)
}

/// Segundos sem mexer no mouse/teclado.
fn idle_secs() -> u32 {
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
        let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        if GetLastInputInfo(&mut li).as_bool() { windows::Win32::System::SystemInformation::GetTickCount().wrapping_sub(li.dwTime) / 1000 } else { 0 }
    }
}

/// "FLA 1 × 0 PAL · 67'" / "Hoje 21:30 · FLA × PAL" / "Fim · FLA 2 × 1 PAL".
fn football_line(m: &football::Match) -> String {
    match m.phase {
        football::Phase::Live => format!("{} · {}", m.score(), m.clock),
        football::Phase::Done => format!("Fim · {}", m.score()),
        football::Phase::Pre => {
            let (_, _, d, min) = gcal::unix_to_local(m.start);
            let (_, _, today, _) = gcal::unix_to_local(gcal::now_unix());
            let day = if d == today { "Hoje" } else { "Amanhã" };
            format!("{day} {:02}:{:02} · {} × {}", min / 60, min % 60, m.home_abbr, m.away_abbr)
        }
    }
}

unsafe extern "system" fn picker_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            with_app(|a| a.picker_update());
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            with_app(|a| a.picker_done(true));
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            with_app(|a| a.picker_done(false));
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == 0x1B => {
            with_app(|a| a.picker_done(false));
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == 0x0D => {
            with_app(|a| a.picker_done(true));
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Ok(c) = LoadCursorW(None, IDC_CROSS) {
                SetCursor(c);
            }
            LRESULT(1)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn parse_hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u16)> {
    let mut mods = HOT_KEY_MODIFIERS(0);
    let mut key = None;
    for part in s.split('+').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()) {
        match part.as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" | "windows" => mods |= MOD_WIN,
            k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric()) => key = Some(k.to_ascii_uppercase().as_bytes()[0] as u16),
            k if k.starts_with('f') && k[1..].parse::<u16>().is_ok_and(|n| (1..=24).contains(&n)) => key = Some(0x70 + k[1..].parse::<u16>().unwrap() - 1),
            "espaço" | "space" => key = Some(0x20),
            _ => return None,
        }
    }
    let key = key?;
    (mods.0 != 0).then_some((mods, key))
}

/// Instantes dos avisos de um evento: `before` min antes e, se `every` > 0,
/// de `every` em `every` min até o início (incluindo o início).
fn reminder_times(start: i64, before: u32, every: u32) -> Vec<i64> {
    if before == 0 {
        return Vec::new();
    }
    let first = start - before as i64 * 60;
    if every == 0 {
        return vec![first];
    }
    let mut out = Vec::new();
    let mut t = first;
    while t < start && out.len() < 200 {
        out.push(t);
        t += every as i64 * 60;
    }
    out.push(start);
    out
}

fn reminders_path() -> std::path::PathBuf {
    config::dir().join("reminders.json")
}

fn load_event_reminders() -> std::collections::HashMap<String, (u32, u32)> {
    std::fs::read(reminders_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_event_reminders(map: &std::collections::HashMap<String, (u32, u32)>) {
    if let Ok(text) = serde_json::to_string(map) {
        let _ = std::fs::write(reminders_path(), text);
    }
}

/// Coloca texto na área de transferência (link do Meet).
fn set_clipboard(text: &str) {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(h);
                let _ = SetClipboardData(13 /* CF_UNICODETEXT */, HANDLE(h.0));
            }
        }
        let _ = CloseClipboard();
    }
}

/// Texto da área de transferência (Ctrl+V nos campos de texto).
/// O que foi copiado pediu para ficar fora de históricos (senhas etc.).
fn clipboard_private() -> bool {
    use windows::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
    unsafe {
        let ex = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let no_hist = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        let no_cloud = RegisterClipboardFormatW(w!("CanUploadToCloudClipboard"));
        (ex != 0 && IsClipboardFormatAvailable(ex).is_ok()) || (no_hist != 0 && IsClipboardFormatAvailable(no_hist).is_ok()) || (no_cloud != 0 && IsClipboardFormatAvailable(no_cloud).is_ok())
    }
}

fn clipboard_text() -> Option<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    unsafe {
        OpenClipboard(None).ok()?;
        let out = (|| {
            let h = GetClipboardData(13 /* CF_UNICODETEXT */).ok()?;
            let g = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut n = 0;
            while *p.add(n) != 0 && n < 4096 {
                n += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, n));
            let _ = GlobalUnlock(g);
            Some(s)
        })();
        let _ = CloseClipboard();
        out
    }
}

fn home_settings(cfg: &Config) -> home::Settings {
    home::Settings { url: cfg.ha_url.clone(), token: cfg.ha_token.clone(), entities: cfg.ha_entities.clone(), doorbell: cfg.ha_doorbell.clone() }
}

/// (Client ID, Secret) do Discord, vazios com a aba desligada.
fn discord_keys(cfg: &Config) -> (String, String) {
    if cfg.discord {
        (cfg.discord_client_id.trim().to_string(), cfg.discord_client_secret.trim().to_string())
    } else {
        (String::new(), String::new())
    }
}

fn open_uri(uri: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(uri), None, None, SW_SHOWNORMAL);
    }
}

fn open(path: &std::path::Path) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path.as_os_str()), None, None, SW_SHOWNORMAL);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => {
            let editing = with_app(|a| a.typing()).unwrap_or(false);
            return LRESULT(if editing { MA_ACTIVATE } else { MA_NOACTIVATE } as isize);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            with_app(|a| a.mouse_down(x, y));
        }
        WM_CHAR => {
            with_app(|a| a.key_char(wp.0 as u32));
        }
        WM_KEYDOWN => {
            let handled = with_app(|a| a.key_down(wp.0 as u16)).unwrap_or(false);
            if !handled {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        WM_KILLFOCUS => {
            with_app(|a| {
                // clicou fora: o lançador fecha (como o do Windows)
                if a.launcher.is_some() {
                    a.close_launcher();
                }
                a.end_edit(true);
                if let Some(c) = a.compose.as_mut() {
                    c.editing = false;
                    a.end_keyboard();
                    a.paint();
                }
            });
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            let out = with_app(|a| {
                a.mouse_move(x, y);
                a.shelf_drag.take()
            })
            .flatten();
            if let Some(items) = out {
                // o Windows roda o laço do arrasto aqui dentro: fora do empréstimo do App
                let folder = items[0].parent().map(|p| p.to_path_buf()).unwrap_or_default();
                shelf::DRAGGING_OUT.store(true, std::sync::atomic::Ordering::Relaxed);
                explorer::dnd::drag_out(hwnd, &folder, &items);
                shelf::DRAGGING_OUT.store(false, std::sync::atomic::Ordering::Relaxed);
                with_app(|a| a.after_shelf_drag());
            }
        }
        privacy::WM_PRIVACY => {
            with_app(|a| a.privacy_changed());
        }
        shelf::WM_SHELF => {
            with_app(|a| a.shelf_msg(wp.0));
        }
        transfer::WM_TRANSFER => {
            with_app(|a| a.poll_transfers());
        }
        battery::WM_BATTERY => {
            with_app(|a| a.battery_changed());
        }
        spotify::WM_SPOTIFY => {
            with_app(|a| a.spotify_changed());
        }
        api::WM_ACTIVITY => {
            with_app(|a| a.activity_changed());
        }
        github::WM_GITHUB => {
            with_app(|a| a.github_changed());
        }
        WM_MOUSELEAVE => {
            with_app(|a| a.mouse_leave());
        }
        WM_CAPTURECHANGED => {
            // perdeu o mouse no meio do arrasto (Alt+Tab etc.): fica onde está
            with_app(|a| {
                if let Some(m) = a.mv.take() {
                    if m.active {
                        a.finish_move();
                    }
                }
            });
        }
        install::WM_QUIT_APP => {
            queda::saindo(); // instalador/atualização fechando: queda agora não reabre
            let _ = DestroyWindow(hwnd);
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_LAUNCHER => {
            with_app(|a| a.toggle_launcher());
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_OCR => {
            with_app(|a| a.start_ocr());
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_COLOR => {
            with_app(|a| if a.picker.is_some() { a.picker_done(true) } else { a.start_picker() });
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_AUDIO => {
            with_app(|a| a.switch_output(""));
        }
        football::WM_FOOTBALL => {
            with_app(|a| a.football_changed());
        }
        home::WM_HOME => {
            with_app(|a| a.home_changed());
        }
        WM_WIN_E => {
            // Win+E: o nosso explorador, na pasta de sempre
            with_app(|a| explorer::toggle(a.theme.accent));
        }
        dock_win::WM_DOCK => {
            with_app(|a| match wp.0 {
                1 => a.open_launcher(),
                // a dock salvou os fixados: não perder na próxima vez que a ilha salvar
                3 => {
                    let c = config::load().0;
                    a.cfg.dock_apps = c.dock_apps;
                    a.cfg.dock_groups = c.dock_groups;
                }
                // mini player / menu da dock
                4 => a.media.send(media::Cmd::TogglePlay),
                5 => a.media.send(media::Cmd::Next),
                6 => a.media.send(media::Cmd::Prev),
                // roda do mouse em cima de um app: volume dele
                7 => a.dock_wheel(lp.0 as i32),
                // menu do relógio: começa/pausa o foco
                9 => a.toggle_focus(),
                // roda na setinha da bandeja: volume geral
                8 => {
                    if let Some(au) = a.audio.as_ref() {
                        au.change(0.02 * (lp.0 as i32 as f32 / 120.0));
                        if let Some((v, m)) = au.get() {
                            a.show_osd(OsdKind::Volume, v, m);
                        }
                    }
                }
                n if n > 100 => dock_win::open_nth(n - 100),
                _ => {
                    a.open_settings();
                    a.set_view.cat = 7;
                    a.set_view.scroll = 0.0;
                    a.paint();
                }
            });
        }
        quotes::WM_QUOTES => {
            with_app(|a| a.quotes_changed());
        }
        discord::WM_DISCORD => {
            with_app(|a| a.discord_changed());
        }
        ocr::WM_OCR => {
            with_app(|a| a.ocr_done());
        }
        ask::WM_ASK => {
            with_app(|a| a.ask_done());
        }
        WM_LAUNCH_INDEX => {
            with_app(|a| a.launcher_search());
        }
        WM_PHONE => {
            with_app(|a| a.phone_changed());
        }
        WM_UPDATE => {
            with_app(|a| a.update_changed());
        }
        0x0218 /* WM_POWERBROADCAST */ if wp.0 == 0x000A /* PBT_APMPOWERSTATUSCHANGE */ => {
            with_app(|a| a.power_changed());
        }
        WM_CLIPBOARDUPDATE => {
            with_app(|a| a.clipboard_changed());
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_EXPLORER => {
            let accent = with_app(|a| a.theme.accent).unwrap_or([0.35, 0.78, 0.98, 1.0]);
            explorer::toggle(accent);
        }
        frames::WM_FRAME => {
            with_app(|a| a.frame());
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as u16 as i16;
            with_app(|a| a.wheel(delta));
        }
        WM_VOLKEY => {
            with_app(|a| a.volume_key(wp.0 as u16));
        }
        audio::WM_VOLUME => {
            let v = wp.0 as f32 / 1000.0;
            let m = lp.0 != 0;
            with_app(|a| a.show_osd(OsdKind::Volume, v, m));
        }
        audio::WM_AUDIO_DEVICE => {
            with_app(|a| {
                if let Some(au) = a.audio.as_mut() {
                    au.rebind();
                }
            });
        }
        audio::WM_BRIGHTNESS => {
            let b = wp.0 as f32 / 100.0;
            with_app(|a| a.show_osd(OsdKind::Brightness, b, false));
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            with_app(|a| a.click(x, y));
        }
        WM_RBUTTONUP => {
            let (x, y) = xy(lp);
            with_app(|a| a.right_click(x, y));
        }
        sys::WM_SYS => {
            with_app(|a| a.sys_changed());
        }
        WM_TIMER => {
            let id = wp.0;
            with_app(|a| match id {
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
                T_TICK => {
                    if a.cfg.modules.system || a.cfg.modules.battery {
                        a.sampler.sample();
                    }
                    if a.tab == Tab::Controls && a.open.value > 0.5 {
                        a.refresh_mixer();
                        if a.cfg.temps {
                            a.sample_temps();
                        }
                    }
                    if a.cfg.net_speed && a.open.value > 0.5 {
                        a.net.sample();
                    }
                    a.leave_watchdog();
                    if !a.animating() {
                        a.paint();
                    }
                }
                T_CONFIG => {
                    let _ = KillTimer(hwnd, T_CONFIG);
                    a.reload_config();
                }
                T_CLAUDE => a.claude_rotate(),
                T_LAYOUT => a.layout_tick(),
                T_PICKER => a.picker_done(false),
                T_TRANSFER => a.poll_transfers(),
                T_QUICK => a.quick_tick(),
                T_ACTIVITY => a.activity_tick(),
                T_FACE => a.face_tick(),
                T_CAPTURE => {
                    a.capture_tries += 1;
                    if a.capture_pending.is_none() || a.try_capture() || a.capture_tries >= 20 {
                        if a.capture_pending.is_some() && a.capture_tries >= 20 {
                            log("captura: a imagem não chegou na área de transferência");
                        }
                        let _ = KillTimer(hwnd, T_CAPTURE);
                    }
                }
                T_CALL => {
                    if a.call.is_none() {
                        let _ = KillTimer(hwnd, T_CALL);
                    } else {
                        if a.open.value > 0.5 {
                            a.mic_muted = audio::mic_mute(false).unwrap_or(a.mic_muted);
                        }
                        if !a.animating() {
                            a.paint();
                        }
                    }
                }
                T_MINUTE => {
                    a.schedule_minute();
                    a.break_check();
                    a.notes_due();
                    a.join_check();
                    a.morning_check();
                    a.temp_check();
                    a.bat_minutes += 1;
                    if a.bat_minutes % 5 == 0 {
                        a.batteries.refresh(0);
                    }
                    if !a.claude_sess.is_empty() {
                        a.update_claude(); // limpa conversas esquecidas
                    }
                    if !a.animating() {
                        a.paint();
                    }
                }
                T_FG_RECHECK => {
                    let _ = KillTimer(hwnd, T_FG_RECHECK);
                    a.check_fullscreen();
                }
                T_MARQUEE => a.marquee_tick(),
                T_LYRIC => {
                    if !a.animating() {
                        a.paint(); // paint reagenda para a próxima linha
                    } else {
                        a.schedule_lyric();
                    }
                }
                T_FOCUS => a.focus_tick(),
                T_REMIND => a.check_reminders(),
                T_GAME => a.game_tick(),
                T_SAVE => {
                    let _ = KillTimer(hwnd, T_SAVE);
                    if a.dragging.is_none() {
                        a.save_settings();
                    } else {
                        SetTimer(hwnd, T_SAVE, 600, None);
                    }
                }
                T_OSD => {
                    let _ = KillTimer(hwnd, T_OSD);
                    if a.osd.go(0.0) {
                        a.start_anim();
                    }
                }
                _ => {}
            });
        }
        media::WM_MEDIA => {
            with_app(|a| a.media_changed());
        }
        weather::WM_WEATHER => {
            with_app(|a| {
                a.weather_now = a.weather.state.lock().unwrap().clone();
                a.rain_check();
                if !a.animating() {
                    a.paint();
                }
            });
        }
        lyrics::WM_LYRICS => {
            with_app(|a| a.lyrics_arrived());
        }
        gcal::WM_CAL => {
            with_app(|a| a.calendar_changed());
        }
        api::WM_API => {
            with_app(|a| a.api_notices());
        }
        WM_FOREGROUND => {
            with_app(|a| {
                a.check_fullscreen();
                a.update_app_accent();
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
                let connected = with_app(|a| a.cal_state.connected).unwrap_or(false);
                let upd: Option<Option<String>> = with_app(|a| a.updater.as_ref().map(|u| u.ready.lock().unwrap().as_ref().map(|(v, _)| v.clone()))).flatten();
                let profile = with_app(|a| a.cfg.profile.clone()).unwrap_or_default();
                match tray::menu(hwnd, connected, upd.as_ref().map(|o| o.as_deref()), &profile) {
                    tray::CMD_PROFILE_NORMAL => {
                        with_app(|a| a.set_profile("normal"));
                    }
                    tray::CMD_PROFILE_WORK => {
                        with_app(|a| a.set_profile("trabalho"));
                    }
                    tray::CMD_PROFILE_GAME => {
                        with_app(|a| a.set_profile("jogo"));
                    }
                    tray::CMD_CAPTURE => {
                        with_app(|a| a.start_capture());
                    }
                    tray::CMD_UPDATE => {
                        let p = with_app(|a| a.updater.as_ref().and_then(|u| u.ready.lock().unwrap().as_ref().map(|(_, p)| p.clone()))).flatten();
                        if let Some(p) = p {
                            update::apply(&p);
                        }
                    }
                    tray::CMD_CHECK_UPDATE => {
                        with_app(|a| {
                            if let Some(u) = &a.updater {
                                u.check_now();
                            }
                        });
                    }
                    tray::CMD_CAL_CONNECT => {
                        with_app(|a| {
                            if a.cfg.google_client_id.is_empty() {
                                open(&config::path());
                            } else {
                                a.cal.send(gcal::Cmd::Connect);
                            }
                        });
                    }
                    tray::CMD_CAL_DISCONNECT => {
                        with_app(|a| a.cal.send(gcal::Cmd::Disconnect));
                    }
                    tray::CMD_EXPLORER => {
                        let accent = with_app(|a| a.theme.accent).unwrap_or([0.35, 0.78, 0.98, 1.0]);
                        explorer::toggle(accent);
                    }
                    tray::CMD_SETTINGS => {
                        with_app(|a| a.open_settings());
                    }
                    tray::CMD_EDIT => open(&config::path()),
                    tray::CMD_FOLDER => open(&config::dir()),
                    tray::CMD_RELOAD => {
                        with_app(|a| a.reload_config());
                    }
                    tray::CMD_QUIT => {
                        queda::saindo();
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
        }
        WM_ENDSESSION => {
            // fim da sessão do Windows (sair/desligar): não reabre
            if wp.0 != 0 {
                queda::saindo();
            }
        }
        WM_DESTROY => {
            queda::saindo();
            dock_win::shutdown();
            HOOK_ON.store(false, Ordering::Relaxed);
            with_app(|a| {
                if !a.kb_hook.is_invalid() {
                    let _ = UnhookWindowsHookEx(a.kb_hook);
                }
            });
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

unsafe extern "system" fn shadow_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// `ilhota --snapshot <pasta>`: desenha alguns estados em PNG, sem janela.
fn snapshot(dir: &str) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let _ = std::fs::create_dir_all(dir);
    let s = 1.5;
    let art = std::fs::read(format!("{dir}/capa.jpg")).ok().map(std::sync::Arc::new);
    let song = NowPlaying {
        title: "Uma música com um nome bem comprido para testar o corte".into(),
        artist: "Artista Exemplo".into(),
        album: "Álbum".into(),
        app: "Spotify.exe".into(),
        playing: true,
        art_id: art.is_some() as u64,
        art,
        position: 83.0,
        duration: 225.0,
        anchor: None,
    };
    let mut st = stats::Snapshot { cpu: 0.23, ram: 0.61, ..Default::default() };
    st.battery = Some(stats::Battery { percent: 82, charging: false });

    let island = Config { mode: config::Mode::Island, ..Config::default() };
    let mut notch = Config::default();
    notch.mode = config::Mode::Notch;
    let mut sys_st = sys::State { bt: Some(true), wifi: None, notif_access: true, ..Default::default() };
    sys_st.bt_devices.push(("1".into(), "MX Master 3S".into()));
    sys_st.net = sys::Net { connected: true, internet: true, wlan: false, name: "Ethernet".into(), bars: None };
    let now_ft = unsafe {
        let f = GetSystemTimeAsFileTime();
        ((f.dwHighDateTime as i64) << 32) | f.dwLowDateTime as i64
    };
    for (i, (app, title, body)) in [("WhatsApp", "Maria", "Chego em 10 minutos, pode descer"), ("Segurança do Windows", "Resumo do Microsoft Defender", "Nenhuma ameaça encontrada"), ("Outlook", "Reunião às 15h", "Sala 3 · Planejamento")].iter().enumerate() {
        sys_st.notifs.push(sys::Notif { id: i as u32, app: app.to_string(), title: title.to_string(), body: body.to_string(), time: now_ft - (i as i64 * 7 + 2) * 600_000_000 });
    }
    let wx = weather::Weather { place: "São Paulo".into(), temp: 27.0, code: 2, is_day: true, max: 28.0, min: 20.0, rain_in: Some(15) };
    let mut cal_st = gcal::CalState { configured: true, connected: true, ..Default::default() };
    for (t, title, day) in [("15:00", "Reunião de planejamento", ""), ("18:30", "Academia", ""), ("09:00", "Dentista", "amanhã")] {
        cal_st.events.push(gcal::Event { id: title.into(), title: title.into(), time: t.into(), day: day.into(), start: 0, end: 0, meet: false, link: String::new() });
    }
    let ly = lyrics::Lyrics { key: String::new(), lines: vec![(60.0, "Primeira linha da música".into()), (70.0, "Segunda linha".into()), (80.0, "Esta é a linha cantada agora".into()), (90.0, "Próxima linha".into()), (100.0, "Mais uma".into())] };
    let set_a = settings::View { cat: 1, ..Default::default() };
    let set_b = settings::View { cat: 0, editing: Some((10, "Segoe UI Varia".into(), 14)), calendar_label: "Conectar".into(), ..Default::default() };
    let (cy, cm, cd) = gcal::date_after(2);
    let compose_demo = ui::Compose { title: "Call com o time".into(), caret: 15, editing: true, year: cy, month: cm, day: cd, view_year: cy, view_month: cm, start_min: 15 * 60 + 30, dur: 60, before: 30, every: 5, meet: true, busy: false, ..Default::default() };
    let island_phone = Config { phone: true, ..island.clone() };
    let island_discord = Config { discord: true, ..island.clone() };
    let home_demo = vec![
        home::Entity { id: "light.sala".into(), name: "Luz da sala".into(), on: Some(true) },
        home::Entity { id: "light.quarto".into(), name: "Quarto".into(), on: Some(false) },
        home::Entity { id: "switch.tomada_pc".into(), name: "Tomada do PC".into(), on: Some(true) },
        home::Entity { id: "fan.ventilador".into(), name: "Ventilador".into(), on: None },
    ];
    let discord_demo = {
        let m = |id: &str, name: &str, speaking: bool, muted: bool, deaf: bool| discord::Member { id: id.into(), name: name.into(), speaking, muted, deaf };
        discord::State {
            phase: discord::Phase::Ready,
            me: "1".into(),
            user: "Gustavo".into(),
            channel_id: Some("c1".into()),
            channel: "Geral".into(),
            guild: "Amigos do CS".into(),
            members: vec![m("1", "Gustavo", false, true, false), m("2", "Ana Clara", true, false, false), m("3", "bia", false, false, false), m("4", "Rafa_07", true, false, false), m("5", "João", false, true, true)],
            mute: true,
            deaf: false,
            error: None,
        }
    };
    // vídeo em tela cheia: só o rostinho (o que a ilha usa no lugar do config)
    let video_cfg = Config { collapsed_width: 64.0, modules: config::Modules { clock: false, ..island.modules.clone() }, ..island.clone() };
    let mixer_demo = vec![
        ui::MixerRow { name: "Sistema".into(), volume: 0.64, muted: false },
        ui::MixerRow { name: "Spotify".into(), volume: 0.8, muted: false },
        ui::MixerRow { name: "Discord".into(), volume: 0.45, muted: false },
        ui::MixerRow { name: "Chrome".into(), volume: 1.0, muted: true },
    ];
    let notes_demo = {
        let mut st = notes::Store::default();
        st.add("Pagar a conta de luz");
        st.add("Responder o e-mail do cliente");
        st.add("Comprar café");
        st.items[1].remind_at = Some(15 * 60);
        st.toggle(2);
        st.items
    };
    let cases: [(&str, &Config, f32, bool, Option<f32>); 57] = [
        ("1-fechada-relogio", &island, 0.0, false, None),
        ("2-fechada-musica", &island, 0.0, true, None),
        ("3-fechada-rolando", &island, 0.0, true, Some(120.0)),
        ("4-meio", &island, 0.5, true, None),
        ("5-aberta-musica", &island, 1.0, true, None),
        ("6-aberta-relogio", &island, 1.0, false, None),
        ("7-notch-aberto", &notch, 1.0, true, None),
        ("8-volume", &island, 0.0, true, None),
        ("9-controles", &island, 1.0, true, None),
        ("10-notificacoes", &island, 1.0, true, None),
        ("11-aviso", &island, 0.0, true, None),
        ("12-fechada-letra", &island, 0.0, true, None),
        ("13-fechada-foco", &island, 0.0, true, None),
        ("14-hoje", &island, 1.0, true, None),
        ("15-letra", &island, 1.0, true, None),
        ("16-config-tamanho", &island, 1.0, true, None),
        ("17-config-aparencia", &island, 1.0, true, None),
        ("18-novo-evento", &island, 1.0, true, None),
        ("19-claude", &island, 0.0, true, None),
        ("20-claude-sem-musica", &island, 0.0, false, None),
        ("21-download", &island, 0.0, true, None),
        ("22-copia-sem-musica", &island, 0.0, false, None),
        ("23-prateleira", &island, 1.0, true, None),
        ("24-prateleira-soltando", &island, 1.0, true, None),
        ("25-github", &island, 0.0, true, None),
        ("26-timer-sem-musica", &island, 0.0, false, None),
        ("27-atividade", &island, 0.0, true, None),
        ("28-atividades", &island, 1.0, true, None),
        ("29-lancador", &island, 1.0, true, None),
        ("30-celular", &island_phone, 1.0, true, None),
        ("31-rosto", &island, 0.0, false, None),
        ("32-rosto-feliz", &island, 0.0, false, None),
        ("33-rosto-surpreso", &island, 0.0, false, None),
        ("34-rosto-sono", &island, 0.0, false, None),
        ("35-controles-mixer", &island, 1.0, true, None),
        ("36-notas", &island, 1.0, false, None),
        ("37-reuniao-fechada", &island, 0.0, false, None),
        ("38-reuniao-aberta", &island, 1.0, true, None),
        ("39-evento-chegando", &island, 0.0, true, None),
        ("40-carregando", &island, 0.0, false, None),
        ("41-rede", &island, 1.0, true, None),
        ("42-editar-evento", &island, 1.0, true, None),
        ("43-entrar-reuniao", &island, 1.0, true, None),
        ("44-video-rostinho", &video_cfg, 0.0, false, None),
        ("45-conta-gotas", &island, 0.0, true, None),
        ("46-pergunta-claude", &island, 1.0, true, None),
        ("47-hoje-placar", &island, 1.0, true, None),
        ("48-rosto-dormindo", &island, 0.0, false, None),
        ("49-rosto-festa", &island, 0.0, false, None),
        ("50-placar-fechada", &island, 0.0, false, None),
        ("51-discord", &island_discord, 1.0, true, None),
        ("52-rosto-dancando", &island, 0.0, true, None),
        ("53-hoje-cotacoes", &island, 1.0, true, None),
        ("54-rosto-chuva", &island, 0.0, false, None),
        ("55-rosto-calor", &island, 0.0, false, None),
        ("56-rosto-frio", &island, 0.0, false, None),
        ("57-controles-casa", &island, 1.0, true, None),
    ];
    let compose_edit = {
        let mut c = compose_demo.clone();
        c.edit_id = Some("x".into());
        c.title = "Reunião de equipe".into();
        c.confirm_delete = true;
        c
    };
    let phone_demo = vec![phone::Device {
        id: "x".into(),
        name: "Galaxy S23".into(),
        connected: true,
        paired: true,
        battery: Some((76, false)),
        pairing: None,
        ringing: None,
        notifs: vec![
            phone::Notif { id: "1".into(), app: "WhatsApp".into(), title: "Mãe".into(), text: "Vem jantar hoje?".into(), reply_id: Some("r".into()), clearable: true },
            phone::Notif { id: "2".into(), app: "Gmail".into(), title: "Fatura de dezembro".into(), text: "Sua fatura chegou".into(), reply_id: None, clearable: true },
            phone::Notif { id: "3".into(), app: "Instagram".into(), title: "joao.silva".into(), text: "curtiu sua foto".into(), reply_id: None, clearable: true },
        ],
    }];
    let launch_demo = {
        let idx = launcher::Index { apps: vec![launcher::Entry::new("Spotify".into(), "x".into(), false), launcher::Entry::new("Speedtest".into(), "y".into(), false)], files: vec![launcher::Entry::new("specs-ilhota.pdf".into(), "C:/Users/voce/Documents/specs-ilhota.pdf".into(), false)] };
        let q = "sp".to_string();
        launcher::State { results: launcher::search(&q, &idx, &[]), caret: 2, query: q, sel: 0, answer: None }
    };
    let ask_demo = launcher::State {
        query: "? como faço uma média móvel no DAX".into(),
        caret: 34,
        answer: Some(launcher::Answer {
            question: "como faço uma média móvel no DAX".into(),
            text: Some("Use AVERAGEX com DATESINPERIOD:
1. Média 7d = AVERAGEX(DATESINPERIOD(Calendario[Data], MAX(Calendario[Data]), -7, DAY), [Vendas])
2. Coloque a medida num visual com a data no eixo.".into()),
            error: false,
        }),
        ..Default::default()
    };
    let act_demo = {
        let mut st = activity::Store::default();
        for j in [
            serde_json::json!({"id": "r", "title": "Render · video-final.mp4", "progress": 62, "detail": "1080p · 3 min restando", "icon": "render", "buttons": [{"id": "stop", "label": "Parar"}]}),
            serde_json::json!({"id": "b", "title": "cargo build --release", "detail": "Compiling ilhota v0.1.0", "icon": "code"}),
            serde_json::json!({"id": "d", "title": "Deploy · produção", "progress": 0.3, "icon": "deploy", "buttons": [{"label": "Abrir", "open": "https://example.com"}]}),
        ] {
            st.apply(activity::Update::from_json(&j).unwrap());
        }
        // cronômetro parado em 0:00 (elapsed de um instante no futuro dá zero),
        // senão a imagem muda conforme a máquina demora para chegar neste caso
        let later = std::time::Instant::now() + std::time::Duration::from_secs(86_400);
        for a in st.list.iter_mut() {
            a.started = later;
        }
        st.list
    };
    let bat_demo = vec![battery::Dev { name: "MX Master 3S".into(), pct: 50, kind: battery::Kind::Mouse }, battery::Dev { name: "HS80".into(), pct: 43, kind: battery::Kind::Headset }];
    let shelf_demo: Vec<std::path::PathBuf> = ["README.md", "Cargo.toml", "src", "config.default.toml", "docs"].iter().map(std::path::PathBuf::from).filter(|p| p.exists()).map(|p| std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)).collect();
    for (name, cfg, p, with_song, marquee) in cases {
        let theme = Theme::from(cfg);
        let big = name.starts_with("16-") || name.starts_with("17-") || name.starts_with("18-") || name.starts_with("29-") || name.starts_with("42-") || name.starts_with("46-");
        let (w, h) = window_size(cfg, s, big);
        let mut sr = Renderer::new(w, h, s, &cfg.font_family)?;
        let media = if with_song { Some(&song) } else { None };
        let mut shelf_items = Vec::new();
        if name.starts_with("23-") || name.starts_with("24-") {
            for p in &shelf_demo {
                let key = format!("shelf:{}", p.display());
                if let (Some(h), _) = explorer::shell::icon_and_type(p, p.is_dir(), true) {
                    sr.add_hicon(&key, h);
                    explorer::shell::destroy_icon(h);
                }
                shelf_items.push(ui::ShelfItem { name: p.file_name().unwrap_or_default().to_string_lossy().to_string(), key });
            }
        }
        let frame = ui::Frame {
            cfg,
            theme: &theme,
            progress: p,
            media_mix: if with_song || name.starts_with("20-") || name.starts_with("22-") { 1.0 } else { 0.0 },
            media_w: 0.0,
            peek_only: false,
            media,
            stats: &st,
            sys: &sys_st,
            tab: if name.starts_with("41-") { Tab::Controls } else if name.starts_with("30-") { Tab::Phone } else if name.starts_with("57-") { Tab::Controls } else if name.starts_with("51-") { Tab::Discord } else if name.starts_with("28-") { Tab::Activity } else if name.starts_with("18-") { Tab::Today } else if name.starts_with("9-") || name.starts_with("35-") { Tab::Controls } else if name.starts_with("36-") { Tab::Notes } else if name.starts_with("10-") { Tab::Notifs } else if name.starts_with("14-") || name.starts_with("43-") || name.starts_with("47-") || name.starts_with("53-") { Tab::Today } else if name.starts_with("15-") { Tab::Lyrics } else if name.starts_with("23-") || name.starts_with("24-") { Tab::Shelf } else { Tab::Media },
            notif_scroll: 0,
            now_ft,
            clock: (14, 37, 2, 12, 3),
            hovered: if p == 1.0 { Some(Action::TogglePlay) } else { None },
            marquee,
            osd: if name.starts_with("8-") || name.starts_with("11-") || name.starts_with("40-") || name.starts_with("45-") { 1.0 } else { 0.0 },
            osd_kind: if name.starts_with("11-") || name.starts_with("45-") { OsdKind::Notice } else if name.starts_with("40-") { OsdKind::Charge } else { OsdKind::Volume },
            osd_value: 0.64,
            osd_muted: false,
            osd_glyph: if name.starts_with("45-") { ui::G_COLOR } else { ui::G_BT },
            osd_title: if name.starts_with("45-") { "#3B9EFF" } else { "MX Master 3S" },
            osd_sub: if name.starts_with("45-") { "rgb(59, 158, 255) · clique copia · Esc sai" } else { "Conectado" },
            weather: Some(&wx),
            cal: &cal_st,
            lyrics: Some(&ly),
            lyrics_mix: if name.starts_with("12-") { 1.0 } else { 0.0 },
            focus: if name.starts_with("13-") { ui::Focus { left: 17 * 60 + 42, running: true, active: true, ..Default::default() } } else { ui::Focus { left: 25 * 60, running: false, active: false, ..Default::default() } },
            settings_mix: if big { 1.0 } else { 0.0 },
            settings: if name.starts_with("17-") { &set_b } else { &set_a },
            compose: if name.starts_with("18-") { Some(&compose_demo) } else if name.starts_with("42-") { Some(&compose_edit) } else { None },
            launcher: if name.starts_with("29-") { Some(&launch_demo) } else if name.starts_with("46-") { Some(&ask_demo) } else { None },
            phone: name.starts_with("30-").then(|| ui::PhoneView { devices: &phone_demo, my_name: "PC-do-Gustavo", reply: None }),
            claude: (name.starts_with("19-") || name.starts_with("20-")).then_some(ui::ClaudeView { project: "ilhota", text: "Editando main.rs", waiting: false, others: if name.starts_with("20-") { 1 } else { 0 } }),
            claude_mix: if name.starts_with("19-") || name.starts_with("20-") || name.starts_with("21-") || name.starts_with("22-") || name.starts_with("25-") || name.starts_with("27-") { 1.0 } else { 0.0 },
            live: Some(ui::Live { t: 0.45, eq: [0.55, 0.9, 0.35] }),
            transfer: if name.starts_with("21-") {
                Some(ui::TransferView { glyph: ui::G_DOWNLOAD, name: "Baixando relatorio-final.pdf", pct: None, detail: "18 MB · 4,2 MB/s", copy: false, others: 0 })
            } else if name.starts_with("22-") {
                Some(ui::TransferView { glyph: ui::G_COPY, name: "Copiando arquivos", pct: Some(0.62), detail: "62%", copy: true, others: 0 })
            } else if name.starts_with("25-") {
                Some(ui::TransferView { glyph: ui::G_CODE, name: "Ilhota · CI", pct: None, detail: "1:42", copy: false, others: 0 })
            } else if name.starts_with("27-") {
                Some(ui::TransferView { glyph: ui::G_RENDER, name: "Render · video-final.mp4", pct: Some(0.62), detail: "62%", copy: true, others: 2 })
            } else {
                None
            },
            privacy: if name.starts_with("21-") { (false, true) } else if name.starts_with("22-") { (true, true) } else { (false, false) },
            shelf: &shelf_items,
            shelf_hover: name.starts_with("24-"),
            pill_timer: if name.starts_with("26-") { ui::Focus { left: 272, running: true, active: true, ..Default::default() } } else { ui::Focus::default() },
            quick: if name.starts_with("9-") { ui::Quick { timer: Some((true, 272)), timer_min: 5, sw: Some((false, 83)) } } else { ui::Quick { timer: None, timer_min: 5, sw: None } },
            batteries: &bat_demo,
            activities: if name.starts_with("28-") { &act_demo } else { &[] },
            spotify: if name.starts_with("5-") { Some(ui::SpotView { liked: Some(true), next: Some(("Outra música", "Artista")) }) } else { None },
            face: match &name[..3] {
                "31-" => Some(face::Mood::Neutral),
                "32-" => Some(face::Mood::Happy),
                "33-" => Some(face::Mood::Surprised),
                "34-" => Some(face::Mood::Sleepy),
                "44-" => Some(face::Mood::Neutral),
                "48-" => Some(face::Mood::Asleep),
                "49-" | "52-" => Some(face::Mood::Party),
                "54-" | "56-" => Some(face::Mood::Neutral),
                "55-" => Some(face::Mood::Worried),
                _ => None,
            }
            .map(|m| face::View { p: face::Params::of(m), blink: 0.0, look: if m == face::Mood::Neutral { 0.5 } else if name.starts_with("52-") { -0.35 } else { 0.0 }, bob: if name.starts_with("52-") { 0.7 } else { 0.0 }, sky: match &name[..3] { "54-" => face::Sky::Rain, "55-" => face::Sky::Hot, "56-" => face::Sky::Cold, _ => face::Sky::Clear } }),
            discord: name.starts_with("51-").then_some(&discord_demo),
            size_mix: 0.0,
            mixer: &mixer_demo,
            notes: name.starts_with("36-").then(|| ui::NotesView { items: &notes_demo, input: None, now: 0 }),
            badge: if name.starts_with("37-") || name.starts_with("38-") { Some(ui::Badge { glyph: ui::G_MIC, text: "12:34", hot: true }) } else if name.starts_with("39-") { Some(ui::Badge { glyph: ui::G_TODAY_PUB, text: "10 min", hot: false }) } else if name.starts_with("50-") { Some(ui::Badge { glyph: ui::G_BALL, text: "FLA 1×0 PAL", hot: false }) } else { None },
            join: name.starts_with("43-").then_some(0),
            temps: name.starts_with("9-").then_some(ui::Temps { gpu_c: Some(54), gpu_util: Some(0.31), vram: Some((2_470_000_000, 8_589_934_592)) }),
            call: (name.starts_with("37-") || name.starts_with("38-")).then_some(ui::CallView { app: "Teams", secs: 754, mic_muted: false, cam: true }),
            net: (name.starts_with("41-") || name.starts_with("9-")).then_some((1.3 * 1024.0 * 1024.0, 48.0 * 1024.0)),
            swatch: name.starts_with("45-").then_some([0.231, 0.62, 1.0, 1.0]),
            countdown: name.starts_with("47-").then_some("Férias em 16 dias"),
            home: if name.starts_with("57-") { &home_demo } else { &[] },
            quotes: name.starts_with("53-").then_some("US$ 5,70  ▲0,8%
€ 6,18  ▲0,9%
BTC 275,5 mil  ▼7,9%"),
            football: name.starts_with("47-").then_some("FLA 1 × 0 PAL · 67'"),
        };
        let mut frame = frame;
        frame.size_mix = if ui::is_list_tab(cfg, frame.tab) { 1.0 } else { 0.0 };
        {
            let (mw, sw) = ui::fit_widths(&mut sr, cfg, frame.media, false, frame.claude, frame.transfer);
            frame.media_w = if frame.media.is_some() { mw + (sw - mw) * frame.claude_mix } else { sw };
        }
        // fundo de "papel de parede" + sombra + ilha, tudo no mesmo PNG
        sr.begin();
        sr.round_rect(render::Rect::new(0.0, 0.0, w as f32, h as f32), 0.0, [0.55, 0.6, 0.68, 1.0]);
        if cfg.shadow {
            let shape = ui::island_shape(cfg, s, w as f32, p, frame.media_mix, frame.media_w, frame.osd, frame.osd_kind == OsdKind::Notice, frame.lyrics_mix, frame.settings_mix, frame.size_mix);
            sr.shadow(&shape, cfg.shadow_size * s, cfg.shadow_opacity);
        }
        ui::draw(&mut sr, &frame);
        sr.save_png(&format!("{dir}/{name}.png"))?;
    }
    // dock: parada, lupa, capa girando no tema da música, arrastando para fora no tema claro
    {
        let cfg = Config::default();
        let theme = Theme::from(&cfg);
        let m = dock::Metrics::from(&cfg, s);
        // uma "capa" de mentira: gradiente com círculos
        let art: Vec<u8> = {
            let mut ar = Renderer::new(160, 160, 1.0, &cfg.font_family)?;
            ar.begin();
            ar.round_rect(render::Rect::new(0.0, 0.0, 160.0, 160.0), 0.0, [0.86, 0.32, 0.22, 1.0]);
            ar.round_rect(render::Rect::new(0.0, 80.0, 160.0, 80.0), 0.0, [0.98, 0.72, 0.25, 1.0]);
            ar.circle(52.0, 60.0, 30.0, [0.20, 0.12, 0.35, 1.0]);
            ar.round_rect(render::Rect::new(100.0, 20.0, 40.0, 120.0), 8.0, [0.15, 0.55, 0.65, 1.0]);
            let tmp = format!("{dir}/_capa.png");
            ar.save_png(&tmp)?;
            let b = std::fs::read(&tmp).unwrap_or_default();
            let _ = std::fs::remove_file(&tmp);
            b
        };
        let it = |kind: dock::Kind, name: &str, open: usize| {
            let mut v = dock::ViewItem::new(kind, name, None);
            v.open = open;
            v
        };
        let base = || {
            let mut items = vec![
                it(dock::Kind::Start, "", 0),
                it(dock::Kind::Files, "Explorador de arquivos", 0),
                it(dock::Kind::App, "Explorador de Arquivos", 1),
                it(dock::Kind::App, "Google Chrome", 2),
                it(dock::Kind::App, "Visual Studio Code", 1),
                it(dock::Kind::App, "Spotify", 1),
                it(dock::Kind::App, "Downloads", 0),
                it(dock::Kind::Sep, "", 0),
                it(dock::Kind::App, "Discord", 1),
                it(dock::Kind::App, "Steam", 1),
                it(dock::Kind::App, "Notas", 1),
            ];
            items[3].focused = true;
            items[7].badge = 3;
            items[2].badge = 12;
            items[8].progress = Some(Some(0.62));
            items[1].progress = Some(Some(0.3));
            items
        };
        let (w, h) = (1400.0f32, m.window_h() + 20.0 * s);
        for name in ["58-dock", "59-dock-lupa", "60-dock-musica", "61-dock-claro-arrastando", "62-dock-extras", "63-dock-indicadores"] {
            let mut items = base();
            let mut hover = None;
            let mut drag = None;
            let mut player = None;
            let (mut bg, mut fg, mut opacity, mut highlight) = dock::theme_colors("ilha", theme.bg, theme.fg, cfg.dock_opacity, None);
            match name {
                "59-dock-lupa" => hover = Some(3usize),
                "60-dock-musica" => {
                    items[4].cover = Some(0.7);
                    items[5].progress = Some(None);
                    // a última entrando (meio caminho)
                    items[9].appear = 0.5;
                    let col = {
                        let mut tr = Renderer::new(8, 8, 1.0, &cfg.font_family)?;
                        tr.art_color(7, &art)
                    };
                    (bg, fg, opacity, highlight) = dock::theme_colors("musica", theme.bg, theme.fg, cfg.dock_opacity, col);
                }
                "61-dock-claro-arrastando" => {
                    (bg, fg, opacity, highlight) = dock::theme_colors("claro", theme.bg, theme.fg, cfg.dock_opacity, None);
                    drag = Some((5usize, 0.0, 0.0, true));
                }
                "63-dock-indicadores" => {
                    // travado, pesando, câmera+mic, espaçador, timer no relógio e área de trabalho
                    items[2].hung = true;
                    items[3].load = 0.62;
                    items[7].privacy = 3;
                    items.insert(4, it(dock::Kind::Space, "", 0));
                    items.push(it(dock::Kind::Sep, "", 0));
                    let mut c = it(dock::Kind::Clock, "", 0);
                    c.text = "18:24\nfoco".into();
                    c.progress = Some(Some(0.27));
                    items.push(c);
                    items.push(it(dock::Kind::Desktop, "Mostrar a área de trabalho", 0));
                    hover = Some(4usize);
                }
                "62-dock-extras" => {
                    // grupo, disco com mini player, lixeira, bandeja e relógio
                    items[1].minis = vec!["a".into(), "Steam".into(), "Code".into()];
                    items[4].cover = Some(0.7);
                    items.push(it(dock::Kind::Sep, "", 0));
                    items.push(it(dock::Kind::Trash, "Lixeira", 0));
                    items.push(it(dock::Kind::Tray, "Bandeja e atalhos", 0));
                    let mut c = it(dock::Kind::Clock, "", 0);
                    c.text = dock_win::clock_text(18, 42, 4, 4, 12, None);
                    items.push(c);
                    hover = Some(4usize);
                    player = Some((4usize, true, "Blinding Lights"));
                    let col = {
                        let mut tr = Renderer::new(8, 8, 1.0, &cfg.font_family)?;
                        tr.art_color(7, &art)
                    };
                    (bg, fg, opacity, highlight) = dock::theme_colors("musica", theme.bg, theme.fg, cfg.dock_opacity, col);
                }
                _ => {}
            }
            let kinds: Vec<dock::Kind> = items.iter().map(|i| i.kind).collect();
            let mut dr = Renderer::new(w as i32, h as i32, s, &cfg.font_family)?;
            let center = w / 2.0;
            let flat = vec![1.0; kinds.len()];
            let (r0, _) = dock::layout(&kinds, &flat, &m, center, h - m.margin);
            let mx = hover.map(|i| r0[i].x + r0[i].w * 0.62);
            let scales: Vec<f32> = dock::targets(&kinds, &m, center, mx).iter().zip(&items).map(|(t, i)| t * i.appear).collect();
            if let Some(d) = drag.as_mut() {
                // arrastado para cima, fora da dock
                d.1 = r0[5].x + r0[5].w / 2.0 + 30.0 * s;
                d.2 = r0[5].y - m.icon * 1.2;
            }
            let p = dock::Paint { items: &items, scales: &scales, hover, pressed: None, bg, fg, accent: theme.accent, opacity, highlight, labels: true, drop: 0.0, art: Some((7, &art)), drag, file_over: None, phase: 0.3, reflect: true, player };
            dr.begin();
            dr.round_rect(render::Rect::new(0.0, 0.0, w, h), 0.0, [0.55, 0.6, 0.68, 1.0]);
            dock::draw(&mut dr, &m, &p, w, h, center);
            dr.save_png(&format!("{dir}/{name}.png"))?;
        }
    }
    Ok(())
}

/// `ilhota --strip-snapshot <png>`: a faixa de FPS sobre um fundo.
fn strip_snapshot(out: &str) -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let cfg = Config::default();
    let theme = Theme::from(&cfg);
    let mut r = Renderer::new(1100, 60, 1.5, &cfg.font_family)?;
    let st = stats::Snapshot { cpu: 0.41, ram: 0.63, gpu: Some(0.93), ..Default::default() };
    r.begin();
    r.round_rect(render::Rect::new(0.0, 0.0, 1100.0, 60.0), 0.0, [0.25, 0.32, 0.22, 1.0]);
    let frames: Vec<f32> = (0..40).map(|i| if i % 13 == 7 { 19.0 } else { 6.9 + (i % 5) as f32 * 0.3 }).collect();
    let ex = ui::StripExtra { gpu_temp: Some(71), voice: Some(true), low: vec![("HS80".into(), 12)], msg: Some("Build terminou · 2:13".into()), gpu_util: None, vram: Some((6_550_000_000, 12_884_901_888)), low1: Some(58.0), frames };
    ui::draw_strip(&mut r, &cfg, &theme, Some("144 FPS"), &st, &ex);
    r.save_png(out)
}

fn register(class: PCWSTR, proc_: WNDPROC, hinst: HINSTANCE) -> Result<()> {
    unsafe {
        let wc = WNDCLASSW { lpfnWndProc: proc_, hInstance: hinst, lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&wc);
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // a reaberta depois de uma queda é a ilha, não um comando: nada de console
    if args.len() > 1 && args[1] != queda::DEPOIS {
        // comandos (--install, --stats...): mostra as mensagens no console de quem chamou
        unsafe {
            let _ = windows::Win32::System::Console::AttachConsole(windows::Win32::System::Console::ATTACH_PARENT_PROCESS);
        }
    }
    // gancho de quedas o quanto antes; "--depois-da-queda" espera a velha sair e segue
    if queda::comecar(&args) {
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--media-test") {
        return media::debug(args.get(2).map(|s| s.as_str()));
    }
    if args.get(1).map(|s| s.as_str()) == Some("--claude-hook") {
        // chamado pelos hooks do Claude Code: sempre sai com 0 (nunca trava o Claude)
        let (cfg, _) = config::load();
        claude::hook(cfg.api_port);
        std::process::exit(0);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--activity") {
        let (cfg, _) = config::load();
        let r = activity::cli_json(&args[2..]).and_then(|j| api::post(cfg.api_port, "/activity", &j.to_string()));
        if let Err(e) = r {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--run") {
        let (cfg, _) = config::load();
        let port = cfg.api_port;
        let code = activity::run_cli(
            &args[2..],
            |j| api::post(port, "/activity", &j.to_string()),
            |id| {
                api::get_json(port, &format!("/activity/clicks?id={}", http::encode(id)))
                    .ok()
                    .and_then(|j| j["clicks"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()))
                    .unwrap_or_default()
            },
        );
        std::process::exit(code);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--notify") {
        let (cfg, _) = config::load();
        let arg = |i: usize| args.get(i).map(|s| s.as_str()).unwrap_or("");
        if let Err(e) = api::send_cli(cfg.api_port, arg(2), arg(3), arg(4)) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--explorer-test") {
        // abre só o explorador, com mensagens no console (para depurar)
        unsafe {
            windows::Win32::System::Ole::OleInitialize(None)?;
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        explorer::toggle([0.35, 0.78, 0.98, 1.0]);
        let start = Instant::now();
        let mut msg = MSG::default();
        unsafe {
            while start.elapsed().as_secs() < 6 {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let h = FindWindowW(w!("IlhotaExplorer"), None).unwrap_or_default();
            println!("janela: {:?} visível={}", h.0, IsWindowVisible(h).as_bool());
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--strip-snapshot") {
        return strip_snapshot(args.get(2).map(|s| s.as_str()).unwrap_or("faixa.png"));
    }
    if args.get(1).map(|s| s.as_str()) == Some("--fps-test") {
        match fps::Fps::start() {
            Ok(f) => {
                std::thread::sleep(std::time::Duration::from_secs(3));
                let pid: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
                println!("sessão de FPS aberta; FPS do processo {pid}: {:?}", f.fps(pid));
            }
            Err(e) => println!("não abriu a sessão de FPS: {e:?}"),
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--stats") {
        let mut sm = Sampler::default();
        sm.sample();
        std::thread::sleep(std::time::Duration::from_millis(1000));
        let st = sm.sample();
        println!("CPU {:.0}%  RAM {:.0}%  GPU {}", st.cpu * 100.0, st.ram * 100.0, st.gpu.map(|g| format!("{:.0}%", g * 100.0)).unwrap_or_else(|| "sem contador".into()));
        return Ok(());
    }
    if matches!(args.get(1).map(|s| s.as_str()), Some("--install") | Some("--uninstall") | Some("--icon-png")) {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        match args[1].as_str() {
            "--install" => match install::install(!args.iter().any(|a| a == "--no-start")) {
                Ok(log) => println!("{log}\nPronto."),
                Err(e) => {
                    eprintln!("Erro: {e}");
                    std::process::exit(1);
                }
            },
            "--uninstall" => install::tell(&install::uninstall()),
            _ => {
                let out = args.get(2).cloned().unwrap_or_else(|| "ilhota-icone.png".into());
                let _ = icon::save_png(256, std::path::Path::new(&out));
            }
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--explorer-snapshot") {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let out = args.get(2).cloned().unwrap_or_else(|| "explorador.png".into());
        let folder = args.get(3).filter(|s| !s.is_empty() && *s != "-").map(std::path::PathBuf::from);
        // "3" seleciona o 3º e o 5º (mostra seleção múltipla); "3!" só o 3º
        let single = args.get(4).is_some_and(|s| s.ends_with('!'));
        let sel = args.get(4).and_then(|s| s.trim_end_matches('!').parse().ok());
        let grid = args.get(5).is_some_and(|s| s == "grid");
        return explorer::snapshot(&out, folder, sel, single, grid);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--calendar-test") {
        let (cfg, _) = config::load();
        gcal::debug(&cfg.google_client_id, &cfg.google_client_secret);
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--jogos") {
        games::debug();
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--discord") {
        let (cfg, _) = config::load();
        discord::debug(&cfg.discord_client_id, &cfg.discord_client_secret);
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--futebol") {
        let (cfg, _) = config::load();
        let team = args.get(2).cloned().unwrap_or(cfg.football_team);
        football::debug(&team, &cfg.football_leagues);
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--saidas") {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        for o in audio::outputs() {
            println!("{} {}", if o.default { "*" } else { " " }, o.name);
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--fps-debug") {
        fps::debug(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3));
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--weather") {
        weather::debug(args.get(2).map(|s| s.as_str()).unwrap_or("São Paulo"));
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--sys-test") {
        let sys = sys::Sys::start(0, true);
        let secs = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(4);
        std::thread::sleep(std::time::Duration::from_secs(secs));
        let st = sys.state.lock().unwrap();
        for e in &st.events {
            match e {
                sys::Event::Notification(n) => println!("aviso: notificação nova de [{}] {}", n.app, n.title),
                sys::Event::BtConnected(n) => println!("aviso: {n} conectou"),
                sys::Event::BtDisconnected(n) => println!("aviso: {n} desconectou"),
            }
        }
        println!("bluetooth: {:?}  wifi: {:?}", st.bt, st.wifi);
        println!("aparelhos: {:?}", st.bt_devices.iter().map(|(_, n)| n).collect::<Vec<_>>());
        println!("rede: {:?}", st.net);
        println!("acesso às notificações: {}  quantidade: {}", st.notif_access, st.notifs.len());
        for n in st.notifs.iter().take(3) {
            println!("  - [{}] {} ({} caracteres no corpo)", n.app, n.title.chars().take(40).collect::<String>(), n.body.chars().count());
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--volume") {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let a = audio::Audio::new(HWND::default())?;
        match a.get() {
            Some((v, m)) => println!("volume={:.0}% mudo={m}", v * 100.0),
            None => println!("sem dispositivo de áudio"),
        }
        println!("brilho via Windows: {}", audio::brightness_supported());
        if let Some(id) = args.get(2) {
            println!("volume do app {id}: {:?}", a.change_app(id, 0.0));
        }
        return Ok(());
    }
    if args.len() >= 3 && args[1] == "--snapshot" {
        return snapshot(&args[2]);
    }
    // aberta com dois cliques de fora da instalação (ex.: baixada do GitHub)
    if args.len() == 1 && install::offer_install() {
        return Ok(());
    }
    unsafe {
        let _mutex = CreateMutexW(None, true, w!("Local\\Ilhota.Instancia"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // reaberta: a velha pode seguir presa no WerFault (relatório/dump) depois dos 10 s.
            // Espera o mutex dela: quando ela some ele volta "abandonado" e fica com esta.
            let pegou = queda::reaberta() && {
                let r = WaitForSingleObject(_mutex, 60_000);
                r == windows::Win32::Foundation::WAIT_OBJECT_0 || r == windows::Win32::Foundation::WAIT_ABANDONED
            };
            if !pegou {
                if queda::reaberta() {
                    crate::log("QUEDA: a Ilhota velha não saiu; não reabri");
                }
                return Ok(()); // já está rodando
            }
        }
        queda::marcar_ilha();
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // OLE (STA): arrastar e soltar e a área de transferência do explorador precisam
        windows::Win32::System::Ole::OleInitialize(None)?;

        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        register(w!("IlhotaWindow"), Some(wndproc), hinst)?;
        register(w!("IlhotaShadow"), Some(shadow_proc), hinst)?;
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        // a sombra é transparente ao mouse: cliques nela vão para o que está embaixo
        let shadow_hwnd = CreateWindowExW(ex | WS_EX_TRANSPARENT, w!("IlhotaShadow"), w!("Ilhota sombra"), WS_POPUP, 0, 0, 1, 1, None, None, hinst, None)?;
        let hwnd = CreateWindowExW(ex, w!("IlhotaWindow"), w!("Ilhota"), WS_POPUP, 0, 0, 1, 1, None, None, hinst, None)?;
        HWND_MAIN.with(|h| *h.borrow_mut() = hwnd.0 as isize);
        HOOK_HWND.store(hwnd.0 as isize, Ordering::Relaxed);

        let (cfg, err) = config::load();
        if let Some(e) = err {
            eprintln!("config: {e}");
        }
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let r = Renderer::new(1, 1, scale, &cfg.font_family)?;
        let sr = Renderer::new(1, 1, scale, &cfg.font_family)?;
        let media = Media::start(hwnd.0 as isize);
        let sys_handle = sys::Sys::start(hwnd.0 as isize, cfg.modules.notifications);
        let weather_handle = weather::WeatherHandle::start(hwnd.0 as isize, cfg.weather_city.clone());
        let discord_handle = {
            let (id, secret) = discord_keys(&cfg);
            discord::Handle::start(hwnd.0 as isize, &id, &secret)
        };
        let home_handle = home::Handle::start(hwnd.0 as isize, home_settings(&cfg));
        let quotes_handle = quotes::Handle::start(hwnd.0 as isize, cfg.quotes.clone(), cfg.quote_alerts.clone());
        let football_handle = football::Handle::start(hwnd.0 as isize, cfg.football_team.clone(), cfg.football_leagues.clone());
        let cal_handle = gcal::Calendar::start(hwnd.0 as isize, cfg.google_client_id.clone(), cfg.google_client_secret.clone());
        let acts0 = activity::shared();
        let api_queue = cfg.api_enabled.then(|| api::start(hwnd.0 as isize, cfg.api_port, acts0.clone()));
        games::ENABLED.store(cfg.game_downloads, std::sync::atomic::Ordering::Relaxed);
        games::start(hwnd.0 as isize, acts0.clone());
        let fps = cfg.fps;
        let privacy_w = privacy::Privacy::start(hwnd);
        let batteries0 = battery::Batteries::new(hwnd.0 as isize);
        batteries0.refresh(1500);
        let timer_min0 = cfg.timer_minutes.max(1);
        let spotify0 = spotify::Spotify::start(hwnd, cfg.spotify_client_id.clone());
        let github0 = github::GitHub::start(hwnd, github::parse_repos(&cfg.github_repos), cfg.github_token.clone(), cfg.github_status);
        let in_use0 = privacy_w.state.lock().unwrap().clone();
        shelf::ENABLED.store(cfg.shelf, std::sync::atomic::Ordering::Relaxed);
        let cfg_dock = cfg.clone();
        let app = App {
            hwnd,
            shadow_hwnd,
            theme: Theme::from(&cfg),
            cfg,
            r,
            sr,
            media,
            now: None,
            sampler: Sampler::default(),
            open: Tween::new(0.0, true),
            mix: Tween::new(0.0, false),
            audio: audio::Audio::new(hwnd).ok(),
            osd: Tween::new(0.0, false),
            osd_kind: OsdKind::Volume,
            osd_value: 0.0,
            osd_muted: false,
            osd_glyph: ui::G_BELL,
            osd_title: String::new(),
            osd_sub: String::new(),
            kb_hook: HHOOK::default(),
            sys: sys_handle,
            sys_state: sys::State::default(),
            tab: Tab::Media,
            tab_hint: None,
            notif_scroll: 0,
            weather: weather_handle,
            weather_now: None,
            lyr: lyrics::LyricsHandle::start(hwnd.0 as isize),
            lyrics_now: None,
            lyrics_mix: Tween::new(0.0, false),
            claude_mix: Tween::new(0.0, false),
            claude_sess: Vec::new(),
            claude_turn: false,
            fit_w: Tween::new(0.0, false),
            music_w: 0.0,
            privacy: privacy_w,
            in_use: in_use0,
            shelf_items: shelf::load(),
            shelf_hover: false,
            shelf_press: None,
            shelf_drag: None,
            transfer_w: transfer::Watch::start(hwnd),
            transfers: Vec::new(),
            batteries: batteries0,
            bat_list: Vec::new(),
            bat_connect: Vec::new(),
            bat_minutes: 0,
            timer_end: None,
            timer_paused: None,
            timer_min: timer_min0,
            sw_start: None,
            sw_acc: std::time::Duration::ZERO,
            spotify: spotify0,
            spot: spotify::State::default(),
            github: github0,
            gh_running: Vec::new(),
            acts: acts0,
            act_list: Vec::new(),
            live_on: false,
            live_last: Instant::now(),
            frames: frames::Frames::new(hwnd, fps),
            live_start: Instant::now(),
            eq: [0.0; 3],
            skip_shadow: false,
            cal: cal_handle,
            cal_state: gcal::CalState::default(),
            reminded: Default::default(),
            event_reminders: load_event_reminders(),
            api_q: api_queue,
            focus_total: 0,
            focus_end: None,
            focus_paused: None,
            focus_break: false,
            focus_done: 0,
            set_view: settings::View::default(),
            set_mix: Tween::new(0.0, false),
            size_mix: Tween::new(0.0, true),
            set_big: false,
            dragging: None,
            mv: None,
            claude_notice: false,
            football: football_handle,
            discord: discord_handle,
            discord_st: discord::State::default(),
            football_now: None,
            quotes: quotes_handle,
            quotes_now: Vec::new(),
            home: home_handle,
            home_now: Vec::new(),
            ocr_pending: false,
            ocr_result: Default::default(),
            ask_result: Default::default(),
            picker: None,
            swatch: None,
            layout_pass: None,
            water_at: None,
            eyes_at: None,
            video: false,
            nvml: None,
            nvml_tried: false,
            temps: None,
            temp_alert_at: None,
            born: Instant::now(),
            learn: launcher::Learn { usage: launcher::Usage::load(&config::dir().join("lancador.json")), ..Default::default() },
            notice_open: None,
            notice_app: None,
            pending_save: Vec::new(),
            compose: None,
            launcher: None,
            indexer: launcher_sys::Indexer::default(),
            launcher_key_text: String::new(),
            clips: Vec::new(),
            phone: None,
            phone_devs: Vec::new(),
            phone_name: String::new(),
            phone_reply: None,
            mixer_keys: Vec::new(),
            mixer_rows: Vec::new(),
            notes: notes::Store::load(),
            note_edit: None,
            active_since: None,
            rain_alerted: None,
            net: netspeed::Meter::default(),
            call: None,
            mic_muted: false,
            ac_online: None,
            capture_pending: None,
            capture_tries: 0,
            outside_ticks: 0,
            online: Default::default(),
            updater: None,
            update_notice: None,
            hotkey_text: String::new(),
            autostart: true,
            game: None,
            marquee_start: None,
            marquee_len: 0.0,
            tracking: false,
            hovering: false,
            face: face::Face::new(Instant::now()),
            groove: face::Groove::default(),
            hovered: None,
            hits: Vec::new(),
            win_x: 0,
            win_y: 0,
            hidden: false,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
        };
        APP.with(|a| *a.borrow_mut() = Some(app));
        dock_win::configure(hwnd, &cfg_dock);
        with_app(|a| {
            a.layout();
            explorer::set_defaults(a.cfg.own_explorer, a.theme.accent);
            a.update_hook();
            a.hotkey_text = hotkeys_key(&a.cfg);
            a.update_phone();
            SetTimer(a.hwnd, T_FACE, 1000, None);
            if update::is_installed_copy() {
                let h = a.hwnd.0 as isize;
                a.updater = Some(update::start(a.cfg.auto_update, move || {
                    let _ = PostMessageW(HWND(h as _), WM_UPDATE, WPARAM(0), LPARAM(0));
                }));
            }
            if a.cfg.launcher_clipboard {
                let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(a.hwnd);
            }
            a.update_hotkey();
            a.power_changed();
            a.update_call();
            a.update_app_accent();
            install::set_autostart(a.cfg.start_with_windows);
            a.paint();
            a.schedule_minute();
            a.check_fullscreen();
            if a.cfg.osd_brightness {
                audio::watch_brightness(a.hwnd);
            }
        });
        if !with_app(|a| a.hidden).unwrap_or(false) {
            show_windows(hwnd, shadow_hwnd);
        }
        if queda::reaberta() {
            with_app(|a| {
                let tab = a.tab;
                a.show_notice(ui::G_BELL, "A Ilhota fechou por um erro e foi reaberta".into(), "Detalhes em ilhota.log".into(), tab);
            });
        }

        tray::add(hwnd);
        watch_config(hwnd);
        let _hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        let _hook_show = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        let _ = windows::Win32::System::Ole::RegisterDragDrop(hwnd, &shelf::Target::new(hwnd));
        // download que já estava rodando quando a ilha abriu
        let _ = PostMessageW(hwnd, transfer::WM_TRANSFER, WPARAM(0), LPARAM(0));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        queda::saindo();
        APP.with(|a| a.borrow_mut().take());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::reminder_times;

    #[test]
    fn session_and_morning_texts() {
        use super::{morning_text, session_text};
        assert_eq!(session_text("Timberborn", 90, Some(140.0), Some(58.0)), None);
        assert_eq!(session_text("Timberborn", 83 * 60, Some(141.6), Some(57.8)), Some(("Timberborn: 1 h 23 min".into(), "Média 142 FPS · 1% low 58".into())));
        assert_eq!(session_text("", 12 * 60, None, None), Some(("Sessão de jogo: 12 min".into(), "Bom jogo!".into())));
        let ev = |title: &str, time: &str, start: i64, day: &str| crate::gcal::Event { id: title.into(), title: title.into(), time: time.into(), day: day.into(), start, end: start + 1800, meet: false, link: String::new() };
        let now = 1_000_000;
        let events = vec![ev("Daily", "09:00", now - 600, ""), ev("Cliente GOInternet", "10:00", now + 3600, ""), ev("Dentista", "09:00", now + 90_000, "amanhã")];
        let wx = crate::weather::Weather { place: "X".into(), temp: 26.6, code: 0, is_day: true, max: 30.0, min: 20.0, rain_in: None };
        let (t, sub) = morning_text(8, &events, Some(&wx), 2, now);
        assert_eq!(t, "Bom dia");
        assert!(sub.starts_with("2 eventos · 10:00 Cliente GOInternet · 27° "), "{sub}");
        assert!(sub.ends_with(" · 2 tarefas"), "{sub}");
        assert_eq!(morning_text(14, &[], None, 0, now), ("Boa tarde".into(), "Agenda livre hoje".into()));
    }

    #[test]
    fn hotkeys() {
        use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_SHIFT};
        assert_eq!(super::parse_hotkey("Alt+X"), Some((MOD_ALT, b'X' as u16)));
        assert_eq!(super::parse_hotkey("ctrl + shift + e"), Some((MOD_CONTROL | MOD_SHIFT, b'E' as u16)));
        assert_eq!(super::parse_hotkey("Alt+F4").map(|(_, k)| k), Some(0x73));
        assert_eq!(super::parse_hotkey("X"), None);
        assert_eq!(super::parse_hotkey(""), None);
    }

    #[test]
    fn reminders_every_five() {
        let start = 10_000;
        let t = reminder_times(start, 30, 5);
        let mins: Vec<i64> = t.iter().map(|x| (start - x) / 60).collect();
        assert_eq!(mins, vec![30, 25, 20, 15, 10, 5, 0]);
        assert_eq!(reminder_times(start, 10, 0), vec![start - 600]);
        assert!(reminder_times(start, 0, 5).is_empty());
    }
}
