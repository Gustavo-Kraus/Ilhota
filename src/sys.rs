//! Bluetooth, rede e notificações. Uma thread MTA; tudo chega por evento do
//! Windows (rádios, DeviceWatcher, NetworkStatusChanged, central de notificações).

use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

#[cfg(windows)]
use windows::core::{Result, HSTRING};
#[cfg(windows)]
use windows::Devices::Bluetooth::{BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
#[cfg(windows)]
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationUpdate, DeviceWatcher};
#[cfg(windows)]
use windows::Devices::Radios::{Radio, RadioKind, RadioState};
#[cfg(windows)]
use windows::Foundation::TypedEventHandler;
#[cfg(windows)]
use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation, NetworkStatusChangedEventHandler};
#[cfg(windows)]
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
#[cfg(windows)]
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE};
#[cfg(windows)]
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
#[cfg(windows)]
use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};
use crate::platform::WM_APP;

pub const WM_SYS: u32 = WM_APP + 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notif {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    /// 100 ns desde 1601 (UTC).
    pub time: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    pub connected: bool,
    pub internet: bool,
    pub wlan: bool,
    pub name: String,
    pub bars: Option<u8>,
}

#[derive(Clone, Debug)]
pub enum Event {
    BtConnected(String),
    BtDisconnected(String),
    Notification(Notif),
}

#[derive(Clone, Default)]
pub struct State {
    /// `None` = não existe rádio desse tipo no PC.
    pub bt: Option<bool>,
    pub wifi: Option<bool>,
    /// (id, nome) dos aparelhos Bluetooth conectados.
    pub bt_devices: Vec<(String, String)>,
    pub net: Net,
    pub notif_access: bool,
    /// Mais nova primeiro.
    pub notifs: Vec<Notif>,
    /// Avisos para a ilha mostrar (aparelho conectou, notificação nova).
    pub events: VecDeque<Event>,
}

pub enum Cmd {
    ToggleBt,
    ToggleWifi,
    RemoveNotif(u32),
    ClearNotifs,
    RefreshRadios,
    RefreshNet,
    RefreshNotifs,
    BtAdded(String, String),
    BtRemoved(String),
    BtReady,
}

#[derive(Clone)]
pub struct Sys {
    tx: Sender<Cmd>,
    pub state: Arc<Mutex<State>>,
}

#[cfg(target_os = "linux")]
#[path = "linux/sistema.rs"]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{bloquear, tela_de_energia};
#[cfg(target_os = "linux")]
pub(crate) use linux::{baterias_bt, proxy};

#[cfg(windows)]
impl Sys {
    pub fn start(hwnd: isize, notifications: bool) -> Sys {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let s = Sys { tx: tx.clone(), state: state.clone() };
        let raw = hwnd;
        let _ = std::thread::Builder::new().name("sys".into()).spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            run(rx, tx, state, raw, notifications);
        });
        s
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

#[cfg(windows)]
fn post(hwnd: isize) {
    crate::platform::post(hwnd, WM_SYS, 0, 0);
}

#[cfg(windows)]
struct Ctx {
    radios: Vec<Radio>,
    _watchers: Vec<DeviceWatcher>,
    listener: Option<UserNotificationListener>,
    seen: HashSet<u32>,
    /// Observadores de Bluetooth que ainda não terminaram a leitura inicial.
    /// Enquanto houver algum, aparelhos "novos" são os que já estavam ligados: sem aviso.
    bt_pending: usize,
}

