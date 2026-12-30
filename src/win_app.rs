use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::Instant;

#[cfg(windows)]
use windows::core::{w, Result, HSTRING, PCWSTR};
#[cfg(windows)]
use windows::Win32::Foundation::*;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_LAST_WRITE};
#[cfg(windows)]
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
#[cfg(windows)]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(windows)]
use windows::Win32::System::SystemInformation::GetLocalTime;
#[cfg(windows)]
use windows::Win32::System::Threading::{CreateMutexW, WaitForSingleObject, INFINITE};
#[cfg(windows)]
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
#[cfg(windows)]
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP};
#[cfg(windows)]
use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::*;

#[cfg(target_os = "linux")]
use linux::ponte::{self as windows, Win32::Foundation::*, *};

use config::Config;
use media::{Cmd, Media, NowPlaying};
use render::Renderer;
use stats::Sampler;
use ui::{Action, OsdKind, Tab, Theme};

// Partes do app em src/win_app/ (este arquivo entra no main.rs por include!, por isso o #[path]).
#[path = "win_app/vivo.rs"]
mod vivo;
#[path = "win_app/foco.rs"]
mod foco;
#[path = "win_app/musica.rs"]
mod musica;
#[path = "win_app/agenda.rs"]
mod agenda;
#[path = "win_app/ajustes.rs"]
mod ajustes;
#[path = "win_app/servicos.rs"]
mod servicos;
#[path = "win_app/lancador.rs"]
mod lancador;
#[path = "win_app/prateleira.rs"]
mod prateleira;
#[path = "win_app/ssh.rs"]
mod ssh;
#[path = "win_app/avisos.rs"]
mod avisos;
#[path = "win_app/jogo.rs"]
mod jogo;
#[path = "win_app/ponteiro.rs"]
mod ponteiro;
#[path = "win_app/janela.rs"]
mod janela;
#[path = "win_app/retrato.rs"]
mod retrato;
#[path = "win_app/inicio.rs"]
mod inicio;

#[cfg(windows)]
use inicio::main;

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
/// Chegou algo da prévia do lançador (`launcher_painel::Leitor`).
const WM_LAUNCH_PREVIA: u32 = WM_APP + 91;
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
const T_NET: usize = 25; // queda de internet: confirma depois de 5 s se continua fora
const T_OBS: usize = 26; // 1 s enquanto ao vivo (tempo no selo da ilha fechada)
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
    #[cfg(windows)]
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
    #[cfg(windows)]
    kb_hook: HHOOK,
    // Bluetooth, rede, notificações
    sys: sys::Sys,
    sys_state: sys::State,
    /// Queda/volta da internet (aviso com debounce).
    net_est: avisos::NetEst,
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
    /// T_CLAUDE armado: o rodízio não é rearmado a cada atualização (senão nunca dispara).
    claude_timer: bool,
    /// Largura da ilha fechada (segue o texto, animada) e a que cabe a música.
    fit_w: Tween,
    music_w: f32,
    privacy: privacy::Privacy,
    in_use: privacy::InUse,
    shelf_items: Vec<std::path::PathBuf>,
    shelf_hover: bool,
    /// Aba SSH: conexões (mais usadas primeiro) e quando foram lidas do disco.
    ssh_lista: Vec<crate::conexoes::Conexao>,
    ssh_em: std::time::Instant,
    /// Ids na ordem em que a aba SSH foi desenhada pela última vez.
    ssh_ids: Vec<String>,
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
    /// Janela com espaço para o painel do lançador dos dois lados (a ilha segue no meio).
    set_lat: bool,
    dragging: Option<u16>,
    /// Data de gravação do config.toml vista pelo vigia (o resto da pasta não recarrega a config).
    cfg_mtime: Option<std::time::SystemTime>,
    /// Ticks com a aba Controles aberta (o mixer é enumerado a cada 3 s, não a cada segundo).
    mixer_ticks: u8,
    /// Arraste do slider: quando foi a última aplicação e o valor que ficou para o solte.
    drag_at: Option<Instant>,
    drag_x: Option<f32>,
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
    nvml: Option<gputemp::Gpu>,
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
    /// Cartão do tour de boas-vindas aberto (índice).
    tour: Option<usize>,
    /// Lançador aberto (Alt+Espaço).
    launcher: Option<launcher::State>,
    indexer: launcher_sys::Indexer,
    leitor: launcher_painel::Leitor,
    /// Atalho do lançador que conseguiu registrar.
    launcher_key_text: String,
    /// Últimos textos copiados (só na memória).
    clips: Vec<String>,
    /// Celular (KDE Connect): serviço, cópia do estado e resposta sendo escrita.
    phone: Option<phone::Phone>,
    /// Conexão com o OBS (modo live seguro); `None` = módulo desligado.
    obs: Option<obs::Handle>,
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
    weather_peeked: Option<Instant>,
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
    /// Confete rolando desde quando (some sozinho depois de `confete::DURACAO`).
    confete: Option<Instant>,
    /// Festa do aviso que está sendo mostrado agora (só durante `show_festa`).
    festa: Option<avisos::Festa>,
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

