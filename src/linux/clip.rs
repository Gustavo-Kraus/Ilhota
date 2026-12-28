//! Área de transferência (ext-data-control): ler, escrever e saber quando mudou, sem
//! precisar de janela com foco. Uma thread, uma conexão, dormindo entre as cópias.

use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_registry, wl_seat};
use wayland_client::{event_created_child, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::ext::idle_notify::v1::client::{ext_idle_notification_v1 as par, ext_idle_notifier_v1 as pard};
use wayland_protocols::ext::data_control::v1::client::{ext_data_control_device_v1 as dev, ext_data_control_manager_v1 as man, ext_data_control_offer_v1 as ofe, ext_data_control_source_v1 as fon};

const TEXTOS: [&str; 4] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain", "STRING"];
/// Gerenciadores de senha marcam a cópia com isto: não entra no histórico.
const SEGREDO: &str = "x-kde-passwordManagerHint";
const MAX: u64 = 4 * 1024 * 1024;

#[derive(Default)]
struct Estado {
    texto: Option<String>,
    secreto: bool,
    /// Já chegou a primeira notícia do compositor.
    pronto: bool,
}

struct Clip {
    estado: Mutex<Estado>,
    mudou: Condvar,
    ligacao: Mutex<Option<Ligacao>>,
}

struct Ligacao {
    conn: Connection,
    qh: QueueHandle<App>,
    man: man::ExtDataControlManagerV1,
    dev: dev::ExtDataControlDeviceV1,
}

static CLIP: OnceLock<Clip> = OnceLock::new();
type Aviso = Box<dyn Fn(&str) + Send + Sync>;
static AVISO: OnceLock<Aviso> = OnceLock::new();

/// Chama `f` a cada texto novo copiado por qualquer programa (menos senhas). Roda na thread do clip.
pub fn ao_copiar(f: impl Fn(&str) + Send + Sync + 'static) {
    let _ = AVISO.set(Box::new(f));
    clip();
}

fn clip() -> &'static Clip {
    CLIP.get_or_init(|| {
        let _ = std::thread::Builder::new().name("clip".into()).spawn(|| {
            if let Err(e) = laco() {
                crate::log(&format!("área de transferência: {e}"));
                if let Some(c) = CLIP.get() {
                    c.estado.lock().unwrap().pronto = true;
                    c.mudou.notify_all();
                }
            }
        });
        Clip { estado: Mutex::default(), mudou: Condvar::new(), ligacao: Mutex::new(None) }
    })
}

/// Texto copiado agora.
pub fn texto() -> Option<String> {
    let c = clip();
    let g = c.estado.lock().unwrap();
    // só a primeira leitura do programa espera (a thread acabou de nascer)
    let (g, _) = c.mudou.wait_timeout_while(g, Duration::from_millis(300), |e| !e.pronto).unwrap();
    g.texto.clone()
}

/// O que está copiado pediu para não ser guardado (senha).
pub fn secreto() -> bool {
    clip().estado.lock().unwrap().secreto
}

/// O compositor avisa depois de um minuto sem mouse nem teclado; menos que isso conta como zero.
const MINUTO: Duration = Duration::from_secs(60);
static PARADO: Mutex<Option<Instant>> = Mutex::new(None);

pub fn parado_ha() -> Duration {
    PARADO.lock().unwrap().map_or(Duration::ZERO, |t| t.elapsed() + MINUTO)
}

/// Copia `t`. Falso se o compositor não deixa.
pub fn copiar(t: &str) -> bool {
    let c = clip();
    {
        let g = c.estado.lock().unwrap();
        drop(c.mudou.wait_timeout_while(g, Duration::from_millis(300), |e| !e.pronto).unwrap());
    }
    let g = c.ligacao.lock().unwrap();
    let Some(l) = g.as_ref() else { return false };
    let src = l.man.create_data_source(&l.qh, t.to_string());
    for m in TEXTOS {
        src.offer(m.into());
    }
    l.dev.set_selection(Some(&src));
    l.conn.flush().is_ok()
}

