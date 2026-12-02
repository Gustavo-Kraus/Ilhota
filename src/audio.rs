//! Volume do sistema (Core Audio) e brilho (WMI), tudo por evento.
//!
//! - Volume: `IAudioEndpointVolumeCallback` avisa qualquer mudança; trocamos de
//!   dispositivo sozinhos quando o padrão muda (fone conectado, etc.).
//! - Brilho: uma thread bloqueada esperando `WmiMonitorBrightnessEvent` (0% de CPU).

use windows::core::{implement, w, Result, BSTR, PCWSTR, VARIANT};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Media::Audio::Endpoints::{IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl};
use windows::Win32::Media::Audio::{
    eConsole, eMultimedia, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, MMDeviceEnumerator,
    AUDIO_VOLUME_NOTIFICATION_DATA, DEVICE_STATE,
};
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
    hwnd: isize,
    enumerator: IMMDeviceEnumerator,
    watcher: IMMNotificationClient,
    endpoint: Option<IAudioEndpointVolume>,
    callback: IAudioEndpointVolumeCallback,
}

impl Audio {
    pub fn new(hwnd: HWND) -> Result<Audio> {
        let hwnd = hwnd.0 as isize;
        unsafe {
            let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let watcher: IMMNotificationClient = DeviceWatcher { hwnd }.into();
            enumerator.RegisterEndpointNotificationCallback(&watcher)?;
            let callback: IAudioEndpointVolumeCallback = VolumeCallback { hwnd }.into();
            let mut a = Audio { hwnd, enumerator, watcher, endpoint: None, callback };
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
            let Ok(dev) = self.enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) else { return };
            let Ok(ep) = dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) else { return };
            let _ = ep.RegisterControlChangeNotify(&self.callback);
            self.endpoint = Some(ep);
        }
        let _ = self.hwnd;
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

/// Thread que espera eventos de brilho e avisa a janela.
pub fn watch_brightness(hwnd: HWND) {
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
