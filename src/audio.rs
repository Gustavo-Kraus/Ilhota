//! Volume do sistema (Core Audio) e brilho (WMI), tudo por evento.
//!
//! - Volume: `IAudioEndpointVolumeCallback` avisa qualquer mudança; trocamos de
//!   dispositivo sozinhos quando o padrão muda (fone conectado, etc.).
//! - Brilho: uma thread bloqueada esperando `WmiMonitorBrightnessEvent` (0% de CPU).

use std::cell::RefCell;

use windows::core::{implement, w, Result, BSTR, PCWSTR, VARIANT};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{IAudioMeterInformation, IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl};
use windows::core::Interface;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Media::Audio::{
    eConsole, eMultimedia, eRender, EDataFlow, ERole, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator, IMMNotificationClient,
    IMMNotificationClient_Impl, ISimpleAudioVolume, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::System::Com::*;
use windows::Win32::System::Wmi::*;
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// wparam = volume × 1000, lparam = mudo (0/1).
pub const WM_VOLUME: u32 = WM_APP + 10;
/// O dispositivo de saída padrão mudou: reconectar.
pub const WM_AUDIO_DEVICE: u32 = WM_APP + 11;
/// wparam = brilho 0..100.
pub const WM_BRIGHTNESS: u32 = WM_APP + 12;

fn post(hwnd: isize, msg: u32, wp: usize, lp: isize) {
    unsafe {
        let _ = PostMessageW(HWND(hwnd as _), msg, WPARAM(wp), LPARAM(lp));
    }
}

#[implement(IAudioEndpointVolumeCallback)]
struct VolumeCallback {
    hwnd: isize,
}

impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
    fn OnNotify(&self, data: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
        if let Some(d) = unsafe { data.as_ref() } {
            post(self.hwnd, WM_VOLUME, (d.fMasterVolume * 1000.0).round() as usize, d.bMuted.as_bool() as isize);
        }
        Ok(())
    }
}

#[implement(IMMNotificationClient)]
struct DeviceWatcher {
    hwnd: isize,
}

impl IMMNotificationClient_Impl for DeviceWatcher_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        Ok(())
    }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && (role == eMultimedia || role == eConsole) {
            post(self.hwnd, WM_AUDIO_DEVICE, 0, 0);
        }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
        Ok(())
    }
}

pub struct Audio {
    enumerator: IMMDeviceEnumerator,
    watcher: IMMNotificationClient,
    endpoint: Option<IAudioEndpointVolume>,
    callback: IAudioEndpointVolumeCallback,
    /// Nível do som saindo agora (para o equalizador da ilha).
    meter: Option<IAudioMeterInformation>,
    /// Medidores do último app consultado em `app_peak` (id, medidores), para não enumerar a cada chamada.
    /// shortcut: sessão nova do app só é vista depois que um medidor antigo falha; `rebind` zera o cache.
    peak_cache: RefCell<Option<(String, Vec<IAudioMeterInformation>)>>,
}

impl Audio {
    pub fn new(hwnd: HWND) -> Result<Audio> {
        let hwnd = hwnd.0 as isize;
        unsafe {
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let watcher: IMMNotificationClient = DeviceWatcher { hwnd }.into();
            enumerator.RegisterEndpointNotificationCallback(&watcher)?;
            let callback: IAudioEndpointVolumeCallback = VolumeCallback { hwnd }.into();
            let mut a = Audio { enumerator, watcher, endpoint: None, callback, meter: None, peak_cache: RefCell::new(None) };
            a.rebind();
            Ok(a)
        }
    }

