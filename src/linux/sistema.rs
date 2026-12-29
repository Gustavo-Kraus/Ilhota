//! Bluetooth (BlueZ), rede (NetworkManager), tomada (UPower) e notificações (Plasma), tudo
//! por avisos do D-Bus: parado, não gasta nada. Entra como filho de `sys.rs`.

use super::{Cmd, Event, Net, Notif, State, Sys, WM_SYS};
use crate::platform::post;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zbus::blocking::{Connection, MessageIterator, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue};

pub(crate) const NM: &str = "org.freedesktop.NetworkManager";
const NM_RAIZ: &str = "/org/freedesktop/NetworkManager";
type Objetos = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

impl Sys {
    pub fn start(_: isize, notifications: bool) -> Sys {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let s = Sys { tx: tx.clone(), state: state.clone() };
        let _ = std::thread::Builder::new().name("sys".into()).spawn(move || match Connection::system() {
            Ok(c) => rodar(&c, rx, tx, state, notifications),
            Err(e) => crate::log(&format!("sistema: sem D-Bus: {e}")),
        });
        s
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

pub(crate) fn proxy(c: &Connection, dest: &str, path: &str, iface: &str) -> zbus::Result<Proxy<'static>> {
    zbus::blocking::proxy::Builder::new(c)
        .destination(dest.to_owned())?
        .path(path.to_owned())?
        .interface(iface.to_owned())?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
}

/// Escuta os sinais de um serviço e manda `cmd` quando `serve` aceita (interface, campos).
fn escutar(c: &Connection, dono: &str, tx: Sender<Cmd>, serve: fn(&str, &HashMap<String, OwnedValue>) -> Option<Cmd>) {
    let regra = format!("type='signal',sender='{dono}',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged'");
    let Ok(regra) = zbus::MatchRule::try_from(regra.as_str()) else { return };
    let Ok(it) = MessageIterator::for_match_rule(regra.to_owned(), c, Some(256)) else { return };
    let _ = std::thread::Builder::new().name("sys-avisos".into()).spawn(move || {
        for m in it.flatten() {
            let b = m.body();
            let Ok((iface, mudou, _)) = b.deserialize::<(String, HashMap<String, OwnedValue>, Vec<String>)>() else { continue };
            if let Some(cmd) = serve(&iface, &mudou) {
                if tx.send(cmd).is_err() {
                    return;
                }
            }
        }
    });
}

fn rodar(c: &Connection, rx: Receiver<Cmd>, tx: Sender<Cmd>, state: Arc<Mutex<State>>, notificacoes: bool) {
    escutar(c, "org.bluez", tx.clone(), |i, m| {
        ((i == "org.bluez.Device1" && m.contains_key("Connected")) || (i == "org.bluez.Adapter1" && m.contains_key("Powered"))).then_some(Cmd::RefreshRadios)
    });
    escutar(c, NM, tx, |i, m| {
        (i == NM && ["WirelessEnabled", "PrimaryConnection", "State", "Connectivity"].iter().any(|k| m.contains_key(*k))).then_some(Cmd::RefreshNet)
    });
    tomada(c);
    ler_bt(c, &state, false);
    ler_rede(c, &state);
    let plasma = if notificacoes { ouvir_notificacoes(&state) } else { None };
    state.lock().unwrap().notif_access = plasma.is_some();
    post(0, WM_SYS, 0, 0);
    loop {
        // a força do Wi-Fi não avisa com calma: relê de minuto em minuto
        let primeiro = match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(c) => c,
            Err(RecvTimeoutError::Timeout) => Cmd::RefreshNet,
            Err(_) => return,
        };
        std::thread::sleep(Duration::from_millis(40));
        let mut lista = vec![primeiro];
        lista.extend(rx.try_iter());
        let (mut bt, mut rede) = (false, false);
        let antes = state.lock().unwrap().net.clone();
        let mut outro = false;
        for cmd in lista {
            match cmd {
                Cmd::RefreshRadios => bt = true,
                Cmd::RefreshNet => rede = true,
                Cmd::ToggleBt => {
                    let ligado = state.lock().unwrap().bt == Some(true);
                    if let Err(e) = alternar_bt(c, !ligado) {
                        crate::log(&format!("bluetooth: {e}"));
                    }
                    bt = true;
                }
                Cmd::ToggleWifi => {
                    let ligado = state.lock().unwrap().wifi == Some(true);
                    if let Err(e) = proxy(c, NM, NM_RAIZ, NM).and_then(|p| Ok(p.set_property("WirelessEnabled", !ligado)?)) {
                        crate::log(&format!("wi-fi: {e}"));
                    }
                    rede = true;
                    outro = true;
                }
                Cmd::RemoveNotif(id) => {
                    fechar(&plasma, id);
                    state.lock().unwrap().notifs.retain(|n| n.id != id);
                    outro = true;
                }
                Cmd::ClearNotifs => {
                    for n in std::mem::take(&mut state.lock().unwrap().notifs) {
                        fechar(&plasma, n.id);
                    }
                    outro = true;
                }
                _ => {}
            }
        }
        if bt {
            ler_bt(c, &state, true);
        }
        if rede {
            ler_rede(c, &state);
        }
        if bt || outro || state.lock().unwrap().net != antes {
            post(0, WM_SYS, 0, 0);
        }
    }
}