#[cfg(windows)]
fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>, state: Arc<Mutex<State>>, hwnd: isize, notifications: bool) {
    let mut ctx = Ctx { radios: Vec::new(), _watchers: Vec::new(), listener: None, seen: HashSet::new(), bt_pending: 0 };

    // rádios (Bluetooth / Wi-Fi)
    if let Ok(list) = Radio::RequestAccessAsync().and_then(|op| op.get()).and_then(|_| Radio::GetRadiosAsync()).and_then(|op| op.get()) {
        for r in list {
            let t = tx.clone();
            let _ = r.StateChanged(&TypedEventHandler::new(move |_, _| {
                let _ = t.send(Cmd::RefreshRadios);
                Ok(())
            }));
            ctx.radios.push(r);
        }
    }
    refresh_radios(&ctx, &state);

    // aparelhos Bluetooth conectados (clássico e LE)
    let selectors = [
        BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected),
        BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected),
    ];
    for sel in selectors.into_iter().flatten() {
        if let Ok(w) = watch_devices(&sel, &tx) {
            ctx._watchers.push(w);
            ctx.bt_pending += 1;
        }
    }

    // rede
    {
        let t = tx.clone();
        let _ = NetworkInformation::NetworkStatusChanged(&NetworkStatusChangedEventHandler::new(move |_| {
            let _ = t.send(Cmd::RefreshNet);
            Ok(())
        }));
    }
    refresh_net(&state);

    // notificações
    if notifications {
        if let Ok(l) = UserNotificationListener::Current() {
            let ok = l.GetAccessStatus().map(|s| s == UserNotificationListenerAccessStatus::Allowed).unwrap_or(false)
                || l.RequestAccessAsync().and_then(|op| op.get()).map(|s| s == UserNotificationListenerAccessStatus::Allowed).unwrap_or(false);
            state.lock().unwrap().notif_access = ok;
            if ok {
                let t = tx.clone();
                let _ = l.NotificationChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = t.send(Cmd::RefreshNotifs);
                    Ok(())
                }));
                // Apps fora da Store nem sempre recebem esse evento (às vezes o registro
                // "funciona" e ele nunca chega). Por garantia, observa também o banco de
                // notificações do Windows; refreshes repetidos são juntados no loop.
                watch_notification_db(tx.clone());
                ctx.listener = Some(l);
                refresh_notifs(&mut ctx, &state, false);
            }
        }
    }
    post(hwnd);

    while let Ok(first) = rx.recv() {
        // junta rajadas; comandos do usuário sempre executam
        let mut cmds = vec![first];
        while let Ok(c) = rx.try_recv() {
            cmds.push(c);
        }
        let (mut radios, mut net, mut notifs) = (false, false, false);
        for c in cmds {
            match c {
                Cmd::RefreshRadios => radios = true,
                Cmd::RefreshNet => net = true,
                Cmd::RefreshNotifs => notifs = true,
                Cmd::ToggleBt => toggle(&ctx, RadioKind::Bluetooth),
                Cmd::ToggleWifi => toggle(&ctx, RadioKind::WiFi),
                Cmd::RemoveNotif(id) => {
                    if let Some(l) = &ctx.listener {
                        let _ = l.RemoveNotification(id);
                    }
                    notifs = true;
                }
                Cmd::ClearNotifs => {
                    if let Some(l) = &ctx.listener {
                        let _ = l.ClearNotifications();
                    }
                    notifs = true;
                }
                Cmd::BtAdded(id, name) => {
                    let mut st = state.lock().unwrap();
                    if !st.bt_devices.iter().any(|(i, _)| *i == id) {
                        st.bt_devices.push((id, name.clone()));
                        if ctx.bt_pending == 0 {
                            st.events.push_back(Event::BtConnected(name));
                        }
                    }
                }
                Cmd::BtRemoved(id) => {
                    let mut st = state.lock().unwrap();
                    if let Some(pos) = st.bt_devices.iter().position(|(i, _)| *i == id) {
                        let (_, name) = st.bt_devices.remove(pos);
                        if ctx.bt_pending == 0 {
                            st.events.push_back(Event::BtDisconnected(name));
                        }
                    }
                }
                Cmd::BtReady => ctx.bt_pending = ctx.bt_pending.saturating_sub(1),
            }
        }
        if radios {
            refresh_radios(&ctx, &state);
        }
        if net {
            refresh_net(&state);
        }
        if notifs {
            refresh_notifs(&mut ctx, &state, true);
        }
        post(hwnd);
    }
}

#[cfg(windows)]
fn watch_devices(selector: &HSTRING, tx: &Sender<Cmd>) -> Result<DeviceWatcher> {
    let w = DeviceInformation::CreateWatcherAqsFilter(selector)?;
    let t = tx.clone();
    w.Added(&TypedEventHandler::<DeviceWatcher, DeviceInformation>::new(move |_, info| {
        if let Some(i) = info.as_ref() {
            let _ = t.send(Cmd::BtAdded(i.Id()?.to_string(), i.Name()?.to_string()));
        }
        Ok(())
    }))?;
    let t = tx.clone();
    w.Removed(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(move |_, upd| {
        if let Some(u) = upd.as_ref() {
            let _ = t.send(Cmd::BtRemoved(u.Id()?.to_string()));
        }
        Ok(())
    }))?;
    w.Updated(&TypedEventHandler::<DeviceWatcher, DeviceInformationUpdate>::new(|_, _| Ok(())))?;
    let t = tx.clone();
    w.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
        let _ = t.send(Cmd::BtReady);
        Ok(())
    }))?;
    w.Start()?;
    Ok(w)
}