    /// (Re)conecta ao dispositivo de saída padrão.
    pub fn rebind(&mut self) {
        unsafe {
            if let Some(e) = self.endpoint.take() {
                let _ = e.UnregisterControlChangeNotify(&self.callback);
            }
            // zera antes de qualquer retorno antecipado: não pode sobrar medidor do dispositivo antigo
            self.meter = None;
            *self.peak_cache.borrow_mut() = None;
            let Ok(dev) = self.enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return };
            self.meter = dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None).ok();
            let Ok(ep) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else { return };
            let _ = ep.RegisterControlChangeNotify(&self.callback);
            self.endpoint = Some(ep);
        }
    }

    /// Pico do som (0..1) por canal: (esquerdo, direito).
    pub fn peaks(&self) -> (f32, f32) {
        let Some(m) = self.meter.as_ref() else { return (0.0, 0.0) };
        unsafe {
            let n = m.GetMeteringChannelCount().unwrap_or(0);
            if n >= 2 {
                let mut v = [0f32; 8];
                let n = (n as usize).min(8);
                if m.GetChannelsPeakValues(&mut v[..n]).is_ok() {
                    return (v[0], v[1]);
                }
            }
            let p = m.GetPeakValue().unwrap_or(0.0);
            (p, p)
        }
    }

    pub fn get(&self) -> Option<(f32, bool)> {
        let ep = self.endpoint.as_ref()?;
        unsafe { Some((ep.GetMasterVolumeLevelScalar().ok()?, ep.GetMute().ok()?.as_bool())) }
    }

    /// Soma `delta` (−1..1) ao volume; tirar do mudo ao aumentar, como o Windows faz.
    pub fn change(&self, delta: f32) {
        let Some(ep) = self.endpoint.as_ref() else { return };
        let Some((v, muted)) = self.get() else { return };
        let nv = ((v + delta) * 50.0).round() / 50.0; // passos de 2%, como o Windows
        unsafe {
            let _ = ep.SetMasterVolumeLevelScalar(nv.clamp(0.0, 1.0), std::ptr::null());
            if muted && delta > 0.0 {
                let _ = ep.SetMute(false, std::ptr::null());
            }
        }
    }

    /// Muda o volume só do app que está tocando (a "sessão de áudio" dele no
    /// mixer do Windows). `app_id` é o id que o Windows dá para a sessão de mídia
    /// (ex.: `SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify` ou `Brave`).
    /// Devolve o novo volume do app, ou `None` se o app não tem som aberto.
    pub fn change_app(&self, app_id: &str, delta: f32) -> Option<(f32, bool)> {
        unsafe {
            let dev = self.enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia).ok()?;
            let mgr = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None).ok()?;
            let list = mgr.GetSessionEnumerator().ok()?;
            let n = list.GetCount().ok()?;
            let mut target: Option<f32> = None;
            let mut out = None;
            for i in 0..n {
                let Ok(ctl) = list.GetSession(i) else { continue };
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                let Ok(pid) = ctl2.GetProcessId() else { continue };
                if pid == 0 || !process_matches(pid, app_id) {
                    continue;
                }
                let Ok(vol) = ctl.cast::<ISimpleAudioVolume>() else { continue };
                let Ok(cur) = vol.GetMasterVolume() else { continue };
                // todas as sessões do app (Spotify abre várias) vão para o mesmo valor
                let nv = *target.get_or_insert((((cur + delta) * 50.0).round() / 50.0).clamp(0.0, 1.0));
                let _ = vol.SetMasterVolume(nv, std::ptr::null());
                let mut muted = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                if muted && delta > 0.0 {
                    let _ = vol.SetMute(false, std::ptr::null());
                    muted = false;
                }
                out = Some((nv, muted));
            }
            out
        }
    }

    /// Nível do som que um app está tocando agora (0..1), em qualquer saída
    /// ativa (o Discord costuma falar no fone, não na saída padrão).
    /// `None` = o app não tem som aberto.
    pub fn app_peak(&self, app_id: &str) -> Option<f32> {
        let mut cache = self.peak_cache.borrow_mut();
        if let Some((_, meters)) = cache.as_ref().filter(|(id, _)| id == app_id) {
            // se algum medidor falhar, a sessão acabou: cai para a enumeração
            let vals: Option<Vec<f32>> = meters.iter().map(|m| unsafe { m.GetPeakValue().ok() }).collect();
            if let Some(vals) = vals {
                return vals.into_iter().reduce(f32::max);
            }
        }
        *cache = None;
        let meters = self.app_meters(app_id);
        if meters.is_empty() {
            return None;
        }
        let best = meters.iter().map(|m| unsafe { m.GetPeakValue().unwrap_or(0.0) }).fold(0.0f32, f32::max);
        *cache = Some((app_id.to_string(), meters));
        Some(best)
    }

    /// Medidores das sessões do app `app_id` em todas as saídas ativas.
    fn app_meters(&self, app_id: &str) -> Vec<IAudioMeterInformation> {
        use windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE;
        let mut out = Vec::new();
        unsafe {
            let Ok(devs) = self.enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return out };
            for d in 0..devs.GetCount().unwrap_or(0) {
                let Ok(dev) = devs.Item(d) else { continue };
                let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let Ok(list) = mgr.GetSessionEnumerator() else { continue };
                for i in 0..list.GetCount().unwrap_or(0) {
                    let Ok(ctl) = list.GetSession(i) else { continue };
                    let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                    let Ok(pid) = ctl2.GetProcessId() else { continue };
                    if pid == 0 || !process_matches(pid, app_id) {
                        continue;
                    }
                    if let Ok(m) = ctl.cast::<IAudioMeterInformation>() {
                        out.push(m);
                    }
                }
            }
        }
        out
    }

    /// Apps com som aberto na saída padrão, um por programa: (chave = caminho do
    /// executável, nome bonito, volume, mudo). Os "Sons do sistema" ficam de fora.
    pub fn app_sessions(&self) -> Vec<(String, String, f32, bool)> {
        let mut out: Vec<(String, String, f32, bool)> = Vec::new();
        unsafe {
            let Ok(dev) = self.enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return out };
            let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
            let Ok(list) = mgr.GetSessionEnumerator() else { return out };
            for i in 0..list.GetCount().unwrap_or(0) {
                let Ok(ctl) = list.GetSession(i) else { continue };
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                if ctl2.IsSystemSoundsSession().0 == 0 {
                    continue; // S_OK = é a sessão dos sons do sistema
                }
                // sessões encerradas (app fechou) não entram
                if ctl.GetState().map(|st| st.0 == 2).unwrap_or(true) {
                    continue;
                }
                let Ok(pid) = ctl2.GetProcessId() else { continue };
                if pid == 0 {
                    continue;
                }
                let Some(path) = process_path(pid) else { continue };
                let key = path.to_lowercase();
                if out.iter().any(|(k, ..)| *k == key) {
                    continue;
                }
                let Ok(vol) = ctl.cast::<ISimpleAudioVolume>() else { continue };
                let v = vol.GetMasterVolume().unwrap_or(1.0);
                let m = vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                out.push((key, pretty_name(&path), v, m));
            }
        }
        out.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        out
    }

    /// Volume (0..1) de todas as sessões do programa `key` (caminho em minúsculas).
    pub fn set_app(&self, key: &str, volume: Option<f32>, toggle_mute: bool) {
        unsafe {
            let Ok(dev) = self.enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return };
            let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return };
            let Ok(list) = mgr.GetSessionEnumerator() else { return };
            let mut mute_to: Option<bool> = None;
            for i in 0..list.GetCount().unwrap_or(0) {
                let Ok(ctl) = list.GetSession(i) else { continue };
                let Ok(ctl2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                let Ok(pid) = ctl2.GetProcessId() else { continue };
                if pid == 0 || process_path(pid).map(|p| p.to_lowercase()).as_deref() != Some(key) {
                    continue;
                }
                let Ok(vol) = ctl.cast::<ISimpleAudioVolume>() else { continue };
                if let Some(v) = volume {
                    let _ = vol.SetMasterVolume(v.clamp(0.0, 1.0), std::ptr::null());
                    let _ = vol.SetMute(false, std::ptr::null());
                }
                if toggle_mute {
                    let to = *mute_to.get_or_insert(!vol.GetMute().map(|b| b.as_bool()).unwrap_or(false));
                    let _ = vol.SetMute(to, std::ptr::null());
                }
            }
        }
    }

    /// Volume do sistema direto (0..1); tira do mudo.
    pub fn set(&self, v: f32) {
        let Some(ep) = self.endpoint.as_ref() else { return };
        unsafe {
            let _ = ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
            let _ = ep.SetMute(false, std::ptr::null());
        }
    }

    pub fn toggle_mute(&self) {
        let Some(ep) = self.endpoint.as_ref() else { return };
        let Some((_, muted)) = self.get() else { return };
        unsafe {
            let _ = ep.SetMute(!muted, std::ptr::null());
        }
    }
}