// ---------- Bluetooth ----------

fn objetos(c: &Connection) -> zbus::Result<Objetos> {
    proxy(c, "org.bluez", "/", "org.freedesktop.DBus.ObjectManager")?.call("GetManagedObjects", &())
}

fn sim(m: &HashMap<String, OwnedValue>, k: &str) -> bool {
    m.get(k).and_then(|v| bool::try_from(v).ok()).unwrap_or(false)
}

fn ler_bt(c: &Connection, state: &Mutex<State>, avisar: bool) {
    let objs = objetos(c).unwrap_or_default();
    let mut ligado = None;
    let mut novos = Vec::new();
    for (p, i) in &objs {
        if let Some(a) = i.get("org.bluez.Adapter1") {
            ligado = Some(ligado == Some(true) || sim(a, "Powered"));
        }
        if let Some(d) = i.get("org.bluez.Device1").filter(|d| sim(d, "Connected")) {
            let nome = d.get("Alias").and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default();
            novos.push((p.to_string(), nome));
        }
    }
    novos.sort();
    let mut st = state.lock().unwrap();
    if avisar {
        let velhos = std::mem::take(&mut st.bt_devices);
        let falta = |a: &[(String, String)], b: &[(String, String)]| a.iter().filter(|x| !b.iter().any(|y| y.0 == x.0)).map(|x| x.1.clone()).collect::<Vec<_>>();
        st.events.extend(falta(&novos, &velhos).into_iter().map(Event::BtConnected));
        st.events.extend(falta(&velhos, &novos).into_iter().map(Event::BtDisconnected));
    }
    st.bt = ligado;
    st.bt_devices = novos;
}

fn alternar_bt(c: &Connection, ligar: bool) -> zbus::Result<()> {
    if ligar {
        // desligado pelo modo avião: o BlueZ recusa até soltar a trava
        let _ = std::process::Command::new("rfkill").args(["unblock", "bluetooth"]).stderr(std::process::Stdio::null()).status();
    }
    for (p, _) in objetos(c)?.iter().filter(|(_, i)| i.contains_key("org.bluez.Adapter1")) {
        proxy(c, "org.bluez", p.as_str(), "org.bluez.Adapter1")?.set_property("Powered", ligar)?;
    }
    Ok(())
}