#[cfg(windows)]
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
        let (w, h) = window_size(&self.cfg, s, self.set_big);
        #[cfg(target_os = "linux")]
        let (w, h) = self.r.mede(w, h); // os pixels são da janela, que muda junto
        let m = Self::primary_rect();
        let center = m.left + ((m.right - m.left) as f32 * self.cfg.position_x.clamp(0.0, 1.0)) as i32;
        // o espaço do painel cresce igual dos dois lados (pode passar da tela): a ilha não anda
        let extra = if self.set_lat { (launcher_painel::EXTRA * s).round() as i32 } else { 0 };
        self.win_x = (center - w / 2).clamp(m.left, (m.right - w).max(m.left)) - extra;
        self.win_y = m.top;
        let w = w + extra * 2;
        #[cfg(target_os = "linux")]
        self.r.mede(w, h);
        #[cfg(windows)]
        {
            self.sr.set_scale(s);
            let _ = self.r.resize(w, h);
            let _ = self.sr.resize(w, h);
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

    /// No Linux só marca: o desenho sai uma vez por quadro do monitor (`linux/ilha.rs`).
    #[cfg(target_os = "linux")]
    fn paint(&mut self) {
        linux::ilha::pintar();
    }

    #[cfg(windows)]
    fn paint(&mut self) {
        self.pinta_agora();
    }

    fn pinta_agora(&mut self) {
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
                ping: g.ping.as_ref().and_then(|p| p.medida()),
            };
            self.r.begin();
            ui::draw_strip(&mut self.r, &self.cfg, &self.theme, label.as_deref(), &st, &ex);
            #[cfg(windows)]
            {
                let (gx, gy) = self.strip_origin();
                let _ = self.r.present(self.hwnd, gx, gy);
                self.sr.begin();
                let _ = self.sr.present(self.shadow_hwnd, gx, gy);
            }
            self.hits.clear();
            return;
        }
        let now = self.now.clone();
        let stats = self.sampler.current;
        let now_ft = platform::filetime_now();
        let peek_only = self.cfg.auto_hide && !self.hovering && self.open.value <= 0.001 && !self.open.active && self.osd.value <= 0.001 && !self.osd.active;
        // modo seguro: o projeto e o trecho do comando/resposta do Claude não vão para a ilha ("Trabalhando")
        let seguro = obs::seguro();
        let claude_view = self.claude_top().map(|(c, others)| {
            if seguro { (String::new(), String::new(), c.waiting, others) } else { (c.project.clone(), c.text.clone(), c.waiting, others) }
        });
        let n_act = self.transfers.len() + self.gh_running.len() + self.act_list.len();
        let live_act = self.act_list.first().filter(|_| self.transfers.is_empty());
        let transfer_view = match (self.transfers.first(), self.gh_running.first()) {
            (None, _) if live_act.is_some() => {
                let a = live_act.unwrap();
                let detail = match a.progress {
                    Some(p) => format!("{:.0}%", p * 100.0),
                    None => ui::mmss(a.started.elapsed().as_secs() as f64),
                };
                let glyph = if a.icon.is_empty() { ui::G_ACTIVITY } else { ui::glyph_for(&a.icon) };
                Some((glyph, a.title.clone(), a.progress, detail, n_act - 1))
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
                Some((if t.copy { ui::G_COPY } else { ui::G_DOWNLOAD }, name, t.pct, detail, n_act - 1))
            }
            (None, Some(g)) => {
                let secs = g.started.elapsed().as_secs() as u32;
                Some((ui::G_CODE, format!("{} · {}", g.repo, g.name), None, ui::mmss(secs as f64), n_act - 1))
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
        let ssh_view = self.ssh_view();
        {
            let cv = claude_view.as_ref().map(|(p, t, w, o)| ui::ClaudeView { project: p, text: t, waiting: *w, others: *o });
            let tv = transfer_view.as_ref().map(|(gl, n, p, d, o)| ui::TransferView { glyph: *gl, name: n, pct: *p, detail: d, others: *o });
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
            let target = ui::size_target(&self.cfg, self.tab, self.weather_now.as_ref());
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
        // baterias da ilha: a lista do PC só é copiada quando há celular com bateria para somar
        let mut phone_bats = Vec::new();
        for d in self.phone_devs.iter().filter(|d| d.connected && d.paired) {
            if let Some((p, _)) = d.battery {
                phone_bats.push(battery::Dev { name: d.name.clone(), pct: p.clamp(0, 100) as u8, kind: battery::Kind::Other });
            }
        }
        let bats: std::borrow::Cow<[battery::Dev]> = if phone_bats.is_empty() { std::borrow::Cow::Borrowed(&self.bat_list) } else { std::borrow::Cow::Owned(self.bat_list.iter().cloned().chain(phone_bats).collect()) };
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
        #[cfg(target_os = "linux")]
        let bateria = if self.tab == Tab::Battery { crate::linux::energia::ultimo() } else { None };
        #[cfg(windows)]
        let bateria: Option<std::sync::Arc<crate::bateria::Dados>> = None;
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
            tour: self.tour,
            launcher: self.launcher.as_ref(),
            discord: self.cfg.discord.then_some(&self.discord_st),
            phone: self.cfg.phone.then(|| ui::PhoneView { devices: &self.phone_devs, my_name: &self.phone_name, reply: self.phone_reply.as_ref().map(|(_, _, i, t, c)| (*i, t.as_str(), *c)) }),
            claude: claude_view.as_ref().map(|(p, t, w, o)| ui::ClaudeView { project: p, text: t, waiting: *w, others: *o }),
            claude_mix: if face_only { 0.0 } else { self.claude_mix.value },
            live: self.live_on.then(|| ui::Live { t: self.live_start.elapsed().as_secs_f32(), eq: self.eq }),
            transfer: transfer_view.as_ref().map(|(gl, n, p, d, o)| ui::TransferView { glyph: *gl, name: n, pct: *p, detail: d, others: *o }),
            #[cfg(windows)]
            remoto: crate::remoto::anfitriao::ilha::vendo().is_some(),
            #[cfg(target_os = "linux")]
            remoto: false,
            privacy: (self.cfg.privacy_dots && !self.in_use.cam.is_empty(), self.cfg.privacy_dots && !self.in_use.mic.is_empty()),
            shelf: &shelf_view,
            ssh: &ssh_view,
            shelf_hover: self.shelf_hover,
            pill_timer,
            quick,
            batteries: &bats,
            bateria: bateria.as_deref(),
            activities: &self.act_list,
            spotify: spot_on.then(|| ui::SpotView { liked: self.spot.liked, next: spot_next.as_ref().map(|(a, b)| (a.as_str(), b.as_str())) }),
            face: face_view,
            confetti: self.confete.map(|t| t.elapsed().as_secs_f32()),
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
        // no Windows a sombra é outra janela, que ignora o mouse; no Linux sai no mesmo quadro
        let sombra = (self.cfg.shadow && !peek_only).then(|| {
            let (s, w) = (self.r.scale, self.r.width as f32);
            let notice = self.osd_kind == OsdKind::Notice;
            let shape = if face_only {
                ui::island_shape(cfg_view, s, w, self.open.value, 0.0, self.fit_w.value, self.osd.value, notice, 0.0, self.set_mix.value, self.size_mix.value)
            } else {
                ui::island_shape(&self.cfg, s, w, self.open.value, self.mix.value.max(self.claude_mix.value), self.fit_w.value, self.osd.value, notice, self.lyrics_mix.value, self.set_mix.value, self.size_mix.value)
            };
            let k = 0.6 + 0.4 * self.open.value.clamp(0.0, 1.0);
            let painel = self.launcher.as_ref().and_then(|l| l.painel_lado()).map(|lado| launcher_painel::forma(&shape, lado, s));
            (shape, self.cfg.shadow_size * s * k, self.cfg.shadow_opacity, painel)
        });
        self.r.begin();
        #[cfg(target_os = "linux")]
        if let Some((shape, tam, op, painel)) = &sombra {
            self.r.shadow(shape, *tam, *op);
            if let Some(p) = painel {
                self.r.shadow(p, *tam, *op * ((self.set_mix.value - 0.5) / 0.5).clamp(0.0, 1.0));
            }
        }
        self.hits = ui::draw(&mut self.r, &frame);
        #[cfg(windows)]
        {
            if let Err(e) = self.r.present(self.hwnd, self.win_x, self.win_y) {
                eprintln!("present: {e:?}");
            }
            if self.skip_shadow {
                self.update_live();
                return;
            }
            self.sr.begin();
            if let Some((shape, tam, op, painel)) = &sombra {
                self.sr.shadow(shape, *tam, *op);
                if let Some(p) = painel {
                    self.sr.shadow(p, *tam, *op * ((self.set_mix.value - 0.5) / 0.5).clamp(0.0, 1.0));
                }
            }
            let _ = self.sr.present(self.shadow_hwnd, self.win_x, self.win_y);
        }
        self.schedule_lyric();
        self.update_live();
    }
}

#[cfg(windows)]
fn show_windows(main: HWND, shadow: HWND) {
    unsafe {
        let _ = ShowWindow(shadow, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(main, SW_SHOWNOACTIVATE);
        let f = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        let _ = SetWindowPos(main, HWND_TOPMOST, 0, 0, 0, 0, f);
        let _ = SetWindowPos(shadow, main, 0, 0, 0, 0, f); // sombra logo abaixo da ilha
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

#[cfg(windows)]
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

fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| match a.try_borrow_mut() {
        Ok(mut g) => g.as_mut().map(f),
        Err(_) => None, // reentrância (mensagem enviada durante outra): ignora
    })
}

struct Game {
    pid: u32,
    fps: Option<fps::Fps>,
    err: Option<fps::Error>,
    nvml: Option<gputemp::Gpu>,
    gpu_temp: Option<u32>,
    gpu_util: Option<f32>,
    vram: Option<(u64, u64)>,
    /// Mede o ping do servidor enquanto o modo jogo existe.
    ping: Option<ping::Ping>,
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

/// Os dois atalhos juntos (para saber se mudou algum).
fn hotkeys_key(cfg: &Config) -> String {
    format!("{}|{}|{}|{}|{}", cfg.explorer_hotkey, cfg.launcher_hotkey, cfg.ocr_hotkey, cfg.color_hotkey, cfg.audio_out_hotkey)
}

#[cfg(windows)]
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
            let (y, mo, d, min) = gcal::unix_to_local(m.start);
            let (ya, moa, hoje, _) = gcal::unix_to_local(gcal::now_unix());
            // o jogo pode ter começado na última hora (ontem, depois da meia-noite): não é "Amanhã"
            let day = if (y, mo, d) == (ya, moa, hoje) {
                "Hoje"
            } else if m.start > gcal::now_unix() {
                "Amanhã"
            } else {
                "Ontem"
            };
            format!("{day} {:02}:{:02} · {} × {}", min / 60, min % 60, m.home_abbr, m.away_abbr)
        }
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

#[cfg(windows)]
/// Coloca texto na área de transferência (link do Meet). Falso se não deu (outro app a está segurando).
fn set_clipboard(text: &str) -> bool {
    use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let mut ok = false;
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            if p.is_null() {
                let _ = GlobalFree(h);
            } else {
                std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
                let _ = GlobalUnlock(h);
                // depois de aceito o sistema é dono do bloco; se recusar, ainda é nosso para liberar
                ok = SetClipboardData(13 /* CF_UNICODETEXT */, HANDLE(h.0)).is_ok();
                if !ok {
                    let _ = GlobalFree(h);
                }
            }
        }
        let _ = CloseClipboard();
        ok
    }
}