impl Drop for Audio {
    fn drop(&mut self) {
        unsafe {
            if let Some(e) = self.endpoint.take() {
                let _ = e.UnregisterControlChangeNotify(&self.callback);
            }
            let _ = self.enumerator.UnregisterEndpointNotificationCallback(&self.watcher);
        }
    }
}

fn process_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let path = caminho_do_handle(h);
        let _ = CloseHandle(h);
        path
    }
}

/// O processo é um `ilhota.exe` (a ilha, o motor do papel...)?
pub(crate) fn e_da_ilhota(pid: u32) -> bool {
    process_path(pid).is_some_and(|p| p.rsplit('\\').next().is_some_and(|f| f.eq_ignore_ascii_case("ilhota.exe")))
}

/// Algum programa que não é a ilhota está com som tocando, em qualquer saída ativa?
/// Não guarda nada de COM; a thread que chama já deve ter iniciado o COM.
pub fn outro_app_tocando() -> bool {
    use windows::Win32::Media::Audio::{AudioSessionStateActive, DEVICE_STATE_ACTIVE};
    unsafe {
        let tocando = || -> Result<bool> {
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let devs = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for d in 0..devs.GetCount()? {
                let Ok(mgr) = devs.Item(d).and_then(|dev| dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)) else { continue };
                let Ok(list) = mgr.GetSessionEnumerator() else { continue };
                for i in 0..list.GetCount().unwrap_or(0) {
                    let Ok(ctl) = list.GetSession(i).and_then(|c| c.cast::<IAudioSessionControl2>()) else { continue };
                    // S_OK = sons do sistema; o estado ativo dispensa olhar o pico, que oscila
                    // shortcut: sessão ativa conta mesmo calada; se atrapalhar, exigir pico com histerese
                    if ctl.IsSystemSoundsSession().0 == 0 || ctl.GetState().ok() != Some(AudioSessionStateActive) {
                        continue;
                    }
                    if ctl.GetProcessId().is_ok_and(|pid| pid != 0 && !e_da_ilhota(pid)) {
                        return Ok(true);
                    }
                }
            }
            Ok(false)
        };
        tocando().unwrap_or(false)
    }
}