/// Bateria que o BlueZ conhece: (nome, %).
pub(crate) fn baterias_bt(c: &Connection) -> Vec<(String, u8)> {
    let objs = objetos(c).unwrap_or_default();
    objs.values()
        .filter_map(|i| {
            let d = i.get("org.bluez.Device1").filter(|d| sim(d, "Connected"))?;
            let p = i.get("org.bluez.Battery1")?.get("Percentage").and_then(|v| u8::try_from(v).ok())?;
            Some((d.get("Alias")?.downcast_ref::<String>().ok()?, p))
        })
        .collect()
}

// ---------- rede ----------

fn ler_rede(c: &Connection, state: &Mutex<State>) {
    let r = (|| -> zbus::Result<(Option<bool>, Net)> {
        let nm = proxy(c, NM, NM_RAIZ, NM)?;
        // sem placa Wi-Fi o botão some
        let mut tem = false;
        for d in nm.get_property::<Vec<OwnedObjectPath>>("Devices")? {
            tem |= proxy(c, NM, d.as_str(), "org.freedesktop.NetworkManager.Device")?.get_property::<u32>("DeviceType")? == 2;
        }
        let wifi = if tem { Some(nm.get_property("WirelessEnabled")?) } else { None };
        let ativa: OwnedObjectPath = nm.get_property("PrimaryConnection")?;
        if ativa.as_str() == "/" {
            return Ok((wifi, Net::default()));
        }
        let a = proxy(c, NM, ativa.as_str(), "org.freedesktop.NetworkManager.Connection.Active")?;
        let wlan = a.get_property::<String>("Type")? == "802-11-wireless";
        let bars = if wlan {
            a.get_property::<OwnedObjectPath>("SpecificObject").and_then(|ap| proxy(c, NM, ap.as_str(), "org.freedesktop.NetworkManager.AccessPoint")).and_then(|p| p.get_property::<u8>("Strength")).ok().map(barras)
        } else {
            None
        };
        // 2 = portal de login, 3 = limitada; 0 e 1 aparecem quando a checagem está desligada
        let internet = !matches!(nm.get_property::<u32>("Connectivity").unwrap_or(0), 2 | 3);
        Ok((wifi, Net { connected: true, internet, wlan, name: a.get_property("Id")?, bars }))
    })();
    match r {
        Ok((wifi, net)) => {
            let mut st = state.lock().unwrap();
            st.wifi = wifi;
            st.net = net;
        }
        Err(e) => {
            // sem NetworkManager não dá para saber: não anuncia "sem internet" à toa
            static UMA: std::sync::Once = std::sync::Once::new();
            UMA.call_once(|| crate::log(&format!("rede: {e}")));
            let mut st = state.lock().unwrap();
            if st.net == Net::default() {
                st.net = Net { connected: true, internet: true, ..Default::default() };
            }
        }
    }
}

/// Força (0..100) → barrinhas (0..5) como as do Windows.
fn barras(f: u8) -> u8 {
    match f {
        0..=9 => 1,
        10..=34 => 2,
        35..=54 => 3,
        55..=74 => 4,
        _ => 5,
    }
}

// ---------- tomada ----------

/// Ligou ou tirou o carregador: o mesmo aviso de energia do Windows.
fn tomada(c: &Connection) {
    let Ok(regra) = zbus::MatchRule::try_from("type='signal',sender='org.freedesktop.UPower',path='/org/freedesktop/UPower',interface='org.freedesktop.DBus.Properties'") else { return };
    let Ok(it) = MessageIterator::for_match_rule(regra.to_owned(), c, Some(16)) else { return };
    let _ = std::thread::Builder::new().name("tomada".into()).spawn(move || {
        for _ in it.flatten() {
            post(0, 0x0218, 0x000A, 0);
        }
    });
}

// ---------- notificações ----------

/// O Plasma chama este objeto a cada notificação nova, com o número que serve para fechá-la.
struct Vigia(Arc<Mutex<State>>);

