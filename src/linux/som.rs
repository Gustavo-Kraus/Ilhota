//! Som e brilho no Linux, com a mesma cara do `audio.rs` do Windows.
//!
//! Volume pelo `pactl` (PipeWire e PulseAudio). Uma thread escuta `pactl subscribe`, relê só
//! quando algo muda e guarda tudo em memória: quem pergunta nunca espera um processo.
//! O brilho vem do KDE pelo D-Bus.

use super::w32::HWND;
use crate::platform::{post, WM_APP};
pub use crate::saidas::{choose, Output};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const WM_VOLUME: u32 = WM_APP + 10;
pub const WM_AUDIO_DEVICE: u32 = WM_APP + 11;
pub const WM_BRIGHTNESS: u32 = WM_APP + 12;

#[derive(Clone, Debug, PartialEq)]
struct Sessao {
    id: u32,
    /// Programa: binário em minúsculas ("spotify").
    chave: String,
    nome: String,
    vol: f32,
    mudo: bool,
}

#[derive(Clone, Default)]
struct Estado {
    /// Volume de verdade; o PulseAudio deixa passar de 100 %.
    vol: Option<(f32, bool)>,
    saida: String,
    mic_mudo: Option<bool>,
    apps: Vec<Sessao>,
    /// Programas gravando do microfone.
    gravando: Vec<String>,
}

static ESTADO: Mutex<Option<Estado>> = Mutex::new(None);
static LIGADA: AtomicBool = AtomicBool::new(false);

fn pactl(args: &[&str]) -> Command {
    let mut c = Command::new("pactl");
    c.args(args).env("LC_ALL", "C").stdin(Stdio::null()).stderr(Stdio::null());
    c
}

/// O filho morre junto com a Ilhota, mesmo se ela cair.
pub(super) fn morre_junto(c: &mut Command) -> &mut Command {
    unsafe {
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        })
    }
}

fn json(args: &[&str]) -> Option<Value> {
    let o = pactl(&[&["-f", "json"], args].concat()).stdout(Stdio::piped()).output().ok()?;
    serde_json::from_slice(&o.stdout).ok()
}

/// Maior canal, em 0..1 (65536 = 100 %).
fn volume(v: &Value) -> f32 {
    v["volume"].as_object().into_iter().flat_map(|m| m.values()).filter_map(|c| c["value"].as_f64()).fold(0.0, f64::max) as f32 / 65536.0
}

fn sessao(v: &Value) -> Option<Sessao> {
    let p = &v["properties"];
    let t = |k: &str| p[k].as_str().filter(|s| !s.is_empty());
    // o medidor da própria Ilhota e os sons do sistema ficam de fora
    if t("media.role") == Some("event") || t("application.name").is_some_and(|n| n.starts_with("ilhota")) {
        return None;
    }
    let bin = t("application.process.binary").or(t("application.name")).or(t("node.name"))?;
    let nome = t("application.name").unwrap_or(bin);
    let mut c = nome.chars();
    let nome = c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str())?;
    Some(Sessao { id: v["index"].as_u64()? as u32, chave: bin.to_lowercase(), nome, vol: volume(v), mudo: v["mute"].as_bool().unwrap_or(false) })
}

fn ler() -> Option<Estado> {
    let info = json(&["info"])?;
    let (saida, mic) = (info["default_sink_name"].as_str()?.to_string(), info["default_source_name"].as_str().unwrap_or("").to_string());
    let lista = |o: &str| json(&["list", o]).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let sinks = lista("sinks");
    let fontes = lista("sources");
    let vol = sinks.iter().find(|s| s["name"] == saida.as_str()).map(|s| (volume(s), s["mute"].as_bool().unwrap_or(false)));
    let mic_mudo = fontes.iter().find(|s| s["name"] == mic.as_str() && !mic.ends_with(".monitor")).and_then(|s| s["mute"].as_bool());
    let monitores: Vec<u64> = fontes.iter().filter(|s| s["name"].as_str().is_some_and(|n| n.ends_with(".monitor"))).filter_map(|s| s["index"].as_u64()).collect();
    let mut gravando: Vec<String> = lista("source-outputs")
        .iter()
        .filter(|s| !s["corked"].as_bool().unwrap_or(false) && !s["source"].as_u64().is_some_and(|i| monitores.contains(&i)))
        .filter_map(sessao)
        .map(|s| s.nome)
        .collect();
    gravando.sort();
    gravando.dedup();
    Some(Estado { vol, saida, mic_mudo, apps: lista("sink-inputs").iter().filter_map(sessao).collect(), gravando })
}