/// Caminho do executável de um processo já aberto (com QUERY_LIMITED_INFORMATION).
/// Quem chama fecha o handle. Outros módulos (menus, layouts, win_app) ainda têm a cópia.
pub(crate) fn caminho_do_handle(h: windows::Win32::Foundation::HANDLE) -> Option<String> {
    unsafe {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Caminho do executável → nome do app ("Spotify"); nomes conhecidos ficam bonitos.
fn pretty_name(path: &str) -> String {
    const BS: char = '\x5c';
    let file = path.rsplit(BS).next().unwrap_or(path);
    let stem = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file);
    let known = [("msedge", "Edge"), ("chrome", "Chrome"), ("firefox", "Firefox"), ("brave", "Brave"), ("opera", "Opera"), ("discord", "Discord"), ("spotify", "Spotify"), ("vlc", "VLC"), ("steam", "Steam"), ("steamwebhelper", "Steam"), ("teams", "Teams"), ("ms-teams", "Teams"), ("zoom", "Zoom"), ("whatsapp", "WhatsApp"), ("telegram", "Telegram")];
    if let Some((_, n)) = known.iter().find(|(k, _)| stem.eq_ignore_ascii_case(k)) {
        return n.to_string();
    }
    let mut c = stem.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => stem.to_string(),
    }
}

fn process_matches(pid: u32, app_id: &str) -> bool {
    process_path(pid).is_some_and(|p| path_matches(&p, app_id))
}

/// Liga o id da sessão de mídia ao executável do processo de áudio.
fn path_matches(path: &str, app_id: &str) -> bool {
    let path = path.to_lowercase();
    let id = app_id.to_lowercase();
    if let Some((family, _)) = id.split_once('!') {
        // app da Store: "nome_hash!app" e o caminho é "...\windowsapps\nome_1.2.3_x64__hash\app.exe"
        return match family.rsplit_once('_') {
            Some((name, hash)) => path.contains(name) && path.contains(hash),
            None => path.contains(family),
        };
    }
    let stem = id.trim_end_matches(".exe");
    let file = path.rsplit('\\').next().unwrap_or(&path);
    let file_stem = file.trim_end_matches(".exe");
    // só o nome exato ou com sufixo separado ("msedge" não pega "msedgewebview2")
    !stem.is_empty() && (file_stem == stem || file_stem.strip_prefix(stem).is_some_and(|r| r.starts_with(['-', '_', ' '])))
}

