//! App do Linux (KDE Plasma / Wayland).
//!
//! A ilha é uma superfície `layer-shell` presa no topo da tela, desenhada com
//! o mesmo `ui::draw` do Windows (via tiny-skia) num buffer de memória
//! compartilhada. O laço é o calloop: eventos do Wayland, avisos das threads
//! (`platform::post` → ping) e um prazo calculado para animações e timers.

mod install;
pub mod clip;
pub mod janelas;
pub mod menu;
pub mod pergunta;
pub mod plasma;
pub mod programas;
pub mod segredos;
pub mod terminal;
pub mod mpris;
mod snapshot;
mod stats;
pub use stats::battery as bateria;

use crate::config::{self, Config};
use crate::face;
use crate::lyrics;
use crate::media::{Cmd, NowPlaying};
use crate::render::Renderer;
use crate::ui::{self, Action, OsdKind, Tab, Theme};
use crate::weather;
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{self, EventLoop},
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        pointer::{PointerEvent, PointerEventKind, PointerHandler},
        Capability, SeatHandler, SeatState,
    },
    shell::{
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
        xdg::{
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
            XdgShell,
        },
        WaylandSurface,
    },
    shm::{slot::SlotPool, Shm, ShmHandler},
};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};
use wayland_client::{
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
    Connection, QueueHandle,
};

const BTN_LEFT: u32 = 0x110;
const WM_UPDATE: u32 = crate::platform::WM_APP + 40;
const FRAME: Duration = Duration::from_millis(16);

/// Valor animado de `from` para `to` (igual ao do Windows).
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

fn ease_out_back(t: f32) -> f32 {
    let c1 = 1.2;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t).powi(3)
}

fn clock() -> (u16, u16, u16, u16, u16) {
    let t = crate::platform::local_time();
    (t.wHour, t.wMinute, t.wDay, t.wMonth, t.wDayOfWeek)
}

/// Tamanho lógico da superfície: cabe a ilha aberta (com folga para a mola) e a sombra.
fn window_size(cfg: &Config) -> (u32, u32) {
    let over = 1.08;
    let pad = if cfg.shadow { cfg.shadow_size * 1.3 } else { 0.0 } + cfg.notch_ear_radius + 4.0;
    let (ow, oh) = ui::max_open_size(cfg);
    let wl = ow.max(cfg.collapsed_media_width).max(cfg.collapsed_width).max(cfg.collapsed_lyrics_width).max(cfg.notice_width).max(if cfg.fit_text { cfg.collapsed_max_width } else { 0.0 });
    let hl = oh.max(cfg.collapsed_height);
    let w = wl * over + pad * 2.0;
    let top = if cfg.mode == config::Mode::Island { cfg.offset_y } else { 0.0 };
    let h = hl * over + top + pad;
    (w.ceil() as u32, h.ceil() as u32)
}

/// O que ainda não existe no Linux fica desligado (abas e blocos somem sozinhos).
fn linux_defaults(cfg: &mut Config) {
    cfg.modules.bluetooth = false;
    cfg.modules.network = false;
    cfg.modules.notifications = false;
    cfg.modules.focus = false;
    cfg.shelf = false;
    cfg.phone = false;
    cfg.notes = false; // precisa de teclado (ainda não no Linux)
}

fn load_config() -> Config {
    let (mut cfg, err) = config::load();
    if let Some(e) = err {
        crate::log(&format!("config: {e}"));
    }
    linux_defaults(&mut cfg);
    cfg
}

fn config_mtime() -> Option<SystemTime> {
    std::fs::metadata(config::path()).and_then(|m| m.modified()).ok()
}

/// A superfície: `layer-shell` de verdade, ou uma janela comum (`--window`, para testar
/// em compositores sem layer-shell, como o WSLg).
enum Surf {
    Layer(LayerSurface),
    Window(Window),
}

impl Surf {
    fn wl_surface(&self) -> &wl_surface::WlSurface {
        match self {
            Surf::Layer(l) => l.wl_surface(),
            Surf::Window(w) => w.wl_surface(),
        }
    }
    fn commit(&self) {
        match self {
            Surf::Layer(l) => l.commit(),
            Surf::Window(w) => w.commit(),
        }
    }
    fn set_size(&self, w: u32, h: u32) {
        match self {
            Surf::Layer(l) => l.set_size(w, h),
            Surf::Window(win) => {
                win.set_min_size(Some((w, h)));
                win.set_max_size(Some((w, h)));
            }
        }
    }
}