struct App;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_seat::WlSeat, ()> for App {
    fn event(_: &mut Self, _: &wl_seat::WlSeat, _: wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<man::ExtDataControlManagerV1, ()> for App {
    fn event(_: &mut Self, _: &man::ExtDataControlManagerV1, _: man::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<pard::ExtIdleNotifierV1, ()> for App {
    fn event(_: &mut Self, _: &pard::ExtIdleNotifierV1, _: pard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<par::ExtIdleNotificationV1, ()> for App {
    fn event(_: &mut Self, _: &par::ExtIdleNotificationV1, e: par::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        *PARADO.lock().unwrap() = matches!(e, par::Event::Idled).then(Instant::now);
    }
}

impl Dispatch<ofe::ExtDataControlOfferV1, Mutex<Vec<String>>> for App {
    fn event(_: &mut Self, _: &ofe::ExtDataControlOfferV1, e: ofe::Event, tipos: &Mutex<Vec<String>>, _: &Connection, _: &QueueHandle<Self>) {
        if let ofe::Event::Offer { mime_type } = e {
            tipos.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<fon::ExtDataControlSourceV1, String> for App {
    fn event(_: &mut Self, s: &fon::ExtDataControlSourceV1, e: fon::Event, t: &String, _: &Connection, _: &QueueHandle<Self>) {
        match e {
            fon::Event::Send { fd, .. } => {
                let t = t.clone();
                let _ = std::thread::spawn(move || {
                    let _ = std::fs::File::from(fd).write_all(t.as_bytes());
                });
            }
            fon::Event::Cancelled => s.destroy(),
            _ => {}
        }
    }
}

impl Dispatch<dev::ExtDataControlDeviceV1, ()> for App {
    fn event(_: &mut Self, _: &dev::ExtDataControlDeviceV1, e: dev::Event, _: &(), conn: &Connection, _: &QueueHandle<Self>) {
        match e {
            dev::Event::Selection { id } => novo(id, conn),
            dev::Event::PrimarySelection { id: Some(o) } => o.destroy(),
            _ => {}
        }
    }
    event_created_child!(App, dev::ExtDataControlDeviceV1, [
        dev::EVT_DATA_OFFER_OPCODE => (ofe::ExtDataControlOfferV1, Mutex::default()),
    ]);
}

fn novo(o: Option<ofe::ExtDataControlOfferV1>, conn: &Connection) {
    let Some(o) = o else { return guarda(None, false) };
    let tipos = o.data::<Mutex<Vec<String>>>().map(|t| t.lock().unwrap().clone()).unwrap_or_default();
    let secreto = tipos.iter().any(|t| t == SEGREDO);
    // arquivos copiados também trazem os caminhos como texto: não é texto de verdade
    let tipo = TEXTOS.iter().find(|m| tipos.iter().any(|t| t == *m)).filter(|_| !tipos.iter().any(|t| t == "text/uri-list"));
    let cano = tipo.and_then(|m| {
        let (r, w) = std::io::pipe().ok()?;
        o.receive(m.to_string(), OwnedFd::from(w).as_fd());
        let _ = conn.flush();
        Some(OwnedFd::from(r))
    });
    o.destroy();
    match cano {
        // numa thread: a origem pode demorar, ou ser esta mesma conexão
        Some(r) => {
            let _ = std::thread::Builder::new().name("clip-ler".into()).spawn(move || {
                let mut b = Vec::new();
                let _ = std::fs::File::from(r).take(MAX).read_to_end(&mut b);
                guarda(Some(String::from_utf8_lossy(&b).replace("\r\n", "\n")).filter(|t| !t.is_empty()), secreto);
            });
        }
        None => guarda(None, secreto),
    }
}

fn guarda(t: Option<String>, secreto: bool) {
    let Some(c) = CLIP.get() else { return };
    let mudou = {
        let mut g = c.estado.lock().unwrap();
        let mudou = g.pronto && g.texto != t;
        (g.texto, g.secreto, g.pronto) = (t.clone(), secreto, true);
        mudou
    };
    c.mudou.notify_all();
    if let (Some(t), true, false, Some(f)) = (&t, mudou, secreto, AVISO.get()) {
        f(t);
    }
}

fn laco() -> Result<(), String> {
    fn txt(e: impl std::fmt::Display) -> String {
        e.to_string()
    }
    let conn = Connection::connect_to_env().map_err(txt)?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn).map_err(txt)?;
    let qh = queue.handle();
    let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).map_err(txt)?;
    if let Ok(p) = globals.bind::<pard::ExtIdleNotifierV1, _, _>(&qh, 1..=1, ()) {
        p.get_idle_notification(MINUTO.as_millis() as u32, &seat, &qh, ());
    }
    let man: man::ExtDataControlManagerV1 = globals.bind(&qh, 1..=1, ()).map_err(txt)?;
    let dev = man.get_data_device(&seat, &qh, ());
    // `clip()` pode ainda estar no get_or_init quando esta thread começa
    let c = loop {
        match CLIP.get() {
            Some(c) => break c,
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    };
    *c.ligacao.lock().unwrap() = Some(Ligacao { conn: conn.clone(), qh, man, dev });
    let mut app = App;
    queue.roundtrip(&mut app).map_err(txt)?;
    loop {
        queue.blocking_dispatch(&mut app).map_err(txt)?;
    }
}