fn connect_wmi() -> Result<IWbemServices> {
    unsafe {
        let loc: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
        let svc = loc.ConnectServer(&BSTR::from("ROOT\\WMI"), &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)?;
        CoSetProxyBlanket(&svc, 10 /* RPC_C_AUTHN_WINNT */, 0 /* RPC_C_AUTHZ_NONE */, PCWSTR::null(), RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
        Ok(svc)
    }
}

fn brightness_of(obj: &IWbemClassObject, prop: PCWSTR) -> Option<u32> {
    unsafe {
        let mut v = VARIANT::default();
        obj.Get(prop, 0, &mut v, None, None).ok()?;
        i32::try_from(&v).ok().map(|b| b.clamp(0, 100) as u32)
    }
}

/// Brilho atual, se o monitor permite controle pelo Windows.
pub fn brightness_supported() -> bool {
    unsafe {
        let Ok(svc) = connect_wmi() else { return false };
        let Ok(en) = svc.ExecQuery(&BSTR::from("WQL"), &BSTR::from("SELECT CurrentBrightness FROM WmiMonitorBrightness"), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None) else {
            return false;
        };
        let mut objs = [None];
        let mut n = 0u32;
        let _ = en.Next(2000, &mut objs, &mut n);
        n > 0 && objs[0].as_ref().and_then(|o| brightness_of(o, w!("CurrentBrightness"))).is_some()
    }
}

/// Thread que espera eventos de brilho e avisa a janela. Só uma por processo: fica
/// bloqueada até o fim; desligar o aviso só faz a janela ignorar os eventos.
pub fn watch_brightness(hwnd: HWND) {
    static INICIADA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if INICIADA.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let raw = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("brightness".into()).spawn(move || unsafe {
        if CoInitializeEx(None, COINIT_MULTITHREADED).is_err() {
            return;
        }
        if !brightness_supported() {
            return;
        }
        let Ok(svc) = connect_wmi() else { return };
        let Ok(en) = svc.ExecNotificationQuery(&BSTR::from("WQL"), &BSTR::from("SELECT * FROM WmiMonitorBrightnessEvent"), WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None) else {
            return;
        };
        loop {
            let mut objs = [None];
            let mut n = 0u32;
            let hr = en.Next(WBEM_INFINITE, &mut objs, &mut n);
            if hr.is_err() {
                return;
            }
            if n == 0 {
                continue;
            }
            if let Some(b) = objs[0].as_ref().and_then(|o| brightness_of(o, w!("Brightness"))) {
                post(raw, WM_BRIGHTNESS, b as usize, 0);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::path_matches;

    #[test]
    fn store_app() {
        let p = r"C:\Program Files\WindowsApps\SpotifyAB.SpotifyMusic_1.310.2586.0_x64__zpdnekdrzrea0\Spotify.exe";
        assert!(path_matches(p, "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
        assert!(!path_matches(r"C:\x\brave.exe", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"));
    }

    #[test]
    fn desktop_app() {
        assert!(path_matches(r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe", "Brave"));
        assert!(path_matches(r"C:\Users\x\AppData\Roaming\Spotify\Spotify.exe", "Spotify.exe"));
        assert!(!path_matches(r"C:\Windows\explorer.exe", "Brave"));
    }

    #[test]
    fn so_casa_nome_exato_ou_com_separador() {
        assert!(!path_matches(r"C:\Program Files (x86)\Microsoft\EdgeWebView\msedgewebview2.exe", "msedge"));
        assert!(!path_matches(r"C:\x\DiscordPTB.exe", "discord"));
        assert!(path_matches(r"C:\x\msedge.exe", "msedge"));
        assert!(path_matches(r"C:\x\Discord-Helper.exe", "discord"));
    }
}

/// Microfone padrão (chamadas e geral): `Some(mudo)`. Com `toggle`, inverte antes.
pub fn mic_mute(toggle: bool) -> Option<bool> {
    use windows::Win32::Media::Audio::{eCapture, eCommunications};
    thread_local! {
        // criado uma vez por thread: mic_mute roda a cada segundo durante a chamada
        static MIC_ENUM: RefCell<Option<IMMDeviceEnumerator>> = const { RefCell::new(None) };
    }
    let en = MIC_ENUM.with(|c| -> Option<IMMDeviceEnumerator> {
        let mut c = c.borrow_mut();
        if c.is_none() {
            *c = Some(unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok()?);
        }
        c.clone()
    })?;
    unsafe {
        let main = en.GetDefaultAudioEndpoint(eCapture, eCommunications).ok()?;
        let ep = main.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).ok()?;
        let muted = ep.GetMute().ok()?.as_bool();
        if !toggle {
            return Some(muted);
        }
        let want = !muted;
        ep.SetMute(want, std::ptr::null()).ok()?;
        // o padrão "geral" pode ser outro microfone: muda junto
        if let Ok(other) = en.GetDefaultAudioEndpoint(eCapture, eConsole) {
            if let Ok(ep2) = other.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                let _ = ep2.SetMute(want, std::ptr::null());
            }
        }
        Some(want)
    }
}

// ---------- saída de som (fone, caixa...) ----------

/// Interface interna do Windows (a mesma que o painel de som usa) para trocar
/// o aparelho padrão. Só o `SetDefaultEndpoint` é chamado.
#[allow(non_snake_case)]
mod policy {
    use windows::core::PCWSTR;
    use windows::Win32::Media::Audio::ERole;
    use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
#[windows::core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
pub unsafe trait IPolicyConfig: windows::core::IUnknown {
    fn GetMixFormat(&self, a: PCWSTR, b: *mut *mut core::ffi::c_void) -> windows::core::HRESULT;
    fn GetDeviceFormat(&self, a: PCWSTR, b: i32, c: *mut *mut core::ffi::c_void) -> windows::core::HRESULT;
    fn ResetDeviceFormat(&self, a: PCWSTR) -> windows::core::HRESULT;
    fn SetDeviceFormat(&self, a: PCWSTR, b: *mut core::ffi::c_void, c: *mut core::ffi::c_void) -> windows::core::HRESULT;
    fn GetProcessingPeriod(&self, a: PCWSTR, b: i32, c: *mut i64, d: *mut i64) -> windows::core::HRESULT;
    fn SetProcessingPeriod(&self, a: PCWSTR, b: *mut i64) -> windows::core::HRESULT;
    fn GetShareMode(&self, a: PCWSTR, b: *mut core::ffi::c_void) -> windows::core::HRESULT;
    fn SetShareMode(&self, a: PCWSTR, b: *mut core::ffi::c_void) -> windows::core::HRESULT;
    fn GetPropertyValue(&self, a: PCWSTR, b: *const PROPERTYKEY, c: *mut core::ffi::c_void) -> windows::core::HRESULT;
    fn SetPropertyValue(&self, a: PCWSTR, b: *const PROPERTYKEY, c: *mut core::ffi::c_void) -> windows::core::HRESULT;
    fn SetDefaultEndpoint(&self, id: PCWSTR, role: ERole) -> windows::core::HRESULT;
    fn SetEndpointVisibility(&self, id: PCWSTR, visible: i32) -> windows::core::HRESULT;
}
    pub fn set_default(pc: &IPolicyConfig, id: PCWSTR, role: ERole) -> bool {
        unsafe { pc.SetDefaultEndpoint(id, role).is_ok() }
    }
}
use policy::IPolicyConfig;

const CLSID_POLICY_CONFIG: windows::core::GUID = windows::core::GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 14 };

/// Uma saída de som ligada.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// Saídas de som ligadas (o padrão marcado).
pub fn outputs() -> Vec<Output> {
    endpoints(eRender)
}

/// Microfones ligados (o padrão marcado).
pub fn inputs() -> Vec<Output> {
    endpoints(windows::Win32::Media::Audio::eCapture)
}

fn endpoints(flow: windows::Win32::Media::Audio::EDataFlow) -> Vec<Output> {
    use windows::Win32::Media::Audio::DEVICE_STATE_ACTIVE;
    use windows::Win32::System::Com::STGM_READ;
    let mut out = Vec::new();
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return out };
        let def = en.GetDefaultAudioEndpoint(flow, eConsole).ok().and_then(|d| d.GetId().ok()).and_then(|p| p.to_string().ok()).unwrap_or_default();
        let Ok(list) = en.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE) else { return out };
        let n = list.GetCount().unwrap_or(0);
        for i in 0..n {
            let Ok(d) = list.Item(i) else { continue };
            let Some(id) = d.GetId().ok().and_then(|p| p.to_string().ok()) else { continue };
            let name = d.OpenPropertyStore(STGM_READ).ok().and_then(|ps| ps.GetValue(&PKEY_FRIENDLY_NAME).ok()).map(|v| v.to_string()).unwrap_or_default();
            out.push(Output { default: id == def, id, name });
        }
    }
    out
}

/// Deixa `id` como saída padrão (geral, multimídia e comunicação).
pub fn set_output(id: &str) -> bool {
    use windows::Win32::Media::Audio::eCommunications;
    let w: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let Ok(pc) = CoCreateInstance::<_, IPolicyConfig>(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) else { return false };
        let mut ok = true;
        for role in [eConsole, eMultimedia, eCommunications] {
            ok &= policy::set_default(&pc, PCWSTR(w.as_ptr()), role);
        }
        ok
    }
}

/// Palavras que querem dizer o mesmo aparelho ("fone" acha "Headphones").
fn synonyms(word: &str) -> Vec<String> {
    let w = crate::launcher::fold(word.trim());
    match w.as_str() {
        "fone" | "fones" | "headset" | "headphone" | "headphones" => ["fone", "headset", "headphone", "auricular"].map(String::from).to_vec(),
        "caixa" | "caixas" | "speaker" | "speakers" | "alto-falante" | "alto-falantes" => ["alto-falante", "speaker", "caixa", "realtek"].map(String::from).to_vec(),
        "tv" | "monitor" | "hdmi" => ["hdmi", "tv", "monitor", "nvidia", "display"].map(String::from).to_vec(),
        _ => vec![w],
    }
}

/// Qual saída usar: `want` vazio = a próxima depois da atual (só as de
/// `allowed`, se tiver); senão, a primeira com esse nome.
pub fn choose(list: &[Output], want: &str, allowed: &str) -> Option<usize> {
    let names: Vec<String> = list.iter().map(|o| crate::launcher::fold(&o.name)).collect();
    if !want.trim().is_empty() {
        let keys = synonyms(want);
        return names.iter().position(|n| keys.iter().any(|k| n.contains(k.as_str())));
    }
    let allow: Vec<String> = allowed.split(',').map(|a| crate::launcher::fold(a.trim())).filter(|a| !a.is_empty()).collect();
    let ok = |i: usize| allow.is_empty() || allow.iter().any(|a| names[i].contains(a.as_str()));
    let cur = list.iter().position(|o| o.default).unwrap_or(0);
    (1..=list.len()).map(|k| (cur + k) % list.len()).find(|&i| i != cur && ok(i))
}

#[cfg(test)]
mod output_tests {
    use super::*;

    #[test]
    fn chooses_next_and_by_name() {
        let o = |n: &str, d: bool| Output { id: n.into(), name: n.into(), default: d };
        let list = vec![o("Alto-falantes (Realtek(R) Audio)", true), o("Fones de ouvido (CORSAIR HS80)", false), o("LG TV (NVIDIA High Definition Audio)", false)];
        assert_eq!(choose(&list, "", ""), Some(1));
        assert_eq!(choose(&list, "", "realtek, corsair"), Some(1));
        assert_eq!(choose(&list, "", "realtek"), None); // só tem a atual
        assert_eq!(choose(&list, "fone", ""), Some(1));
        assert_eq!(choose(&list, "tv", ""), Some(2));
        assert_eq!(choose(&list, "caixa", ""), Some(0));
        assert_eq!(choose(&list, "nada", ""), None);
    }
}