struct App {
    registry: RegistryState,
    seat: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    shm: Shm,
    pool: SlotPool,
    layer: Surf,
    pointer: Option<wl_pointer::WlPointer>,
    configured: bool,
    exit: bool,
    /// Escala inteira da tela (buffer = tamanho lógico × escala).
    sf: i32,
    /// Tamanho lógico.
    w: u32,
    h: u32,

    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    theme: Theme,
    r: Renderer,
    hits: Vec<(crate::render::Rect, Action)>,
    hovered: Option<Action>,
    hovering: bool,
    pointer_at: (f32, f32),
    hover_at: Option<Instant>,
    leave_at: Option<Instant>,
    tab: Tab,
    dirty: bool,
    /// Última região de entrada enviada ao compositor (só recria quando muda).
    regiao: Option<(i32, i32, i32, i32)>,

    open: Tween,
    mix: Tween,
    fit_w: Tween,
    osd: Tween,
    size_mix: Tween,

    media: mpris::Media,
    now: Option<NowPlaying>,
    sampler: stats::Sampler,
    sys_state: crate::sys::State,
    cal_state: crate::gcal::CalState,
    set_view: crate::settings::View,
    weather: weather::WeatherHandle,
    weather_now: Option<weather::Weather>,
    lyr: lyrics::LyricsHandle,
    updater: Option<crate::update::Updater>,
    lyrics_now: Option<lyrics::Lyrics>,

    face: face::Face,
    face_at: Instant,
    live_start: Instant,
    last_tick: Instant,
    last_minute: u16,
    paints: u32,
    /// Quadro entregue esperando o compositor mostrar (desde quando).
    frame_pending: Option<Instant>,
}

impl App {
    fn animating(&self) -> bool {
        self.open.active || self.mix.active || self.fit_w.active || self.osd.active || self.size_mix.active
    }

    fn playing(&self) -> bool {
        self.now.as_ref().is_some_and(|m| m.playing && ui::has_media(&self.cfg, Some(m)))
    }

    fn face_visible(&self) -> bool {
        self.cfg.face && self.open.value <= 0.05 && self.osd.value <= 0.5 && !self.playing()
    }

    /// Precisa de quadro a quadro? (equalizador tocando ou rostinho piscando)
    fn live_wanted(&self) -> bool {
        if !self.cfg.animations || self.open.value > 0.05 || self.osd.value > 0.5 {
            return false;
        }
        (self.mix.value > 0.5 && self.playing()) || (self.face_visible() && self.face.animating(Instant::now()))
    }

    fn animate_to(&mut self, target: f32) {
        self.open.go(target);
        if target > 0.5 {
            self.sampler.sample();
        }
        self.dirty = true;
    }

    /// Quanto o laço pode dormir antes do próximo trabalho.
    fn next_timeout(&self) -> Duration {
        let now = Instant::now();
        if self.animating() || self.live_wanted() {
            return FRAME;
        }
        let mut wait = Duration::from_secs(1).saturating_sub(now.duration_since(self.last_tick));
        for d in [self.hover_at, self.leave_at].into_iter().flatten() {
            wait = wait.min(d.saturating_duration_since(now));
        }
        if self.face_visible() {
            wait = wait.min(self.face_at.saturating_duration_since(now));
        }
        wait.max(Duration::from_millis(1))
    }

    /// Roda depois de cada volta do laço: timers vencidos, animação e desenho.
    fn update(&mut self, qh: &QueueHandle<Self>) {
        let now = Instant::now();
        if self.hover_at.is_some_and(|t| now >= t) {
            self.hover_at = None;
            self.animate_to(1.0);
        }
        if self.leave_at.is_some_and(|t| now >= t) {
            self.leave_at = None;
            self.animate_to(0.0);
        }
        if now.duration_since(self.last_tick) >= Duration::from_secs(1) {
            self.last_tick = now;
            self.second_tick();
        }
        if self.face_visible() && now >= self.face_at {
            if self.face.tick(now) {
                self.dirty = true;
            }
            self.face_at = now + self.face.next_wake(now).max(Duration::from_millis(16));
        }
        if self.animating() {
            let dur = self.cfg.animation_ms.max(1) as f32 / 1000.0;
            self.open.step(dur);
            self.mix.step(dur);
            self.fit_w.step(dur);
            self.osd.step(dur * 0.8);
            self.size_mix.step(dur);
            self.dirty = true;
        }
        if self.live_wanted() {
            self.dirty = true;
        }
        // um quadro por vez: espera o compositor pedir o próximo (com folga se ele sumir)
        let waiting = self.frame_pending.is_some_and(|t| now.duration_since(t) < Duration::from_millis(100));
        if self.dirty && self.configured && !waiting {
            self.dirty = false;
            self.paint(qh);
        }
    }