/// Relê e avisa a ilha só do que mudou.
fn reler(avisar: bool) {
    let Some(novo) = ler() else { return };
    let velho = ESTADO.lock().unwrap().replace(novo.clone());
    if !avisar {
        return;
    }
    let v = velho.unwrap_or_default();
    if v.saida != novo.saida {
        post(0, WM_AUDIO_DEVICE, 0, 0);
    } else if v.vol != novo.vol {
        if let Some((n, m)) = novo.vol {
            post(0, WM_VOLUME, (n.min(1.0) * 1000.0).round() as usize, m as isize);
        }
    }
    if v.gravando != novo.gravando {
        super::privacidade::mudou();
    }
}

/// A thread que escuta. Sem `pactl` (ou com o servidor fora) tenta de novo sem pressa.
pub(super) fn ligar() {
    if LIGADA.swap(true, Relaxed) {
        return;
    }
    reler(false);
    let _ = std::thread::Builder::new().name("som".into()).spawn(|| {
        let mut espera = 2;
        loop {
            if let Ok(mut f) = morre_junto(pactl(&["subscribe"]).stdout(Stdio::piped())).spawn() {
                reler(true);
                let (tx, rx) = channel();
                let saida = f.stdout.take();
                // lê sem parar e junta as rajadas (arrastar o volume manda dezenas por segundo)
                let t = std::thread::spawn(move || {
                    for l in BufReader::new(saida.unwrap()).lines().map_while(Result::ok) {
                        // 'client' muda a cada pactl nosso: escutar isso viraria um laço
                        if ["on sink", "on source", "on server"].iter().any(|k| l.contains(k)) && tx.send(()).is_err() {
                            break;
                        }
                    }
                });
                while rx.recv().is_ok() {
                    espera = 2;
                    std::thread::sleep(Duration::from_millis(30));
                    while rx.try_recv().is_ok() {}
                    reler(true);
                }
                let _ = f.kill();
                let _ = f.wait();
                let _ = t.join();
            }
            std::thread::sleep(Duration::from_secs(espera));
            espera = (espera * 2).min(60);
        }
    });
}

/// Pedidos em fila, numa thread: dois ajustes seguidos do mesmo volume viram um.
fn mandar(args: Vec<String>) {
    static FILA: OnceLock<Sender<Vec<String>>> = OnceLock::new();
    let tx = FILA.get_or_init(|| {
        let (tx, rx) = channel::<Vec<String>>();
        let _ = std::thread::Builder::new().name("som-ajuste".into()).spawn(move || {
            while let Ok(a) = rx.recv() {
                let mut fila = vec![a];
                while let Ok(a) = rx.try_recv() {
                    // mesmo comando no mesmo alvo: vale o último
                    if fila.last().is_some_and(|u| u[..2] == a[..2]) && a[0].ends_with("volume") {
                        fila.pop();
                    }
                    fila.push(a);
                }
                for a in fila {
                    let _ = pactl(&a.iter().map(String::as_str).collect::<Vec<_>>()).stdout(Stdio::null()).status();
                }
            }
        });
        tx
    });
    let _ = tx.send(args);
}

fn pct(v: f32) -> String {
    format!("{}%", (v * 100.0).round() as i32)
}

/// Passo de 2 % como no Windows. Quem já passou de 100 % só desce.
fn passo(v: f32, delta: f32) -> f32 {
    (((v + delta) * 50.0).round() / 50.0).clamp(0.0, v.max(1.0))
}

/// "Spotify.exe", "org.mozilla.firefox", "Discord" → o programa desta sessão?
fn casa(s: &Sessao, app: &str) -> bool {
    let a = app.to_lowercase();
    let a = a.trim_end_matches(".exe");
    let fim = a.rsplit(['.', '/']).next().unwrap_or(a);
    let nome = s.nome.to_lowercase();
    !fim.is_empty() && [a, fim].iter().any(|k| s.chave == *k || nome == *k || s.chave.starts_with(&format!("{k}-")) || nome.starts_with(&format!("{k} ")))
}

pub struct Audio;

impl Audio {
    pub fn new(_: HWND) -> Result<Audio, String> {
        ligar();
        ESTADO.lock().unwrap().is_some().then_some(Audio).ok_or_else(|| "sem pactl (pacote libpulse) ou sem servidor de som".into())
    }

    fn com<R>(f: impl FnOnce(&mut Estado) -> R) -> Option<R> {
        ESTADO.lock().unwrap().as_mut().map(f)
    }

    /// A saída nova já foi lida pela thread.
    pub fn rebind(&mut self) {}

