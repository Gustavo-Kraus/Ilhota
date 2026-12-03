//! Câmera e microfone em uso (os pontinhos da ilha).
//!
//! O Windows anota em `CapabilityAccessManager\ConsentStore` quando cada app
//! começa e para de usar a câmera/microfone (`LastUsedTimeStart/Stop`; parar = 0
//! enquanto usa). Uma thread espera mudanças nessa chave (sem polling) e avisa a
//! janela com `WM_PRIVACY`.

use std::sync::{Arc, Mutex};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_PRIVACY: u32 = WM_APP + 61;

const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";

#[derive(Clone, Default, PartialEq, Debug)]
pub struct InUse {
    pub cam: Vec<String>,
    pub mic: Vec<String>,
}

pub struct Privacy {
    pub state: Arc<Mutex<InUse>>,
}

impl Privacy {
    pub fn start(hwnd: HWND) -> Privacy {
        let state = Arc::new(Mutex::new(scan()));
        let st = state.clone();
        let raw = hwnd.0 as isize;
        let _ = std::thread::Builder::new().name("privacidade".into()).spawn(move || unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(STORE), 0, KEY_NOTIFY | KEY_READ, &mut key).is_err() {
                return;
            }
            loop {
                // espera alguém escrever (bloqueia; zero CPU parado)
                if RegNotifyChangeKeyValue(key, true, REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME, None, false).is_err() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(120)); // junta as escritas em rajada
                let now = scan();
                let changed = {
                    let mut g = st.lock().unwrap();
                    let c = *g != now;
                    *g = now;
                    c
                };
                if changed {
                    let _ = PostMessageW(HWND(raw as _), WM_PRIVACY, WPARAM(0), LPARAM(0));
                }
            }
            let _ = RegCloseKey(key);
        });
        Privacy { state }
    }
}

fn scan() -> InUse {
    InUse { cam: in_use("webcam"), mic: in_use("microphone") }
}

/// Apps usando agora este recurso ("webcam" ou "microphone").
fn in_use(cap: &str) -> Vec<String> {
    let base = format!(r"{STORE}\{cap}");
    let mut out = Vec::new();
    for app in subkeys(&base) {
        if app == "NonPackaged" {
            for exe in subkeys(&format!(r"{base}\NonPackaged")) {
                if active(&format!(r"{base}\NonPackaged\{exe}")) {
                    out.push(pretty(&exe));
                }
            }
        } else if active(&format!(r"{base}\{app}")) {
            out.push(pretty(&app));
        }
    }
    out.sort();
    out.dedup();
    out
}

fn active(key: &str) -> bool {
    let start = qword(key, "LastUsedTimeStart").unwrap_or(0);
    let stop = qword(key, "LastUsedTimeStop");
    start != 0 && stop == Some(0)
}

fn qword(key: &str, value: &str) -> Option<u64> {
    let mut v = 0u64;
    let mut len = 8u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(value), RRF_RT_REG_QWORD, None, Some(&mut v as *mut u64 as *mut _), Some(&mut len)).ok().ok()?;
    }
    Some(v)
}

fn subkeys(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), 0, KEY_READ, &mut key).is_err() {
            return out;
        }
        let mut buf = [0u16; 512];
        for i in 0.. {
            let mut len = buf.len() as u32;
            if RegEnumKeyExW(key, i, PWSTR(buf.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None).is_err() {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// "Microsoft.WindowsCamera_8wekyb3d8bbwe" → "WindowsCamera";
/// "C:#Program Files#Discord#app-1.0#Discord.exe" → "Discord".
pub fn pretty(id: &str) -> String {
    if id.contains('#') {
        let file = id.rsplit('#').next().unwrap_or(id);
        let stem = file.strip_suffix(".exe").or_else(|| file.strip_suffix(".EXE")).unwrap_or(file);
        return stem.to_string();
    }
    let family = id.split('_').next().unwrap_or(id);
    family.rsplit('.').next().unwrap_or(family).to_string()
}

#[cfg(test)]
mod tests {
    use super::pretty;

    #[test]
    fn names() {
        assert_eq!(pretty("Microsoft.WindowsCamera_8wekyb3d8bbwe"), "WindowsCamera");
        assert_eq!(pretty(r"C:#Program Files#Discord#app-1.0#Discord.exe"), "Discord");
        assert_eq!(pretty(r"C:#x#brave.exe"), "brave");
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn now() {
        println!("em uso = {:?}", super::scan());
        println!("apps com microfone registrados = {}", super::subkeys(&format!(r"{}\microphone\NonPackaged", super::STORE)).len());
    }
}