    fn second_tick(&mut self) {
        let open = self.open.value > 0.5;
        if open && (self.cfg.modules.system || self.cfg.modules.battery) {
            self.sampler.sample();
            self.dirty = true;
        }
        let (h, m, ..) = clock();
        let minute = h * 60 + m;
        if minute != self.last_minute {
            self.last_minute = minute;
            self.dirty = true;
        }
        if open && self.playing() {
            self.dirty = true; // barra de progresso
        }
        // config.toml mudou: aplica na hora
        let mt = config_mtime();
        if mt.is_some() && mt != self.cfg_mtime {
            self.cfg_mtime = mt;
            self.cfg = load_config();
            self.theme = Theme::from(&self.cfg);
            self.r.set_font(&self.cfg.font_family);
            self.resize_surface();
            self.dirty = true;
            crate::dock_win::configure(1, &self.cfg);
        }
    }

    fn resize_surface(&mut self) {
        let (w, h) = window_size(&self.cfg);
        if (w, h) != (self.w, self.h) {
            self.w = w;
            self.h = h;
            self.layer.set_size(w, h);
            self.layer.commit();
            let _ = self.r.resize(w as i32 * self.sf, h as i32 * self.sf);
        }
    }

    /// Avisos das threads (música, letra, clima).
    fn messages(&mut self) {
        for (msg, n, _) in crate::platform::take_messages() {
            match msg {
                mpris::WM_MEDIA => self.media_changed(),
                lyrics::WM_LYRICS => {
                    let l = self.lyr.state.lock().unwrap().clone();
                    let key = self.now.as_ref().map(|m| lyrics::key(&m.title, &m.artist));
                    self.lyrics_now = l.filter(|l| Some(&l.key) == key.as_ref());
                }
                weather::WM_WEATHER => self.weather_now = self.weather.state.lock().unwrap().clone(),
                WM_UPDATE => self.update_ready(),
                crate::dock_win::WM_DOCK => match n {
                    2 => crate::platform::open(&config::path().to_string_lossy()),
                    3 => {} // a dock gravou os fixados: o `second_tick` relê a config
                    4 => self.media.send(Cmd::TogglePlay),
                    5 => self.media.send(Cmd::Next),
                    6 => self.media.send(Cmd::Prev),
                    _ => {}
                },
                _ => {}
            }
        }
        self.dirty = true;
    }

    /// Atualização baixada e conferida (hash): troca na hora, a nova reabre sozinha.
    fn update_ready(&mut self) {
        let Some(u) = &self.updater else { return };
        let evs: Vec<crate::update::Event> = u.events.lock().unwrap().drain(..).collect();
        for e in evs {
            match e {
                crate::update::Event::Ready(v, path, _) => {
                    crate::log(&format!("atualizando para {v}"));
                    crate::update::apply(&path);
                }
                crate::update::Event::Failed(e) => crate::log(&format!("atualização: {e}")),
                crate::update::Event::UpToDate => {}
            }
        }
    }

    fn media_changed(&mut self) {
        let new = self.media.now.lock().unwrap().clone();
        let changed_track = match (&self.now, &new) {
            (Some(a), Some(b)) => a.title != b.title || a.artist != b.artist,
            (None, None) => false,
            _ => true,
        };
        self.now = new;
        crate::dock_win::midia(self.now.as_ref());
        if changed_track {
            self.lyrics_now = None;
            self.lyr.clear();
            if self.cfg.lyrics {
                if let Some(m) = self.now.as_ref().filter(|m| !m.title.is_empty()) {
                    self.lyr.request(lyrics::Query { title: m.title.clone(), artist: m.artist.clone(), album: m.album.clone(), duration: m.duration });
                }
            }
        }
        let has = ui::has_media(&self.cfg, self.now.as_ref());
        self.mix.go(if has { 1.0 } else { 0.0 });
        if self.face_visible() {
            self.face_at = Instant::now();
        }
    }