    pub fn peaks(&self) -> (f32, f32) {
        SAIDA.pico(None)
    }

    pub fn get(&self) -> Option<(f32, bool)> {
        Self::com(|e| e.vol).flatten().map(|(v, m)| (v.min(1.0), m))
    }

    fn poe(&self, v: f32, mudo: bool, antes: (f32, bool)) {
        Self::com(|e| e.vol = Some((v, mudo)));
        mandar(vec!["set-sink-volume".into(), "@DEFAULT_SINK@".into(), pct(v)]);
        if mudo != antes.1 {
            mandar(vec!["set-sink-mute".into(), "@DEFAULT_SINK@".into(), (mudo as u8).to_string()]);
        }
    }

    pub fn change(&self, delta: f32) {
        if let Some((v, m)) = Self::com(|e| e.vol).flatten() {
            self.poe(passo(v, delta), m && delta <= 0.0, (v, m));
        }
    }

    pub fn set(&self, v: f32) {
        if let Some(a) = Self::com(|e| e.vol).flatten() {
            self.poe(v.clamp(0.0, 1.0), false, a);
        }
    }

    pub fn toggle_mute(&self) {
        if let Some((v, m)) = Self::com(|e| e.vol).flatten() {
            Self::com(|e| e.vol = Some((v, !m)));
            mandar(vec!["set-sink-mute".into(), "@DEFAULT_SINK@".into(), (!m as u8).to_string()]);
        }
    }

    /// Muda o volume só do app; `None` se ele não tem som aberto.
    pub fn change_app(&self, app: &str, delta: f32) -> Option<(f32, bool)> {
        let mut fora = Vec::new();
        let r = Self::com(|e| {
            let mut alvo = None;
            let mut r = None;
            for s in e.apps.iter_mut().filter(|s| casa(s, app)) {
                // todas as sessões do app vão para o mesmo valor
                let v = *alvo.get_or_insert(passo(s.vol, delta));
                if delta != 0.0 {
                    fora.push((s.id, Some(v), (s.mudo && delta > 0.0).then_some(false)));
                    s.mudo &= delta < 0.0;
                    s.vol = v;
                }
                r = Some((v.min(1.0), s.mudo));
            }
            r
        })?;
        fora.into_iter().for_each(sessao_para);
        r
    }

    /// Nível do som do app agora; `None` = não tem som aberto.
    pub fn app_peak(&self, app: &str) -> Option<f32> {
        let id = Self::com(|e| e.apps.iter().find(|s| casa(s, app)).map(|s| s.id)).flatten()?;
        let (l, r) = DO_APP.pico(Some(id));
        Some(l.max(r))
    }

    /// (chave, nome, volume, mudo), um por programa.
    pub fn app_sessions(&self) -> Vec<(String, String, f32, bool)> {
        let mut out: Vec<(String, String, f32, bool)> = Vec::new();
        for s in Self::com(|e| e.apps.clone()).unwrap_or_default() {
            if !out.iter().any(|(k, ..)| *k == s.chave) {
                out.push((s.chave, s.nome, s.vol.min(1.0), s.mudo));
            }
        }
        out.sort_by_key(|a| a.1.to_lowercase());
        out
    }

    pub fn set_app(&self, chave: &str, volume: Option<f32>, inverter: bool) {
        let mut fora = Vec::new();
        Self::com(|e| {
            let mut para = None;
            for s in e.apps.iter_mut().filter(|s| s.chave == chave) {
                if let Some(v) = volume {
                    s.vol = v.clamp(0.0, 1.0);
                    fora.push((s.id, Some(s.vol), s.mudo.then_some(false)));
                    s.mudo = false;
                }
                if inverter {
                    s.mudo = *para.get_or_insert(!s.mudo);
                    fora.push((s.id, None, Some(s.mudo)));
                }
            }
        });
        fora.into_iter().for_each(sessao_para);
    }
}

fn sessao_para((id, vol, mudo): (u32, Option<f32>, Option<bool>)) {
    if let Some(v) = vol {
        mandar(vec!["set-sink-input-volume".into(), id.to_string(), pct(v)]);
    }
    if let Some(m) = mudo {
        mandar(vec!["set-sink-input-mute".into(), id.to_string(), (m as u8).to_string()]);
    }
}

// ---------- medidor (equalizador da ilha) ----------

/// Mede o som que está saindo com o `parec`. Só roda enquanto alguém pergunta: 2 s sem
/// pergunta e o processo acaba.
struct Medidor {
    niveis: AtomicU64,
    pedido: AtomicU64,
    /// Sessão medida + 1 (0 = saída padrão).
    alvo: AtomicU32,
    vivo: AtomicBool,
}