#[zbus::interface(name = "org.kde.NotificationWatcher")]
impl Vigia {
    #[allow(clippy::too_many_arguments)]
    fn notify(&self, id: u32, app: String, _troca: u32, _icone: String, titulo: String, corpo: String, _acoes: Vec<String>, dicas: HashMap<String, OwnedValue>, _tempo: i32) {
        if app == "Ilhota" {
            return;
        }
        let n = Notif { id, app, title: limpo(&titulo), body: limpo(&corpo), time: crate::platform::filetime_now() };
        let mut st = self.0.lock().unwrap();
        let ja = st.notifs.iter().any(|x| x.id == id);
        st.notifs.retain(|x| x.id != id);
        if !sim(&dicas, "transient") {
            st.notifs.insert(0, n.clone());
            st.notifs.truncate(50);
        }
        // a que só mudou de texto (progresso de cópia, por exemplo) não avisa de novo
        if !ja {
            st.events.push_back(Event::Notification(n));
        }
        drop(st);
        post(0, WM_SYS, 0, 0);
    }

    fn close_notification(&self, id: u32) {
        // sumir da tela não é ser lida: fica na lista da ilha até limpar
        let _ = id;
    }
}

fn ouvir_notificacoes(state: &Arc<Mutex<State>>) -> Option<Connection> {
    let r = (|| -> zbus::Result<Connection> {
        let c = zbus::blocking::connection::Builder::session()?.serve_at("/NotificationWatcher", Vigia(state.clone()))?.build()?;
        proxy(&c, "org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.kde.NotificationManager")?.call_method("RegisterWatcher", &())?;
        Ok(c)
    })();
    r.map_err(|e| crate::log(&format!("notificações: {e}"))).ok()
}

fn fechar(c: &Option<Connection>, id: u32) {
    if let Some(c) = c {
        let _ = proxy(c, "org.freedesktop.Notifications", "/org/freedesktop/Notifications", "org.freedesktop.Notifications").and_then(|p| p.call_method("CloseNotification", &(id,)));
    }
}

/// O corpo pode vir com HTML simples.
fn limpo(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut resto = s.replace("<br>", " ").replace("<br/>", " ").replace('\n', " ");
    while let Some(i) = resto.find('<') {
        out.push_str(&resto[..i]);
        // "<3" e "a < b" não são marcação
        let marca = resto[i + 1..].starts_with(|c: char| c.is_ascii_alphabetic() || c == '/');
        match resto[i..].find('>').filter(|_| marca) {
            Some(f) => resto = resto[i + f + 1..].to_string(),
            None => {
                out.push('<');
                resto = resto[i + 1..].to_string();
            }
        }
    }
    out.push_str(&resto);
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&#39;", "'").replace("&apos;", "'").replace("&nbsp;", " ").replace("&amp;", "&").trim().to_string()
}

/// Tela do Plasma com desligar, reiniciar, suspender e sair: ela mesma pede a confirmação.
pub fn tela_de_energia() {
    chamar("org.kde.LogoutPrompt", "/LogoutPrompt", "org.kde.LogoutPrompt", "promptAll");
}

pub fn bloquear() {
    chamar("org.freedesktop.ScreenSaver", "/ScreenSaver", "org.freedesktop.ScreenSaver", "Lock");
}

/// Em outra thread: a tela pode demorar a responder.
fn chamar(dest: &'static str, path: &'static str, iface: &'static str, metodo: &'static str) {
    std::thread::spawn(move || {
        if let Err(e) = Connection::session().and_then(|c| c.call_method(Some(dest), path, Some(iface), metodo, &())) {
            crate::log(&format!("{metodo}: {e}"));
        }
    });
}

#[cfg(test)]
mod testes {
    #[test]
    fn corpo_sem_marcacao() {
        assert_eq!(super::limpo("<b>Ana</b> &amp; Rui:<br>oi <3"), "Ana & Rui: oi <3");
        assert_eq!(super::limpo("a < b > c"), "a < b > c");
        assert_eq!(super::limpo("&amp;lt;"), "&lt;");
        assert_eq!((super::barras(100), super::barras(40), super::barras(0)), (5, 3, 1));
    }
}