    fn pointer_motion(&mut self, x: f32, y: f32) {
        self.pointer_at = (x, y);
        if self.face_visible() {
            let rel = (x - self.r.width as f32 / 2.0) / (70.0 * self.sf as f32);
            if self.face.follow(Some(rel), Instant::now()) {
                self.dirty = true;
            }
        }
        let h = self.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a);
        if h != self.hovered {
            self.hovered = h;
            self.dirty = true;
        }
    }

    fn pointer_enter(&mut self) {
        self.hovering = true;
        self.leave_at = None;
        if self.open.to < 0.5 {
            self.hover_at = Some(Instant::now() + Duration::from_millis(self.cfg.hover_delay_ms.max(1) as u64));
        }
        self.dirty = true;
    }

    fn pointer_leave(&mut self) {
        self.face.follow(None, Instant::now());
        self.hovering = false;
        self.hovered = None;
        self.hover_at = None;
        self.leave_at = Some(Instant::now() + Duration::from_millis(self.cfg.leave_delay_ms.max(1) as u64));
        self.dirty = true;
    }

    fn click(&mut self, x: f32, y: f32) {
        let hit = self.hits.iter().find(|(r, _)| r.contains(x, y)).copied();
        let Some((rect, a)) = hit else {
            if self.open.value < 0.5 {
                self.hover_at = None;
                self.animate_to(1.0);
            }
            return;
        };
        match a {
            Action::Prev => self.media.send(Cmd::Prev),
            Action::TogglePlay => self.media.send(Cmd::TogglePlay),
            Action::Next => self.media.send(Cmd::Next),
            Action::Seek => {
                if let Some(m) = &self.now {
                    let inner = rect.inflate(-3.0 * self.sf as f32);
                    let frac = ((x - inner.x) / inner.w.max(1.0)).clamp(0.0, 1.0) as f64;
                    self.media.send(Cmd::Seek(frac * m.duration));
                }
            }
            Action::LyricSeek(i) => {
                if let Some(t) = self.lyrics_now.as_ref().and_then(|l| l.lines.get(i as usize)).map(|(t, _)| *t) {
                    self.media.send(Cmd::Seek(t));
                }
            }
            // sem painel de configurações por enquanto: abre o config.toml no editor
            Action::Tab(Tab::Settings) | Action::OpenConfig => crate::platform::open(&config::path().to_string_lossy()),
            Action::Tab(tab) => {
                self.tab = tab;
                self.hovered = None;
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn paint(&mut self, qh: &QueueHandle<Self>) {
        self.paints += 1;
        let s = self.sf as f32;
        let now = self.now.clone();
        let stats = self.sampler.current;
        let peek_only = self.cfg.auto_hide && !self.hovering && self.open.value <= 0.001 && !self.open.active && self.osd.value <= 0.001;

        let (mw, sw) = ui::fit_widths(&mut self.r, &self.cfg, now.as_ref(), false, None, None);
        let target = if ui::has_media(&self.cfg, now.as_ref()) { mw } else { sw };
        if self.fit_w.value <= 0.0 {
            self.fit_w = Tween::new(target, false);
        } else if (target - self.fit_w.to).abs() >= 1.0 {
            self.fit_w.go(target);
        }

        let target = ui::size_target(&self.cfg, self.tab, self.weather_now.as_ref());
        if self.open.value < 0.05 && !self.open.active {
            self.size_mix = Tween::new(target, true);
        } else {
            self.size_mix.go(target);
        }
        let face_view = self.cfg.face.then(|| {
            let t = Instant::now();
            let low = stats.battery.is_some_and(|b| !b.charging && b.percent <= 15);
            let inputs = face::Inputs { hovering: self.hovering && self.open.value < 0.5, focus: false, low_battery: low, hour: clock().0, routine: false, idle_secs: 0, sleep_after: 0 };
            self.face.set_mood(face::mood_for(&inputs), t);
            self.face.view(t)
        });
        let live_t = self.live_start.elapsed().as_secs_f32();
        let live = self.live_wanted().then(|| ui::Live { t: live_t, eq: fake_eq(live_t) });
        let focus = ui::Focus { left: self.cfg.focus_minutes * 60, running: false, active: false, ..Default::default() };
        let frame = ui::Frame {
            cfg: &self.cfg,
            theme: &self.theme,
            progress: self.open.value,
            media_mix: self.mix.value,
            media_w: self.fit_w.value,
            peek_only,
            media: now.as_ref(),
            stats: &stats,
            sys: &self.sys_state,
            tab: self.tab,
            notif_scroll: 0,
            now_ft: crate::platform::filetime_now(),
            clock: clock(),
            hovered: self.hovered,
            marquee: None,
            osd: self.osd.value,
            osd_kind: OsdKind::Volume,
            osd_value: 0.0,
            osd_muted: false,
            osd_glyph: ' ',
            osd_title: "",
            osd_sub: "",
            weather: self.weather_now.as_ref(),
            cal: &self.cal_state,
            lyrics: self.lyrics_now.as_ref(),
            lyrics_mix: 0.0,
            focus,
            settings_mix: 0.0,
            settings: &self.set_view,
            compose: None,
            launcher: None,
            phone: None,
            discord: None,
            claude: None,
            claude_mix: 0.0,
            live,
            transfer: None,
            privacy: (false, false),
            shelf: &[],
            ssh: &[],
            shelf_hover: false,
            pill_timer: focus,
            quick: ui::Quick::default(),
            batteries: &[],
            activities: &[],
            spotify: None,
            face: face_view,
            confetti: None,
            tour: None,
            size_mix: self.size_mix.value,
            mixer: &[],
            notes: None,
            badge: None,
            join: None,
            temps: None,
            swatch: None,
            countdown: None,
            quotes: None,
            home: &[],
            football: None,
            call: None,
            net: None,
        };

        self.r.begin();
        let shape = ui::island_shape(&self.cfg, s, self.r.width as f32, self.open.value, self.mix.value, self.fit_w.value, self.osd.value, false, 0.0, 0.0, self.size_mix.value);
        if self.cfg.shadow && !peek_only {
            let k = 0.6 + 0.4 * self.open.value.clamp(0.0, 1.0);
            self.r.shadow(&shape, self.cfg.shadow_size * s * k, self.cfg.shadow_opacity);
        }
        self.hits = ui::draw(&mut self.r, &frame);

        // só a ilha recebe o ponteiro; o resto da superfície deixa passar
        let isl = if peek_only { crate::render::Rect::new(shape.rect.x, 0.0, shape.rect.w, 6.0 * s) } else { shape.rect.inflate(2.0 * s) };
        let r4 = ((isl.x / s).floor() as i32, (isl.y / s).floor() as i32, (isl.w / s).ceil() as i32, (isl.h / s).ceil() as i32);
        if self.regiao != Some(r4) {
            if let Ok(region) = Region::new(&self.compositor) {
                region.add(r4.0, r4.1, r4.2, r4.3);
                self.layer.wl_surface().set_input_region(Some(region.wl_region()));
                self.regiao = Some(r4);
            }
        }

        let (bw, bh) = (self.r.width, self.r.height);
        let Ok((buffer, canvas)) = self.pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888) else {
            // update() zerou o pedido: sem isto a ilha fica com o quadro antigo até o próximo evento
            self.dirty = true;
            return;
        };
        self.r.copy_bgra(canvas);
        if let Some(p) = std::env::var_os("ILHOTA_DUMP") {
            let _ = self.r.save_png(&p.to_string_lossy()); // depuração: último quadro em PNG
        }
        let surf = self.layer.wl_surface();
        surf.set_buffer_scale(self.sf);
        surf.damage_buffer(0, 0, bw, bh);
        surf.frame(qh, surf.clone());
        self.frame_pending = Some(Instant::now());
        let _ = buffer.attach_to(surf);
        self.layer.commit();
    }
}

/// Barrinhas do equalizador: sem medidor de áudio, um balanço suave e irregular.
fn fake_eq(t: f32) -> [f32; 3] {
    let f = |a: f32, b: f32, p: f32| (0.5 + 0.28 * (t * a + p).sin() + 0.18 * (t * b + p * 2.3).sin()).clamp(0.08, 1.0);
    [f(7.1, 12.3, 0.0), f(9.4, 5.7, 1.9), f(6.2, 14.1, 3.7)]
}

/// Falha ao iniciar no Wayland: mensagem que diz o que fazer, em vez de panic.
fn ou_sai<T, E: std::fmt::Display>(r: Result<T, E>, etapa: &str) -> T {
    r.unwrap_or_else(|e| {
        eprintln!("Ilhota: não deu para {etapa} ({e}). Rode dentro de uma sessão Plasma (Wayland).");
        std::process::exit(1)
    })
}

pub fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("--snapshot") {
        let dir = args.get(2).map(|s| s.as_str()).unwrap_or("snapshots");
        if let Err(e) = snapshot::run(dir) {
            eprintln!("snapshot: {e}");
            std::process::exit(1);
        }
        return;
    }
    // janelas avulsas, sem a ilha
    let cor = || Theme::from(&crate::config::load().0).accent;
    match args.get(1).map(|s| s.as_str()) {
        Some("--conexoes") => {
            crate::conexoes::janela::abrir(cor());
            return janelas::esperar();
        }
        Some("--dock") => return crate::dock_win::sozinha(load_config()),
        Some("--icones") => {
            if let Err(e) = snapshot::icones(args.get(2).map(|s| s.as_str()).unwrap_or("icones.png")) {
                eprintln!("{e}");
            }
            return;
        }
        Some("--install") => {
            if let Err(e) = install::install() {
                eprintln!("Ilhota: não deu para instalar: {e}");
                std::process::exit(1);
            }
            return;
        }
        Some("--uninstall") => return install::uninstall(),
        _ => {}
    }
    if !install::claim_single_instance() {
        if crate::queda::reaberta() {
            crate::log("QUEDA: a Ilhota velha não saiu; não reabri");
        }
        eprintln!("Ilhota já está aberta.");
        return;
    }
    crate::queda::marcar_ilha();
    let cfg = load_config();
    let conn = match Connection::connect_to_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Ilhota: não achei o Wayland ({e}). Rode dentro de uma sessão Plasma (Wayland).");
            std::process::exit(1);
        }
    };
    let (globals, queue) = ou_sai(registry_queue_init::<App>(&conn), "ler os programas do compositor");
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = ou_sai(EventLoop::try_new(), "criar o laço de eventos");
    ou_sai(WaylandSource::new(conn.clone(), queue).insert(event_loop.handle()), "ligar a conexão ao laço");

    let (ping, ping_src) = ou_sai(calloop::ping::make_ping(), "criar o aviso de repintura");
    ou_sai(event_loop.handle().insert_source(ping_src, |_, _, app: &mut App| app.messages()), "ligar o aviso ao laço");
    let ping = Mutex::new(ping);
    crate::platform::set_waker(move || ping.lock().unwrap().ping());

    let compositor = ou_sai(CompositorState::bind(&globals, &qh), "achar o compositor (wl_compositor)");
    let shm = ou_sai(Shm::bind(&globals, &qh), "achar a memória compartilhada (wl_shm)");
    let surface = compositor.create_surface(&qh);
    let (w, h) = window_size(&cfg);
    let test_window = args.iter().any(|a| a == "--window");
    let layer = match LayerShell::bind(&globals, &qh) {
        Ok(shell) if !test_window => {
            let l = shell.create_layer_surface(&qh, surface, Layer::Top, Some("ilhota"), None);
            l.set_anchor(Anchor::TOP);
            l.set_keyboard_interactivity(KeyboardInteractivity::None);
            l.set_exclusive_zone(-1); // fica colada no topo, por cima de painel
            Surf::Layer(l)
        }
        res => {
            if res.is_err() && !test_window {
                eprintln!("Ilhota: o compositor não tem layer-shell (precisa do KDE Plasma, Hyprland, Sway…). Para testar numa janela comum: ilhota --window");
                std::process::exit(1);
            }
            let xdg = ou_sai(XdgShell::bind(&globals, &qh), "achar o xdg-shell");
            let win = xdg.create_window(surface, WindowDecorations::ServerDefault, &qh);
            win.set_title("Ilhota (teste)");
            win.set_app_id("ilhota");
            std::mem::forget(xdg); // vive até o fim do programa
            Surf::Window(win)
        }
    };
    layer.set_size(w, h);
    layer.commit();
    crate::dock_win::configure(1, &cfg);

    let pool = ou_sai(SlotPool::new((w * h * 4) as usize, &shm), "reservar memória para os quadros");
    let r = ou_sai(Renderer::new(w as i32, h as i32, 1.0, &cfg.font_family), "preparar o desenho");
    let now = Instant::now();
    let mut app = App {
        registry: RegistryState::new(&globals),
        seat: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        compositor,
        shm,
        pool,
        layer,
        pointer: None,
        configured: false,
        exit: false,
        sf: 1,
        w,
        h,
        cfg_mtime: config_mtime(),
        theme: Theme::from(&cfg),
        r,
        hits: Vec::new(),
        hovered: None,
        hovering: false,
        pointer_at: (0.0, 0.0),
        hover_at: None,
        leave_at: None,
        tab: Tab::Media,
        dirty: true,
        regiao: None,
        open: Tween::new(0.0, true),
        mix: Tween::new(0.0, false),
        fit_w: Tween::new(0.0, false),
        osd: Tween::new(0.0, false),
        size_mix: Tween::new(0.0, true),
        media: mpris::Media::start(),
        now: None,
        sampler: stats::Sampler::default(),
        sys_state: Default::default(),
        cal_state: Default::default(),
        set_view: Default::default(),
        weather: weather::WeatherHandle::start(0, cfg.weather_city.clone()),
        weather_now: None,
        lyr: lyrics::LyricsHandle::start(0),
        updater: None,
        lyrics_now: None,
        face: face::Face::new(now),
        face_at: now,
        live_start: now,
        last_tick: now,
        last_minute: u16::MAX,
        paints: 0,
        frame_pending: None,
        cfg,
    };
    app.sampler.sample();
    if app.cfg.auto_update && crate::update::is_installed_copy() {
        app.updater = Some(crate::update::start(true, || crate::platform::post(0, WM_UPDATE, 0, 0)));
    }
    crate::log("ilhota (linux) iniciou");

    let debug = std::env::var_os("ILHOTA_DEBUG").is_some();
    let (mut loops, mut t0) = (0u32, Instant::now());
    while !app.exit {
        let timeout = app.next_timeout();
        if debug {
            loops += 1;
            if t0.elapsed() >= Duration::from_secs(5) {
                eprintln!("5 s: {loops} voltas, {} quadros, espera {timeout:?}", app.paints);
                (loops, t0, app.paints) = (0, Instant::now(), 0);
            }
        }
        if let Err(e) = event_loop.dispatch(Some(timeout), &mut app) {
            crate::log(&format!("laço: {e}"));
            break;
        }
        app.update(&qh);
    }
    crate::queda::saindo();
}