static SAIDA: Medidor = Medidor::novo();
static DO_APP: Medidor = Medidor::novo();

fn agora_ms() -> u64 {
    static T0: OnceLock<std::time::Instant> = OnceLock::new();
    T0.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

impl Medidor {
    const fn novo() -> Medidor {
        Medidor { niveis: AtomicU64::new(0), pedido: AtomicU64::new(0), alvo: AtomicU32::new(0), vivo: AtomicBool::new(false) }
    }

    fn pico(&'static self, sessao: Option<u32>) -> (f32, f32) {
        self.pedido.store(agora_ms(), Relaxed);
        self.alvo.store(sessao.map_or(0, |s| s + 1), Relaxed);
        if !self.vivo.swap(true, Relaxed) {
            let _ = std::thread::Builder::new().name("medidor".into()).spawn(move || {
                self.medir();
                self.niveis.store(0, Relaxed);
                self.vivo.store(false, Relaxed);
            });
        }
        let n = self.niveis.load(Relaxed);
        (f32::from_bits((n >> 32) as u32), f32::from_bits(n as u32))
    }

    fn medir(&self) {
        let alvo = self.alvo.load(Relaxed);
        let mut c = Command::new("parec");
        c.args(["--raw", "--format=s16le", "--rate=8000", "--channels=2", "--latency-msec=20", "--client-name=ilhota-medidor", "--property=application.name=ilhota-medidor", "--property=node.dont-move=false"]);
        match alvo {
            0 => c.arg("--device=@DEFAULT_MONITOR@"),
            n => c.arg(format!("--monitor-stream={}", n - 1)),
        };
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let Ok(mut f) = morre_junto(&mut c).spawn() else {
            // sem parec: não tenta de novo a cada quadro
            std::thread::sleep(Duration::from_secs(30));
            return;
        };
        let mut cano = f.stdout.take().unwrap();
        let mut b = [0u8; 640]; // 20 ms
        while self.alvo.load(Relaxed) == alvo && agora_ms().saturating_sub(self.pedido.load(Relaxed)) < 2000 && cano.read_exact(&mut b).is_ok() {
            let (mut l, mut r) = (0u16, 0u16);
            for q in b.chunks_exact(4) {
                l = l.max(i16::from_le_bytes([q[0], q[1]]).unsigned_abs());
                r = r.max(i16::from_le_bytes([q[2], q[3]]).unsigned_abs());
            }
            let f = |v: u16| (v as f32 / 32768.0).to_bits() as u64;
            self.niveis.store(f(l) << 32 | f(r), Relaxed);
        }
        let _ = f.kill();
        let _ = f.wait();
    }
}

// ---------- microfone e saídas ----------

/// Microfone padrão: `Some(mudo)`. Com `toggle`, inverte antes.
pub fn mic_mute(toggle: bool) -> Option<bool> {
    ligar();
    let m = Audio::com(|e| {
        if toggle {
            e.mic_mudo = e.mic_mudo.map(|m| !m);
        }
        e.mic_mudo
    })??;
    if toggle {
        mandar(vec!["set-source-mute".into(), "@DEFAULT_SOURCE@".into(), (m as u8).to_string()]);
    }
    Some(m)
}

/// Programas gravando do microfone agora.
pub(super) fn gravando() -> Vec<String> {
    Audio::com(|e| e.gravando.clone()).unwrap_or_default()
}

fn aparelhos(tipo: &str, padrao: &str) -> Vec<Output> {
    let def = json(&["info"]).and_then(|i| i[padrao].as_str().map(String::from)).unwrap_or_default();
    let l = json(&["list", tipo]).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    l.iter()
        .filter_map(|s| {
            let id = s["name"].as_str().filter(|n| !n.ends_with(".monitor"))?.to_string();
            Some(Output { default: id == def, name: s["description"].as_str().unwrap_or(&id).to_string(), id })
        })
        .collect()
}

pub fn outputs() -> Vec<Output> {
    aparelhos("sinks", "default_sink_name")
}

pub fn inputs() -> Vec<Output> {
    aparelhos("sources", "default_source_name")
}

/// Saída padrão, levando junto o que já está tocando (o PipeWire move sozinho; o PulseAudio, não).
pub fn set_output(id: &str) -> bool {
    let ok = pactl(&["set-default-sink", id]).stdout(Stdio::null()).status().is_ok_and(|s| s.success());
    if ok {
        for s in Audio::com(|e| e.apps.clone()).unwrap_or_default() {
            mandar(vec!["move-sink-input".into(), s.id.to_string(), id.into()]);
        }
    }
    ok
}

// ---------- brilho ----------

const BRILHO: &str = "org.kde.ScreenBrightness";

fn tela(c: &zbus::blocking::Connection) -> Option<zbus::blocking::Proxy<'static>> {
    let raiz = zbus::blocking::Proxy::new(c, BRILHO, "/org/kde/ScreenBrightness", BRILHO).ok()?;
    let nomes: Vec<String> = raiz.get_property("DisplaysDBusNames").ok()?;
    zbus::blocking::Proxy::new(c, BRILHO, format!("/org/kde/ScreenBrightness/{}", nomes.first()?), "org.kde.ScreenBrightness.Display").ok()
}

