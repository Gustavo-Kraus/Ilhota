//! O PC remoto na tela (Linux): recebe, decodifica na placa e entrega o dmabuf direto ao compositor.
//! Tela cheia, sem esperar o V-Sync. O mouse fica preso e as teclas do sistema vão para o outro PC.
//! Ctrl+Alt+Shift+Q sai; Ctrl+Alt+Shift+S solta o mouse e o teclado (um clique prende de novo).

use super::cifra::Chaves;
use super::enlace::{Enlace, Msg};
use super::mensagens::*;
use super::vaapi::{Decodificador, Imagem, Superficie};
use super::video::{Montador, Quadro};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState};
use smithay_client_toolkit::dmabuf::{DmabufFeedback, DmabufHandler, DmabufState};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::{channel, EventLoop, LoopHandle};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::reexports::protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{zwp_keyboard_shortcuts_inhibit_manager_v1 as iman, zwp_keyboard_shortcuts_inhibitor_v1 as inib};
use smithay_client_toolkit::reexports::protocols::wp::linux_dmabuf::zv1::client::{zwp_linux_buffer_params_v1 as params, zwp_linux_dmabuf_feedback_v1};
use smithay_client_toolkit::reexports::protocols::wp::pointer_constraints::zv1::client::{zwp_confined_pointer_v1, zwp_locked_pointer_v1, zwp_pointer_constraints_v1::Lifetime};
use smithay_client_toolkit::reexports::protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_v1;
use smithay_client_toolkit::reexports::protocols::wp::tearing_control::v1::client::{wp_tearing_control_manager_v1 as tman, wp_tearing_control_v1 as tctl};
use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::pointer_constraints::{PointerConstraintsHandler, PointerConstraintsState};
use smithay_client_toolkit::seat::relative_pointer::{RelativeMotionEvent, RelativePointerHandler, RelativePointerState};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::xdg::window::{Window, WindowConfigure, WindowDecorations, WindowHandler};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::{delegate_compositor, delegate_dmabuf, delegate_keyboard, delegate_output, delegate_pointer, delegate_pointer_constraints, delegate_registry, delegate_relative_pointer, delegate_seat, delegate_xdg_shell, delegate_xdg_window, registry_handlers};
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Weak};
use std::time::{Duration, Instant};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_buffer, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_surface};
use wayland_client::{delegate_noop, Connection, QueueHandle};

const NV12: u32 = 0x3231_564e;

pub struct Pedido {
    pub titulo: String,
    pub chaves: Chaves,
    /// Chave pública do anfitrião, do pareamento.
    pub anfitriao: Vec<u8>,
    pub host: String,
    pub log: fn(&str),
}

enum Aviso {
    Imagem(Imagem),
    /// Vazio = saída normal.
    Fim(String),
}

/// Medidas da sessão, para o registro.
#[derive(Default)]
struct Medidas {
    quadros: AtomicU32,
    mostrados: AtomicU32,
    /// Soma, em µs: chegada da primeira parte → quadro inteiro, e decodificação.
    chegada: AtomicU64,
    placa: AtomicU64,
}

/// Conecta, abre a janela e só volta quando a sessão acaba.
pub fn rodar(p: Pedido) -> Result<(), String> {
    let enlace = Arc::new(super::cliente::conectar(&p.chaves, &p.anfitriao, &p.host)?);
    let (tx, rx) = channel::channel();
    let vivo = Arc::new(AtomicBool::new(true));
    let r = Tela::abrir(&p, enlace.clone(), tx, rx, vivo.clone());
    enlace.item(&Item::Controle(Controle::Adeus));
    vivo.store(false, Relaxed);
    r
}