// ---------- Wayland ----------

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        let sf = factor.max(1);
        if sf != self.sf {
            self.sf = sf;
            self.r.set_scale(sf as f32);
            let _ = self.r.resize(self.w as i32 * sf, self.h as i32 * sf);
            self.fit_w = Tween::new(0.0, false);
            self.dirty = true;
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = None;
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.exit = true;
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        let (w, h) = c.new_size;
        if w > 0 && h > 0 && (w, h) != (self.w, self.h) {
            self.w = w;
            self.h = h;
            let _ = self.r.resize(w as i32 * self.sf, h as i32 * self.sf);
        }
        self.configured = true;
        self.dirty = true;
    }
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, _: WindowConfigure, _: u32) {
        self.configured = true;
        self.dirty = true;
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat.get_pointer(qh, &seat).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        if cap == Capability::Pointer {
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        let s = self.sf as f32;
        for e in events {
            if &e.surface != self.layer.wl_surface() {
                continue;
            }
            let (x, y) = (e.position.0 as f32 * s, e.position.1 as f32 * s);
            match e.kind {
                PointerEventKind::Enter { .. } => {
                    self.pointer_enter();
                    self.pointer_motion(x, y);
                }
                PointerEventKind::Leave { .. } => self.pointer_leave(),
                PointerEventKind::Motion { .. } => self.pointer_motion(x, y),
                PointerEventKind::Press { button, .. } if button == BTN_LEFT => self.click(x, y),
                _ => {}
            }
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);
