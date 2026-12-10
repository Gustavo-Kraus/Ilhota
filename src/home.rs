//! Home Assistant: botões de luzes/tomadas na aba Controles e aviso quando
//! tocam a campainha. Usa a API REST do HA com um token de longa duração
//! (Perfil › Segurança › Tokens de acesso de longa duração).

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::http;
use crate::platform::WM_APP;

pub const WM_HOME: u32 = WM_APP + 76;

#[derive(Clone, Debug, PartialEq)]
pub struct Entity {
    pub id: String,
    pub name: String,
    /// None = indisponível.
    pub on: Option<bool>,
}

impl Entity {
    pub fn domain(&self) -> &str {
        self.id.split('.').next().unwrap_or("")
    }
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub entities: Vec<Entity>,
    pub error: Option<String>,
    /// Campainha tocou (nome); a ilha consome.
    pub rang: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub url: String,
    pub token: String,
    pub entities: String,
    pub doorbell: String,
}

impl Settings {
    fn ready(&self) -> bool {
        !self.url.trim().is_empty() && !self.token.trim().is_empty()
    }
}

/// "light.sala, switch.tomada" → ids válidos.
pub fn ids(s: &str) -> Vec<String> {
    s.split([',', ';', ' ', '\n']).map(str::trim).map(|x| x.to_lowercase()).filter(|x| id_valido(x)).collect()
}

/// `dominio.objeto` só com [a-z0-9_]: barra, ? ou # mudariam o caminho da requisição.
fn id_valido(x: &str) -> bool {
    let mut p = x.split('.');
    match (p.next(), p.next(), p.next()) {
        (Some(d), Some(o), None) => [d, o].iter().all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')),
        _ => false,
    }
}

/// Base da URL sem barra no fim (aceita "homeassistant.local:8123").
pub fn base(url: &str) -> String {
    let u = url.trim().trim_end_matches('/');
    if u.starts_with("http://") || u.starts_with("https://") {
        return u.to_string();
    }
    // sem esquema: http só na rede local, para o token de longa duração não ir em texto puro
    let host = u.split(['/', ':']).next().unwrap_or("");
    let esquema = if rede_local(host) { "http" } else { "https" };
    format!("{esquema}://{u}")
}

/// Host de rede local: localhost, .local, nome sem ponto, 127., 10., 192.168. e 172.16-31.
fn rede_local(host: &str) -> bool {
    let h = host.to_lowercase();
    let faixa_172 = h.strip_prefix("172.").and_then(|r| r.split('.').next()?.parse::<u8>().ok()).is_some_and(|o| (16..=31).contains(&o));
    h == "localhost" || h.ends_with(".local") || !h.contains('.') || h.starts_with("127.") || h.starts_with("10.") || h.starts_with("192.168.") || faixa_172
}

/// Entidade a partir do JSON de /api/states/<id>.
pub fn entity_of(id: &str, j: &serde_json::Value) -> Entity {
    let state = j.get("state").and_then(|v| v.as_str()).unwrap_or("unavailable");
    let name = j.pointer("/attributes/friendly_name").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).map(|s| s.to_string()).unwrap_or_else(|| pretty(id));
    let on = match state {
        "on" | "open" | "playing" | "home" | "unlocked" => Some(true),
        "off" | "closed" | "idle" | "paused" | "standby" | "locked" | "not_home" => Some(false),
        _ => None,
    };
    Entity { id: id.to_string(), name, on }
}

