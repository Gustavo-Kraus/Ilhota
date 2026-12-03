//! Ajustes da barra de tarefas do próprio Windows, pelas opções oficiais
//! (as mesmas de Configurações › Personalização › Barra de tarefas).
//!
//! Tudo fica no registro do usuário (HKCU) e o Explorer é avisado com
//! WM_SETTINGCHANGE "TraySettings", então a barra muda na hora, sem reiniciar
//! nada. Nenhum código entra no explorer.exe.

use serde_json::Value;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Registry::{RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, RRF_RT_REG_DWORD};
use windows::Win32::UI::Shell::ABS_AUTOHIDE;
use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE};

const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const SEARCH: &str = r"Software\Microsoft\Windows\CurrentVersion\Search";
const THEME: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// (chave no painel, subchave, valor, padrão do Windows quando não existe)
const DWORDS: &[(&str, &str, &str, u32)] = &[
    ("win.align", ADV, "TaskbarAl", 1),
    ("win.search", SEARCH, "SearchboxTaskbarMode", 1),
    ("win.taskview", ADV, "ShowTaskViewButton", 1),
    ("win.widgets", ADV, "TaskbarDa", 1),
    ("win.seconds", ADV, "ShowSecondsInSystemClock", 0),
    ("win.combine", ADV, "TaskbarGlomLevel", 0),
    ("win.accent", THEME, "ColorPrevalence", 0),
    ("win.transparency", THEME, "EnableTransparency", 1),
];

/// Chaves que viram liga/desliga no painel (as outras são escolhas "0"/"1"/...).
const BOOLS: &[&str] = &["win.taskview", "win.widgets", "win.seconds", "win.accent", "win.transparency"];

pub fn is_win(key: &str) -> bool {
    key.starts_with("win.")
}

fn read(sub: &str, name: &str) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(sub), &HSTRING::from(name), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut len)).ok().ok()? };
    Some(v)
}

fn write(sub: &str, name: &str, v: u32) -> Result<(), String> {
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(sub), &HSTRING::from(name), REG_DWORD.0, Some(&v as *const u32 as *const _), 4).ok().map_err(|e| e.message().to_string()) }
}

/// Avisa o Explorer (e os apps) que as opções mudaram.
fn broadcast(area: PCWSTR) {
    unsafe {
        let _ = SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(area.as_ptr() as isize), SMTO_ABORTIFHUNG, 300, None);
    }
}

/// Valor atual, no formato do painel (bool ou texto da escolha).
pub fn get(key: &str) -> Value {
    if key == "win.autohide" {
        return Value::from(crate::taskbar::appbar_state() & ABS_AUTOHIDE as isize != 0);
    }
    let Some(&(_, sub, name, def)) = DWORDS.iter().find(|d| d.0 == key) else { return Value::Null };
    let v = read(sub, name).unwrap_or(def);
    if BOOLS.contains(&key) {
        Value::from(v != 0)
    } else {
        Value::from(v.to_string())
    }
}

/// Muda no Windows. Erro em português quando o Windows não deixa.
pub fn set(key: &str, val: &Value) -> Result<(), String> {
    let n = match val {
        Value::Bool(b) => *b as u32,
        Value::String(s) => s.parse().map_err(|_| "valor inválido".to_string())?,
        Value::Number(n) => n.as_u64().unwrap_or(0) as u32,
        _ => return Err("valor inválido".into()),
    };
    if key == "win.autohide" {
        let st = crate::taskbar::appbar_state();
        crate::taskbar::set_appbar_state(if n != 0 { st | ABS_AUTOHIDE as isize } else { st & !(ABS_AUTOHIDE as isize) });
        return Ok(());
    }
    let Some(&(_, sub, name, _)) = DWORDS.iter().find(|d| d.0 == key) else { return Err("opção desconhecida".into()) };
    if let Err(e) = write(sub, name, n) {
        // o Windows 11 protege algumas chaves (ex.: Widgets) contra outros programas
        return Err(if key == "win.widgets" { "o Windows só deixa mudar Widgets pelas Configurações".into() } else { e });
    }
    // conferência: o Windows às vezes aceita e desfaz
    if read(sub, name) != Some(n) {
        return Err("o Windows não aceitou a mudança".into());
    }
    broadcast(if sub == THEME { w!("ImmersiveColorSet") } else { w!("TraySettings") });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_reads() {
        for (k, ..) in DWORDS {
            assert!(!get(k).is_null(), "{k}");
        }
        assert!(get("win.autohide").is_boolean());
        assert!(get("win.nada").is_null());
    }
}