#[cfg(windows)]
fn clipboard_text() -> Option<String> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    unsafe {
        OpenClipboard(None).ok()?;
        let out = (|| {
            let h = GetClipboardData(13 /* CF_UNICODETEXT */).ok()?;
            let g = windows::Win32::Foundation::HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() {
                return None;
            }
            // limita pelo tamanho real do bloco, não por um corte fixo
            let max = GlobalSize(g) / 2;
            let mut n = 0;
            while n < max && *p.add(n) != 0 {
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

/// Abre um link ou caminho pelo lançador: ShellExecute numa thread própria, sem travar a ilha.
fn open_uri(uri: &str) {
    crate::launcher_sys::open(uri);
}

fn open(path: &std::path::Path) {
    crate::launcher_sys::open(&path.display().to_string());
}

#[cfg(test)]
mod tests {
    use super::agenda::reminder_times;

    #[test]
    fn session_and_morning_texts() {
        use super::{avisos::morning_text, jogo::session_text};
        assert_eq!(session_text("Timberborn", 90, Some(140.0), Some(58.0)), None);
        assert_eq!(session_text("Timberborn", 83 * 60, Some(141.6), Some(57.8)), Some(("Timberborn: 1 h 23 min".into(), "Média 142 FPS · 1% low 58".into())));
        assert_eq!(session_text("", 12 * 60, None, None), Some(("Sessão de jogo: 12 min".into(), "Bom jogo!".into())));
        let ev = |title: &str, time: &str, start: i64, day: &str| crate::gcal::Event { id: title.into(), title: title.into(), time: time.into(), day: day.into(), start, end: start + 1800, meet: false, link: String::new() };
        let now = 1_000_000;
        let events = vec![ev("Daily", "09:00", now - 600, ""), ev("Cliente GOInternet", "10:00", now + 3600, ""), ev("Dentista", "09:00", now + 90_000, "amanhã")];
        let wx = crate::weather::Weather { place: "X".into(), temp: 26.6, code: 0, is_day: true, max: 30.0, min: 20.0, rain_in: None, ..Default::default() };
        let (t, sub) = morning_text(8, &events, Some(&wx), 2, now);
        assert_eq!(t, "Bom dia");
        assert!(sub.starts_with("2 eventos · 10:00 Cliente GOInternet · 27° "), "{sub}");
        assert!(sub.ends_with(" · 2 tarefas"), "{sub}");
        assert_eq!(morning_text(14, &[], None, 0, now), ("Boa tarde".into(), "Agenda livre hoje".into()));
    }

    #[test]
    fn hotkeys() {
        use super::{MOD_ALT, MOD_CONTROL, MOD_SHIFT};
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