/// Rede: monta os quadros, pede o que faltou, toca o som.
fn receber(e: &Enlace, vivo: &AtomicBool, med: &Medidas, quadros: mpsc::Sender<Quadro>, tx: &channel::Sender<Aviso>, chave: &AtomicBool, log: fn(&str)) {
    let _ = e.sock.set_read_timeout(Some(Duration::from_millis(2)));
    // um quadro-chave inteiro cabe na fila enquanto a thread acorda (o sistema pode dar menos)
    let n: libc::c_int = 4 << 20;
    unsafe { libc::setsockopt(e.sock.as_raw_fd(), libc::SOL_SOCKET, libc::SO_RCVBUF, &n as *const _ as _, size_of_val(&n) as _) };
    let (mut b, mut m, mut som) = ([0; 2048], Montador::default(), Som::novo());
    let (mut pediu, mut tique, mut resumo) = (Instant::now(), Instant::now(), Instant::now());
    while vivo.load(Relaxed) {
        if let Ok((n, de)) = e.sock.recv_from(&mut b) {
            match e.receber(&b[..n], de) {
                Some(Msg::Video(p)) => {
                    m.parte(&p, e.agora());
                    while let Some(q) = m.pronto() {
                        med.quadros.fetch_add(1, Relaxed);
                        med.chegada.fetch_add(e.agora().saturating_sub(q.desde), Relaxed);
                        if quadros.send(q).is_err() {
                            return;
                        }
                    }
                }
                Some(Msg::Som(p)) => som.tocar(&p),
                Some(Msg::Itens(v)) => {
                    for i in v {
                        let Item::Controle(c) = i else { continue };
                        match c {
                            Controle::Erro { texto } => return drop(tx.send(Aviso::Fim(texto))),
                            Controle::Adeus => return drop(tx.send(Aviso::Fim("O PC encerrou o acesso.".into()))),
                            Controle::Video { hevc: false, .. } => return drop(tx.send(Aviso::Fim("O PC não tem compressão HEVC.".into()))),
                            c => log(&format!("remoto: {c:?}")),
                        }
                    }
                }
                _ => {}
            }
        }
        if tique.elapsed() < Duration::from_millis(2) {
            continue;
        }
        tique = Instant::now();
        e.tique();
        m.faltas(e.agora(), e.rtt()).iter().for_each(|p| e.enviar(p));
        // sem imagem, ou o decodificador se perdeu
        if (m.precisa_chave() || chave.load(Relaxed)) && pediu.elapsed() > Duration::from_micros(e.rtt() * 2 + 50_000) {
            pediu = Instant::now();
            chave.store(false, Relaxed);
            e.item(&Item::Controle(Controle::QuadroChave));
        }
        if !e.vivo() {
            return drop(tx.send(Aviso::Fim("A conexão com o PC caiu.".into())));
        }
        if resumo.elapsed() > Duration::from_secs(5) {
            let s = resumo.elapsed().as_secs_f32();
            resumo = Instant::now();
            let (q, t) = (med.quadros.swap(0, Relaxed), med.mostrados.swap(0, Relaxed));
            let media = |x: &AtomicU64| x.swap(0, Relaxed) as f32 / 1000.0 / q.max(1) as f32;
            log(&format!("remoto: {:.0} quadros/s, {:.0} na tela, ida e volta {:.1} ms, chegada {:.1} ms, placa {:.1} ms, {} perdidos", q as f32 / s, t as f32 / s, e.rtt() as f32 / 1000.0, media(&med.chegada), media(&med.placa), m.perdidos));
        }
    }
}

/// Som pelo `pacat` (o mesmo pacote do `pactl`). Fila curta: o que atrasa é jogado fora.
struct Som(Option<std::process::Child>);