/// "light.luz_da_sala" → "Luz da sala".
pub fn pretty(id: &str) -> String {
    let n = id.split('.').nth(1).unwrap_or(id).replace('_', " ");
    let mut c = n.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// A campainha tocou? `binary_sensor`/`input_boolean` ligando, ou entidade
/// `event.*` com horário novo (o estado do evento é a hora do último toque).
pub fn rang(old: Option<&str>, new: &str, id: &str) -> bool {
    let Some(old) = old else { return false };
    if old == new || matches!(new, "unavailable" | "unknown") {
        return false;
    }
    if id.starts_with("event.") {
        return true;
    }
    new == "on"
}

pub enum Cmd {
    Settings(Settings),
    Toggle(String),
}

pub struct Handle {
    tx: Sender<Cmd>,
    pub state: Arc<Mutex<State>>,
}

fn get_state(s: &Settings, id: &str) -> Result<serde_json::Value, String> {
    let auth = format!("Bearer {}", s.token.trim());
    let r = http::get(&format!("{}/api/states/{}", base(&s.url), id), &[("Authorization", &auth)])?;
    match r.status {
        200 => r.json().ok_or_else(|| "resposta estranha do Home Assistant".into()),
        401 => Err("Token do Home Assistant inválido".into()),
        404 => Ok(serde_json::json!({"state": "unavailable"})),
        n => Err(format!("Home Assistant respondeu {n}")),
    }
}

fn toggle(s: &Settings, id: &str) -> Result<(), String> {
    let auth = format!("Bearer {}", s.token.trim());
    let body = serde_json::json!({ "entity_id": id }).to_string();
    let r = http::request("POST", &format!("{}/api/services/homeassistant/toggle", base(&s.url)), &[("Authorization", &auth), ("Content-Type", "application/json")], body.as_bytes())?;
    if r.ok() { Ok(()) } else { Err(format!("Home Assistant respondeu {}", r.status)) }
}

/// Estado do laço da thread que sobrevive entre as voltas.
struct Laco {
    cfg: Settings,
    bell: Option<String>,
    next_full: Instant,
    /// Erro do último toggle e quando ocorreu.
    erro_toggle: Option<(String, Instant)>,
    /// Último toggle bem-sucedido: id, novo valor e quando.
    otimista: Option<(String, bool, Instant)>,
}

/// Trata um comando (toggle ou novas configurações) fora do laço de leitura.
fn trata(l: &mut Laco, c: Cmd, st: &Mutex<State>, post: &dyn Fn()) {
    match c {
        Cmd::Settings(s) => {
            if s.doorbell != l.cfg.doorbell {
                l.bell = None;
            }
            l.cfg = s;
            l.next_full = Instant::now();
        }
        Cmd::Toggle(id) => {
            // otimista: inverte já, confirma na próxima leitura
            let novo = {
                let mut s = st.lock().unwrap();
                s.entities.iter_mut().find(|e| e.id == id).and_then(|e| {
                    e.on = e.on.map(|o| !o);
                    e.on
                })
            };
            post();
            match toggle(&l.cfg, &id) {
                Ok(()) => {
                    if let Some(v) = novo {
                        l.otimista = Some((id, v, Instant::now()));
                    }
                }
                Err(e) => {
                    l.erro_toggle = Some((e.clone(), Instant::now()));
                    st.lock().unwrap().error = Some(e);
                    post();
                }
            }
            l.next_full = Instant::now() + Duration::from_millis(800);
        }
    }
}

impl Handle {
    pub fn start(hwnd: isize, settings: Settings) -> Handle {
        let (tx, rx) = channel::<Cmd>();
        let state = Arc::new(Mutex::new(State::default()));
        let st = state.clone();
        let _ = std::thread::Builder::new().name("home".into()).spawn(move || {
            let mut l = Laco { cfg: settings, bell: None, next_full: Instant::now(), erro_toggle: None, otimista: None };
            let post = || crate::platform::post(hwnd, WM_HOME, 0, 0);
            loop {
                if l.cfg.ready() {
                    // botões: a cada 15 s (ou logo depois de um clique)
                    if Instant::now() >= l.next_full {
                        l.next_full = Instant::now() + Duration::from_secs(15);
                        let mut list = Vec::new();
                        let mut err = None;
                        for id in ids(&l.cfg.entities) {
                            // comandos chegam no meio da leitura: não esperam o laço inteiro
                            while let Ok(c) = rx.try_recv() {
                                trata(&mut l, c, &st, &post);
                            }
                            match get_state(&l.cfg, &id) {
                                Ok(j) => list.push(entity_of(&id, &j)),
                                Err(e) => {
                                    err = Some(e);
                                    list.push(Entity { id: id.clone(), name: pretty(&id), on: None });
                                }
                            }
                        }
                        // erro de toggle recente segura a mensagem; toggle recente segura o valor otimista
                        let err = err.or_else(|| l.erro_toggle.as_ref().filter(|(_, t)| t.elapsed() < Duration::from_secs(5)).map(|(e, _)| e.clone()));
                        if let Some((oid, v, t)) = &l.otimista {
                            if t.elapsed() < Duration::from_secs(3) {
                                for e in list.iter_mut().filter(|e| &e.id == oid) {
                                    e.on = e.on.map(|_| *v);
                                }
                            }
                        }
                        let mut s = st.lock().unwrap();
                        if s.entities != list || s.error != err {
                            s.entities = list;
                            s.error = err;
                            drop(s);
                            post();
                        }
                    }
                    // campainha: a cada 2 s
                    if let Some(bell) = ids(&l.cfg.doorbell).into_iter().next() {
                        if let Ok(j) = get_state(&l.cfg, &bell) {
                            let now = j.get("state").and_then(|v| v.as_str()).unwrap_or("").to_string();
                            if rang(l.bell.as_deref(), &now, &bell) {
                                let name = entity_of(&bell, &j).name;
                                st.lock().unwrap().rang.push(name);
                                post();
                            }
                            l.bell = Some(now);
                        }
                    }
                } else if !st.lock().unwrap().entities.is_empty() {
                    *st.lock().unwrap() = State::default();
                    post();
                }
                let wait = if l.cfg.ready() && !l.cfg.doorbell.trim().is_empty() { 2 } else { 5 };
                match rx.recv_timeout(Duration::from_secs(wait)) {
                    Ok(c) => trata(&mut l, c, &st, &post),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Handle { tx, state }
    }

    pub fn set(&self, s: Settings) {
        let _ = self.tx.send(Cmd::Settings(s));
    }

    pub fn toggle(&self, id: &str) {
        let _ = self.tx.send(Cmd::Toggle(id.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_parsing() {
        assert_eq!(ids("light.sala, switch.tomada_pc;bogus  .x"), vec!["light.sala", "switch.tomada_pc"]);
        assert_eq!(base("homeassistant.local:8123/"), "http://homeassistant.local:8123");
        assert_eq!(base("https://casa.duckdns.org"), "https://casa.duckdns.org");
        // sem esquema: host remoto usa https; rede local continua em http
        assert_eq!(base("casa.duckdns.org"), "https://casa.duckdns.org");
        assert_eq!(base("192.168.0.10:8123"), "http://192.168.0.10:8123");
        assert_eq!(base("172.20.1.5:8123"), "http://172.20.1.5:8123");
        assert_eq!(base("172.40.1.5"), "https://172.40.1.5");
        // ids com barra, ? ou # são descartados
        assert_eq!(ids("light.a/../x, light.b?foo, light.ok"), vec!["light.ok"]);
        let e = entity_of("light.luz_da_sala", &serde_json::json!({"state": "on", "attributes": {}}));
        assert_eq!((e.name.as_str(), e.on, e.domain()), ("Luz da sala", Some(true), "light"));
        let e = entity_of("switch.x", &serde_json::json!({"state": "off", "attributes": {"friendly_name": "Tomada PC"}}));
        assert_eq!((e.name.as_str(), e.on), ("Tomada PC", Some(false)));
        assert_eq!(entity_of("switch.x", &serde_json::json!({"state": "unavailable"})).on, None);
        // campainha
        assert!(!rang(None, "on", "binary_sensor.campainha")); // primeira leitura não avisa
        assert!(rang(Some("off"), "on", "binary_sensor.campainha"));
        assert!(!rang(Some("on"), "off", "binary_sensor.campainha"));
        assert!(rang(Some("2026-12-04T10:00:00"), "2026-12-04T10:05:00", "event.campainha"));
        assert!(!rang(Some("2026-12-04T10:00:00"), "unavailable", "event.campainha"));
    }
}
