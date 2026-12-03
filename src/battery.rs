//! Bateria de fones, mouses, teclados e controles Bluetooth.
//!
//! O Windows guarda o nível que o aparelho informa na propriedade
//! `{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2` do nó do aparelho (é o que a tela
//! de Bluetooth das Configurações mostra). Controles Xbox respondem pelo
//! Windows.Gaming.Input; headsets Corsair (HS80...) pelo receptor USB, em
//! `corsair.rs`. A leitura roda numa thread e avisa com `WM_BATTERY`.

use std::sync::{Arc, Mutex};
use windows::core::GUID;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Devices::Properties::*;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_BATTERY: u32 = WM_APP + 64;

const BATTERY_KEY: DEVPROPKEY = DEVPROPKEY { fmtid: GUID::from_u128(0x104ea319_6ee2_4701_bd47_8ddbf425bbe5), pid: 2 };

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Headset,
    Mouse,
    Keyboard,
    Gamepad,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Dev {
    pub name: String,
    pub pct: u8,
    pub kind: Kind,
}

#[derive(Clone)]
pub struct Batteries {
    pub list: Arc<Mutex<Vec<Dev>>>,
    hwnd: isize,
}

impl Batteries {
    pub fn new(hwnd: HWND) -> Batteries {
        Batteries { list: Arc::new(Mutex::new(Vec::new())), hwnd: hwnd.0 as isize }
    }

    /// Lê de novo numa thread (depois de `delay_ms`: o aparelho demora a informar
    /// a bateria logo que conecta).
    pub fn refresh(&self, delay_ms: u64) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("bateria".into()).spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            let mut now = scan();
            now.extend(gamepads());
            now.extend(crate::corsair::headsets());
            let changed = {
                let mut g = me.list.lock().unwrap();
                let c = *g != now;
                *g = now;
                c
            };
            if changed {
                unsafe {
                    let _ = PostMessageW(HWND(me.hwnd as _), WM_BATTERY, WPARAM(0), LPARAM(0));
                }
            }
        });
    }
}

fn scan() -> Vec<Dev> {
    let mut out: Vec<Dev> = Vec::new();
    unsafe {
        let Ok(set) = SetupDiGetClassDevsW(None, None, None, DIGCF_PRESENT | DIGCF_ALLCLASSES) else { return out };
        let mut info = SP_DEVINFO_DATA { cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32, ..Default::default() };
        let mut i = 0;
        while SetupDiEnumDeviceInfo(set, i, &mut info).is_ok() {
            i += 1;
            let id = instance_id(set, &info);
            if !(id.starts_with("BTHENUM\\") || id.starts_with("BTHLE\\") || id.starts_with("BTHLEDEVICE\\")) {
                continue;
            }
            let mut ty = DEVPROPTYPE::default();
            let mut b = [0u8; 4];
            let mut got = 0u32;
            if SetupDiGetDevicePropertyW(set, &info, &BATTERY_KEY, &mut ty, Some(&mut b), Some(&mut got), 0).is_err() || got == 0 {
                continue;
            }
            let pct = b[0].min(100);
            let name = string_prop(set, &info, &DEVPKEY_Device_FriendlyName).unwrap_or_default();
            let name = clean_name(&name);
            if name.is_empty() || out.iter().any(|d| d.name == name) {
                continue; // fone aparece em vários nós (áudio, mãos-livres...)
            }
            out.push(Dev { kind: kind_of(&name), name, pct });
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
    }
    out
}

unsafe fn instance_id(set: HDEVINFO, info: &SP_DEVINFO_DATA) -> String {
    let mut buf = [0u16; 400];
    let mut need = 0u32;
    if SetupDiGetDeviceInstanceIdW(set, info, Some(&mut buf), Some(&mut need)).is_err() {
        return String::new();
    }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
    String::from_utf16_lossy(&buf[..n]).to_uppercase()
}

unsafe fn string_prop(set: HDEVINFO, info: &SP_DEVINFO_DATA, key: &DEVPROPKEY) -> Option<String> {
    let mut ty = DEVPROPTYPE::default();
    let mut buf = [0u8; 512];
    let mut got = 0u32;
    SetupDiGetDevicePropertyW(set, info, key, &mut ty, Some(&mut buf), Some(&mut got), 0).ok()?;
    let w: Vec<u16> = buf[..got as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    Some(String::from_utf16_lossy(&w))
}

/// Tira os sufixos que o Windows põe nos nós de áudio ("Hands-Free AG", "Stereo"...).
pub fn clean_name(n: &str) -> String {
    let mut s = n.trim().to_string();
    for suf in [" Hands-Free AG Audio", " Hands-Free AG", " Hands-Free", " Stereo", " Avrcp Transport", " Mãos Livres"] {
        if let Some(p) = s.strip_suffix(suf) {
            s = p.trim().to_string();
        }
    }
    s
}

pub fn kind_of(name: &str) -> Kind {
    let n = name.to_lowercase();
    if ["controller", "controle", "gamepad", "xbox", "dualsense", "dualshock", "joy-con"].iter().any(|k| n.contains(k)) {
        Kind::Gamepad
    } else if ["mouse", "mx master", "mx anywhere", "trackball"].iter().any(|k| n.contains(k)) {
        Kind::Mouse
    } else if ["keyboard", "teclado", "keys", "mx mechanical"].iter().any(|k| n.contains(k)) {
        Kind::Keyboard
    } else if ["buds", "pods", "fone", "headphone", "headset", "wh-", "wf-", "jbl", "earbuds", "quietcomfort", "soundcore", "galaxy buds"].iter().any(|k| n.contains(k)) {
        Kind::Headset
    } else {
        Kind::Other
    }
}

/// Controles Xbox (USB, sem fio ou Bluetooth) pelo Windows.Gaming.Input.
fn gamepads() -> Vec<Dev> {
    use windows::Gaming::Input::RawGameController;
    let mut out = Vec::new();
    let Ok(list) = RawGameController::RawGameControllers() else { return out };
    let n = list.Size().unwrap_or(0);
    for i in 0..n {
        let Ok(c) = list.GetAt(i) else { continue };
        let Ok(rep) = c.TryGetBatteryReport() else { continue };
        let (Ok(rem), Ok(full)) = (rep.RemainingCapacityInMilliwattHours(), rep.FullChargeCapacityInMilliwattHours()) else { continue };
        let (Ok(rem), Ok(full)) = (rem.Value(), full.Value()) else { continue };
        if full <= 0 {
            continue;
        }
        let name = c.DisplayName().map(|s| s.to_string()).unwrap_or_else(|_| "Controle".into());
        out.push(Dev { name: if name.is_empty() { "Controle".into() } else { name }, pct: ((rem as f32 / full as f32) * 100.0).round().clamp(0.0, 100.0) as u8, kind: Kind::Gamepad });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_kinds() {
        assert_eq!(clean_name("WH-1000XM4 Hands-Free AG"), "WH-1000XM4");
        assert_eq!(kind_of("MX Master 3S"), Kind::Mouse);
        assert_eq!(kind_of("Xbox Wireless Controller"), Kind::Gamepad);
        assert_eq!(kind_of("Galaxy Buds2 Pro"), Kind::Headset);
    }

    #[test]
    #[ignore]
    fn live() {
        println!("{:?}", scan());
        println!("{:?}", gamepads());
    }
}