/// O som curto de aviso (fim do foco, do timer), pelo tema de sons do sistema.
pub fn campainha() {
    const SONS: [&str; 3] = ["/usr/share/sounds/ocean/stereo/completion-success.oga", "/usr/share/sounds/freedesktop/stereo/complete.oga", "/usr/share/sounds/oxygen/stereo/completion-success.ogg"];
    if let Some(s) = SONS.iter().find(|s| std::path::Path::new(s).exists()) {
        let _ = std::thread::Builder::new().name("som".into()).spawn(move || {
            let _ = std::process::Command::new("pw-play").arg(s).status();
        });
    }
}

pub fn brightness_supported() -> bool {
    zbus::blocking::Connection::session().ok().and_then(|c| tela(&c)).is_some()
}

/// Avisa quando o brilho muda. Uma thread só, dormindo entre os avisos.
pub fn watch_brightness(_: HWND) {
    static INICIADA: AtomicBool = AtomicBool::new(false);
    if INICIADA.swap(true, Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("brilho".into()).spawn(|| {
        let r = (|| -> Option<()> {
            let c = zbus::blocking::Connection::session().ok()?;
            let max: i32 = tela(&c)?.get_property("MaxBrightness").ok()?;
            let raiz = zbus::blocking::Proxy::new(&c, BRILHO, "/org/kde/ScreenBrightness", BRILHO).ok()?;
            for m in raiz.receive_signal("BrightnessChanged").ok()? {
                let Ok((_, v, _, _)) = m.body().deserialize::<(String, i32, String, String)>() else { continue };
                post(0, WM_BRIGHTNESS, (v.max(0) * 100 / max.max(1)) as usize, 0);
            }
            Some(())
        })();
        if r.is_none() {
            crate::log("brilho: o KDE não informa o brilho desta tela");
        }
    });
}

#[cfg(test)]
mod testes {
    use super::*;

    fn s(chave: &str, nome: &str) -> Sessao {
        Sessao { id: 1, chave: chave.into(), nome: nome.into(), vol: 0.5, mudo: false }
    }

    #[test]
    fn acha_o_programa_e_anda_em_passos() {
        assert!(casa(&s("spotify", "Spotify"), "Spotify"));
        assert!(casa(&s("firefox", "Firefox"), "org.mozilla.firefox"));
        assert!(casa(&s("discord", "WEBRTC VoiceEngine"), "Discord"));
        assert!(!casa(&s("chrome", "Chromium"), "Discord"));
        assert_eq!(passo(0.5, 0.02), 0.52);
        assert_eq!(passo(0.99, 0.02), 1.0);
        assert_eq!(passo(1.5, 0.02), 1.5); // passou de 100 % por fora: não sobe mais
        assert_eq!(passo(1.5, -0.02), 1.48);
    }

    #[test]
    fn le_a_sessao_do_pactl() {
        let v: Value = serde_json::from_str(r#"{"index":7,"mute":false,"volume":{"front-left":{"value":32768},"front-right":{"value":16384}},"properties":{"application.name":"spotify","application.process.binary":"spotify"}}"#).unwrap();
        assert_eq!(sessao(&v), Some(Sessao { id: 7, chave: "spotify".into(), nome: "Spotify".into(), vol: 0.5, mudo: false }));
    }

    #[test]
    #[ignore]
    fn vivo() {
        let a = Audio::new(HWND::default()).unwrap();
        println!("volume {:?} · mic mudo {:?} · gravando {:?}", a.get(), mic_mute(false), gravando());
        println!("apps {:?}\nsaídas {:?}\nmics {:?}\nbrilho {}", a.app_sessions(), outputs(), inputs(), brightness_supported());
        for _ in 0..5 {
            println!("pico {:?}", a.peaks());
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}