impl Som {
    fn novo() -> Som {
        let c = Command::new("pacat")
            .args(["--playback", "--raw", "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=15", "--client-name=ilhota-remoto", "--property=media.role=game"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok();
        if let Some(i) = c.as_ref().and_then(|c| c.stdin.as_ref()) {
            // 4 KB = 21 ms; cheio, a escrita falha em vez de esperar
            unsafe {
                libc::fcntl(i.as_raw_fd(), libc::F_SETPIPE_SZ, 4096);
                libc::fcntl(i.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK);
            }
        }
        Som(c)
    }

    fn tocar(&mut self, p: &[u8]) {
        // tipo + número; amostras inteiras, senão os canais trocariam de lado
        let Some(pcm) = p.get(5..).filter(|b| b.len() % 4 == 0 && b.len() <= 4096) else { return };
        if let Some(i) = self.0.as_mut().and_then(|c| c.stdin.as_mut()) {
            // até 4096 bytes a escrita num pipe é inteira ou nenhuma
            let _ = i.write(pcm);
        }
    }
}

impl Drop for Som {
    fn drop(&mut self) {
        if let Some(c) = &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Placa: decodifica tudo, em ordem, e entrega à janela.
fn decodificar(rx: mpsc::Receiver<Quadro>, med: &Medidas, tx: &channel::Sender<Aviso>, chave: &AtomicBool, log: fn(&str)) {
    let mut d = match Decodificador::novo() {
        Ok(d) => d,
        Err(e) => return drop(tx.send(Aviso::Fim(e))),
    };
    let mut perdido = false;
    for q in rx {
        // depois de um erro, os que dependem do quadro perdido só repetiriam o erro
        if perdido && !q.chave {
            continue;
        }
        let t = Instant::now();
        match d.decodificar(&q.dados) {
            Ok(i) => {
                perdido = false;
                med.placa.fetch_add(t.elapsed().as_micros() as u64, Relaxed);
                if tx.send(Aviso::Imagem(i)).is_err() {
                    return;
                }
            }
            Err(e) => {
                log(&format!("remoto: {e}"));
                perdido = true;
                chave.store(true, Relaxed);
            }
        }
    }
}

/// Buffer do compositor para uma superfície da placa.
struct Pronto {
    buf: wl_buffer::WlBuffer,
    sup: Weak<Superficie>,
    /// Segura a imagem enquanto o compositor a lê.
    uso: Option<Imagem>,
}

struct Tela {
    registro: RegistryState,
    saidas: OutputState,
    assentos: SeatState,
    compositor: CompositorState,
    dmabuf: DmabufState,
    relativo: RelativePointerState,
    travas: PointerConstraintsState,
    inibir: Option<iman::ZwpKeyboardShortcutsInhibitManagerV1>,
    qh: QueueHandle<Tela>,
    laco: LoopHandle<'static, Tela>,
    janela: Window,
    porta: wp_viewport::WpViewport,
    tamanho: (u32, u32),
    imagem: Option<Imagem>,
    prontos: Vec<Pronto>,
    teclado: Option<wl_keyboard::WlKeyboard>,
    ponteiro: Option<wl_pointer::WlPointer>,
    movimento: Option<zwp_relative_pointer_v1::ZwpRelativePointerV1>,
    trava: Option<zwp_locked_pointer_v1::ZwpLockedPointerV1>,
    inibidor: Option<inib::ZwpKeyboardShortcutsInhibitorV1>,
    assento: Option<wl_seat::WlSeat>,
    /// Mouse e teclado indo para o outro PC.
    preso: bool,
    mods: Modifiers,
    apertadas: Vec<u16>,
    botoes: Vec<u16>,
    /// Fração de pixel que ainda não foi enviada.
    resto: (f64, f64),
    enlace: Arc<Enlace>,
    med: Arc<Medidas>,
    fim: Option<String>,
}

impl Tela {
    fn abrir(p: &Pedido, enlace: Arc<Enlace>, tx: channel::Sender<Aviso>, rx: channel::Channel<Aviso>, vivo: Arc<AtomicBool>) -> Result<(), String> {
        fn txt(e: impl std::fmt::Display) -> String {
            format!("Wayland: {e}")
        }
        let conn = Connection::connect_to_env().map_err(txt)?;
        let (globais, fila) = registry_queue_init::<Tela>(&conn).map_err(txt)?;
        let qh = fila.handle();
        let mut ev: EventLoop<'static, Tela> = EventLoop::try_new().map_err(txt)?;
        WaylandSource::new(conn.clone(), fila).insert(ev.handle()).map_err(txt)?;
        let compositor = CompositorState::bind(&globais, &qh).map_err(txt)?;
        let xdg = XdgShell::bind(&globais, &qh).map_err(txt)?;
        let dmabuf = DmabufState::new(&globais, &qh);
        dmabuf.version().ok_or("O compositor não aceita vídeo direto da placa (dmabuf).")?;
        let visor: wp_viewporter::WpViewporter = globais.bind(&qh, 1..=1, ()).map_err(txt)?;

        let sup = compositor.create_surface(&qh);
        let porta = visor.get_viewport(&sup, &qh, ());
        // sem isto o quadro espera a próxima varredura da tela (até 16 ms a 60 Hz)
        if let Ok(t) = globais.bind::<tman::WpTearingControlManagerV1, _, _>(&qh, 1..=1, ()) {
            t.get_tearing_control(&sup, &qh, ()).set_presentation_hint(tctl::PresentationHint::Async);
        }
        let janela = xdg.create_window(sup, WindowDecorations::ServerDefault, &qh);
        janela.set_title(p.titulo.clone());
        janela.set_app_id("ilhota");
        janela.set_fullscreen(None);
        janela.commit();

        let med = Arc::new(Medidas::default());
        let mut t = Tela {
            registro: RegistryState::new(&globais),
            saidas: OutputState::new(&globais, &qh),
            assentos: SeatState::new(&globais, &qh),
            compositor,
            dmabuf,
            relativo: RelativePointerState::bind(&globais, &qh),
            travas: PointerConstraintsState::bind(&globais, &qh),
            inibir: globais.bind(&qh, 1..=1, ()).ok(),
            laco: ev.handle(),
            qh,
            janela,
            porta,
            tamanho: (0, 0),
            imagem: None,
            prontos: Vec::new(),
            teclado: None,
            ponteiro: None,
            movimento: None,
            trava: None,
            inibidor: None,
            assento: None,
            preso: false,
            mods: Modifiers::default(),
            apertadas: Vec::new(),
            botoes: Vec::new(),
            resto: (0.0, 0.0),
            enlace: enlace.clone(),
            med: med.clone(),
            fim: None,
        };
        ev.handle()
            .insert_source(rx, |a, _, t: &mut Tela| match a {
                channel::Event::Msg(Aviso::Imagem(i)) => t.imagem = Some(i),
                channel::Event::Msg(Aviso::Fim(m)) => t.fim = Some(m),
                channel::Event::Closed => t.fim = t.fim.take().or(Some("O vídeo parou.".into())),
            })
            .map_err(txt)?;

        // o tamanho e a frequência da tela vêm nas primeiras voltas
        while t.tamanho == (0, 0) && t.fim.is_none() {
            ev.dispatch(None, &mut t).map_err(txt)?;
        }
        let modo = t.saidas.outputs().filter_map(|o| t.saidas.info(&o)).flat_map(|i| i.modes).find(|m| m.current);
        let (l, a, hz) = modo.map_or((1920, 1080, 60), |m| (m.dimensions.0 as u32, m.dimensions.1 as u32, (m.refresh_rate as u32 + 500) / 1000));
        // shortcut: 50 Mbps fixos, ajustar pela perda medida quando for usado de fora
        enlace.item(&Item::Controle(Controle::Comecar { versao: VERSAO, largura: l, altura: a, hz: hz.max(30), kbps: 50_000, hevc: true }));

        let (qtx, qrx) = mpsc::channel();
        let chave = Arc::new(AtomicBool::new(false));
        let log = p.log;
        let fios = [
            std::thread::spawn({
                let (e, vivo, med, tx, chave) = (enlace, vivo.clone(), med.clone(), tx.clone(), chave.clone());
                move || receber(&e, &vivo, &med, qtx, &tx, &chave, log)
            }),
            std::thread::spawn(move || decodificar(qrx, &med, &tx, &chave, log)),
        ];
        while t.fim.is_none() {
            if let Err(e) = ev.dispatch(None, &mut t) {
                t.fim = Some(txt(e));
            }
            // só a mais nova: as que chegaram juntas já passaram
            if let Some(i) = t.imagem.take() {
                t.mostrar(i);
            }
        }
        t.soltar();
        vivo.store(false, Relaxed);
        for f in fios {
            let _ = f.join();
        }
        match t.fim.take() {
            Some(m) if !m.is_empty() => Err(m),
            _ => Ok(()),
        }
    }

    fn mostrar(&mut self, i: Imagem) {
        // buffers de um tamanho de vídeo que já não existe
        self.prontos.retain(|p| {
            let fica = p.uso.is_some() || p.sup.strong_count() > 0;
            if !fica {
                p.buf.destroy();
            }
            fica
        });
        let k = match self.prontos.iter().position(|p| p.sup.as_ptr() == Arc::as_ptr(&i.sup)) {
            Some(k) => k,
            None => {
                let Ok(ps) = self.dmabuf.create_params(&self.qh) else { return };
                for (n, pl) in i.sup.planos.iter().enumerate() {
                    ps.add(i.sup.fds[pl.fd].as_fd(), n as u32, pl.inicio, pl.linha, i.sup.modificador);
                }
                let (buf, _) = ps.create_immed(i.sup.largura as i32, i.sup.altura as i32, NV12, params::Flags::empty(), &self.qh);
                self.prontos.push(Pronto { buf, sup: Arc::downgrade(&i.sup), uso: None });
                self.prontos.len() - 1
            }
        };
        let s = self.janela.wl_surface();
        self.porta.set_source(0.0, 0.0, i.largura as f64, i.altura as f64);
        // mantém a proporção; o que sobra da tela cheia o compositor pinta de preto
        let (l, a) = encaixar((i.largura, i.altura), self.tamanho);
        self.porta.set_destination(l as i32, a as i32);
        s.attach(Some(&self.prontos[k].buf), 0, 0);
        s.damage_buffer(0, 0, i32::MAX, i32::MAX);
        s.commit();
        self.prontos[k].uso = Some(i);
        self.med.mostrados.fetch_add(1, Relaxed);
    }

    fn prender(&mut self) {
        let Some(a) = self.assento.as_ref().filter(|_| !self.preso) else { return };
        self.preso = true;
        self.inibidor = self.inibir.as_ref().map(|m| m.inhibit_shortcuts(self.janela.wl_surface(), a, &self.qh, ()));
        self.prender_mouse();
    }

    /// Também quando o mouse é ligado no meio da sessão.
    fn prender_mouse(&mut self) {
        let Some(p) = self.ponteiro.as_ref().filter(|_| self.preso && self.trava.is_none()) else { return };
        self.trava = self.travas.lock_pointer(self.janela.wl_surface(), p, None, Lifetime::Persistent, &self.qh).ok();
        self.movimento = self.relativo.get_relative_pointer(p, &self.qh).ok();
    }

    /// Devolve mouse e teclado a este PC, sem deixar nada apertado no outro.
    fn soltar(&mut self) {
        self.preso = false;
        for t in std::mem::take(&mut self.apertadas) {
            self.enlace.item(&Item::Tecla(t, false));
        }
        for b in std::mem::take(&mut self.botoes) {
            self.enlace.item(&Item::Botao(b, false));
        }
        if let Some(t) = self.trava.take() {
            t.destroy();
        }
        if let Some(m) = self.movimento.take() {
            m.destroy();
        }
        if let Some(i) = self.inibidor.take() {
            i.destroy();
        }
    }

    fn tecla(&mut self, e: &KeyEvent) {
        let c = e.raw_code as u16;
        if self.mods.ctrl && self.mods.alt && self.mods.shift {
            match e.keysym {
                Keysym::q | Keysym::Q => return self.fim = Some(String::new()),
                Keysym::s | Keysym::S => return self.soltar(),
                _ => {}
            }
        }
        if self.preso {
            if !self.apertadas.contains(&c) {
                self.apertadas.push(c);
            }
            self.enlace.item(&Item::Tecla(c, true));
        }
    }
}

/// Maior tamanho com a proporção de `v` que cabe em `t`.
fn encaixar(v: (u32, u32), t: (u32, u32)) -> (u32, u32) {
    let (vl, va, tl, ta) = (v.0.max(1) as u64, v.1.max(1) as u64, t.0 as u64, t.1 as u64);
    // diferença de um pixel é arredondamento da escala da tela: preenche
    let a = (tl * va + vl / 2) / vl;
    let (l, a) = if a <= ta + 1 { (tl, a) } else { ((ta * vl + va / 2) / va, ta) };
    (l.max(1) as u32, if ta.abs_diff(a) <= 1 { ta } else { a }.max(1) as u32)
}

impl WindowHandler for Tela {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.fim = Some(String::new());
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, c: WindowConfigure, _: u32) {
        self.tamanho = (c.new_size.0.map_or(1280, |v| v.get()), c.new_size.1.map_or(720, |v| v.get()));
        // a imagem de agora, no tamanho novo; sem imagem a janela só aparece no primeiro quadro
        if let Some(i) = self.prontos.iter().rev().find_map(|p| p.uso.clone()) {
            self.imagem.get_or_insert(i);
        }
    }
}

impl KeyboardHandler for Tela {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {
        self.prender();
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {
        self.soltar();
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        self.tecla(&e);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        let c = e.raw_code as u16;
        if let Some(i) = self.apertadas.iter().position(|t| *t == c) {
            self.apertadas.swap_remove(i);
            self.enlace.item(&Item::Tecla(c, false));
        }
    }
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, m: Modifiers, _: u32) {
        self.mods = m;
    }
}

impl PointerHandler for Tela {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, p: &wl_pointer::WlPointer, evs: &[PointerEvent]) {
        for e in evs {
            match e.kind {
                // o ponteiro que se vê é o do outro PC, desenhado no vídeo
                PointerEventKind::Enter { serial } => p.set_cursor(serial, None, 0, 0),
                PointerEventKind::Press { button, .. } => {
                    if !self.preso {
                        self.prender();
                        continue;
                    }
                    self.botoes.push(button as u16);
                    self.enlace.item(&Item::Botao(button as u16, true));
                }
                PointerEventKind::Release { button, .. } => {
                    if let Some(i) = self.botoes.iter().position(|b| *b == button as u16) {
                        self.botoes.swap_remove(i);
                        self.enlace.item(&Item::Botao(button as u16, false));
                    }
                }
                PointerEventKind::Axis { horizontal: h, vertical: v, .. } if self.preso => {
                    // dente da roda = 120; no touchpad, 15 px valem um dente
                    let n = |a: &smithay_client_toolkit::seat::pointer::AxisScroll| if a.discrete != 0 { (a.discrete * 120) as i16 } else { (a.absolute * 8.0) as i16 };
                    let (x, y) = (n(&h), n(&v));
                    if (x, y) != (0, 0) {
                        self.enlace.item(&Item::Roda(x, y));
                    }
                }
                _ => {}
            }
        }
    }
}

impl RelativePointerHandler for Tela {
    fn relative_pointer_motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_relative_pointer_v1::ZwpRelativePointerV1, _: &wl_pointer::WlPointer, e: RelativeMotionEvent) {
        // sem a aceleração daqui: quem acelera é o outro PC
        let (x, y) = (self.resto.0 + e.delta_unaccel.0, self.resto.1 + e.delta_unaccel.1);
        self.resto = (x.fract(), y.fract());
        if (x as i16, y as i16) != (0, 0) {
            self.enlace.item(&Item::Mouse(x as i16, y as i16));
        }
    }
}

impl SeatHandler for Tela {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.assentos
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, s: wl_seat::WlSeat, c: Capability) {
        self.assento = Some(s.clone());
        if c == Capability::Keyboard && self.teclado.is_none() {
            // o Windows não repete tecla injetada: a repetição sai daqui
            self.teclado = self.assentos.get_keyboard_with_repeat(qh, &s, None, self.laco.clone(), Box::new(|t: &mut Tela, _, e| t.tecla(&e))).ok();
        }
        if c == Capability::Pointer && self.ponteiro.is_none() {
            self.ponteiro = self.assentos.get_pointer(qh, &s).ok();
            self.prender_mouse();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, c: Capability) {
        if c == Capability::Keyboard {
            self.soltar();
            self.teclado.take().inspect(|t| t.release());
        }
        if c == Capability::Pointer {
            for b in std::mem::take(&mut self.botoes) {
                self.enlace.item(&Item::Botao(b, false));
            }
            self.trava.take().inspect(|t| t.destroy());
            self.movimento.take().inspect(|m| m.destroy());
            self.ponteiro.take().inspect(|p| p.release());
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl DmabufHandler for Tela {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf
    }
    fn dmabuf_feedback(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1, _: DmabufFeedback) {}
    fn created(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &params::ZwpLinuxBufferParamsV1, _: wl_buffer::WlBuffer) {}
    fn failed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &params::ZwpLinuxBufferParamsV1) {
        self.fim = Some("O compositor recusou a imagem da placa de vídeo.".into());
    }
    fn released(&mut self, _: &Connection, _: &QueueHandle<Self>, b: &wl_buffer::WlBuffer) {
        if let Some(p) = self.prontos.iter_mut().find(|p| p.buf == *b) {
            p.uso = None;
        }
    }
}

impl CompositorHandler for Tela {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: i32) {}
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Tela {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.saidas
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl PointerConstraintsHandler for Tela {
    fn confined(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_confined_pointer_v1::ZwpConfinedPointerV1, _: &wl_surface::WlSurface, _: &wl_pointer::WlPointer) {}
    fn unconfined(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_confined_pointer_v1::ZwpConfinedPointerV1, _: &wl_surface::WlSurface, _: &wl_pointer::WlPointer) {}
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_locked_pointer_v1::ZwpLockedPointerV1, _: &wl_surface::WlSurface, _: &wl_pointer::WlPointer) {}
    fn unlocked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &zwp_locked_pointer_v1::ZwpLockedPointerV1, _: &wl_surface::WlSurface, _: &wl_pointer::WlPointer) {}
}

impl ProvidesRegistryState for Tela {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registro
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(Tela);
delegate_dmabuf!(Tela);
delegate_keyboard!(Tela);
delegate_output!(Tela);
delegate_pointer!(Tela);
delegate_pointer_constraints!(Tela);
delegate_registry!(Tela);
delegate_relative_pointer!(Tela);
delegate_seat!(Tela);
delegate_xdg_shell!(Tela);
delegate_xdg_window!(Tela);
delegate_noop!(Tela: wp_viewporter::WpViewporter);
delegate_noop!(Tela: wp_viewport::WpViewport);
delegate_noop!(Tela: tman::WpTearingControlManagerV1);
delegate_noop!(Tela: tctl::WpTearingControlV1);
delegate_noop!(Tela: iman::ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(Tela: ignore inib::ZwpKeyboardShortcutsInhibitorV1);

#[cfg(test)]
mod testes {
    #[test]
    fn encaixa_sem_distorcer() {
        use super::encaixar as e;
        assert_eq!(e((1920, 1080), (1920, 1080)), (1920, 1080));
        assert_eq!(e((1920, 1080), (1536, 864)), (1536, 864));
        assert_eq!(e((1920, 1080), (1537, 864)), (1537, 864));
        assert_eq!(e((2560, 1080), (1920, 1080)), (1920, 810));
        assert_eq!(e((1440, 1080), (1920, 1080)), (1440, 1080));
    }
}