#[cfg(windows)]
fn refresh_radios(ctx: &Ctx, state: &Arc<Mutex<State>>) {
    let get = |kind: RadioKind| {
        ctx.radios.iter().find(|r| r.Kind().ok() == Some(kind)).map(|r| r.State().ok() == Some(RadioState::On))
    };
    let mut st = state.lock().unwrap();
    st.bt = get(RadioKind::Bluetooth);
    st.wifi = get(RadioKind::WiFi);
    if st.bt == Some(false) {
        st.bt_devices.clear();
    }
}

#[cfg(windows)]
fn toggle(ctx: &Ctx, kind: RadioKind) {
    if let Some(r) = ctx.radios.iter().find(|r| r.Kind().ok() == Some(kind)) {
        let on = r.State().ok() == Some(RadioState::On);
        let _ = r.SetStateAsync(if on { RadioState::Off } else { RadioState::On }).and_then(|op| op.get());
    }
}

#[cfg(windows)]
fn refresh_net(state: &Arc<Mutex<State>>) {
    let net = read_net().unwrap_or_default();
    state.lock().unwrap().net = net;
}

#[cfg(windows)]
fn read_net() -> Result<Net> {
    let p = NetworkInformation::GetInternetConnectionProfile()?;
    let level = p.GetNetworkConnectivityLevel()?;
    let wlan = p.IsWlanConnectionProfile().unwrap_or(false);
    let mut name = p.ProfileName().map(|h| h.to_string()).unwrap_or_default();
    if wlan {
        if let Ok(ssid) = p.WlanConnectionProfileDetails().and_then(|d| d.GetConnectedSsid()) {
            name = ssid.to_string();
        }
    }
    let bars = p.GetSignalBars().ok().and_then(|r| r.Value().ok());
    Ok(Net {
        connected: level != NetworkConnectivityLevel::None,
        internet: level == NetworkConnectivityLevel::InternetAccess,
        wlan,
        name,
        bars,
    })
}

#[cfg(windows)]
fn read_notif(n: &UserNotification) -> Result<Notif> {
    let id = n.Id()?;
    let app = n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|h| h.to_string()).unwrap_or_default();
    let time = n.CreationTime().map(|t| t.UniversalTime).unwrap_or(0);
    let binding = n.Notification()?.Visual()?.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
    let texts: Vec<String> = binding.GetTextElements()?.into_iter().filter_map(|t| t.Text().ok()).map(|h| h.to_string()).collect();
    let title = texts.first().cloned().unwrap_or_default();
    let body = texts.iter().skip(1).cloned().collect::<Vec<_>>().join(" ");
    Ok(Notif { id, app, title, body, time })
}

#[cfg(windows)]
fn refresh_notifs(ctx: &mut Ctx, state: &Arc<Mutex<State>>, announce: bool) {
    let Some(l) = &ctx.listener else { return };
    let Ok(list) = l.GetNotificationsAsync(NotificationKinds::Toast).and_then(|op| op.get()) else { return };
    let mut all: Vec<Notif> = list.into_iter().filter_map(|n| read_notif(&n).ok()).collect();
    all.sort_by(|a, b| b.time.cmp(&a.time));
    let mut st = state.lock().unwrap();
    if announce {
        // a mais nova que ainda não vimos vira um aviso na ilha
        if let Some(n) = all.iter().find(|n| !ctx.seen.contains(&n.id)) {
            st.events.push_back(Event::Notification(n.clone()));
        }
    }
    ctx.seen = all.iter().map(|n| n.id).collect();
    st.notifs = all;
}

#[cfg(windows)]
fn watch_notification_db(tx: Sender<Cmd>) {
    let _ = std::thread::Builder::new().name("notif-watch".into()).spawn(move || unsafe {
        let Some(base) = std::env::var_os("LOCALAPPDATA") else { return };
        let dir = std::path::PathBuf::from(base).join("Microsoft\\Windows\\Notifications");
        let Ok(h) = FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE) else { return };
        loop {
            WaitForSingleObject(h, INFINITE);
            if tx.send(Cmd::RefreshNotifs).is_err() {
                break;
            }
            // o banco escreve várias vezes por notificação: espera assentar
            std::thread::sleep(std::time::Duration::from_millis(300));
            if FindNextChangeNotification(h).is_err() {
                break;
            }
        }
        // fecha o handle ao sair (antes não era fechado nunca)
        let _ = FindCloseChangeNotification(h);
    });
}
