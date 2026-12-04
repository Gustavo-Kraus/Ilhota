//! Layouts de janelas: guarda onde cada janela aberta está (programa, título,
//! posição, tamanho, maximizada) e devolve tudo para o lugar depois.
//! Fica em `janelas.json` na pasta da config.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Win {
    pub exe: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// 1 normal, 2 minimizada, 3 maximizada.
    pub show: u32,
}

/// Janela aberta agora.
pub struct Live {
    pub hwnd: HWND,
    pub exe: String,
    pub title: String,
}

fn path() -> PathBuf {
    crate::config::dir().join("janelas.json")
}

fn load_all() -> BTreeMap<String, Vec<Win>> {
    std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_all(m: &BTreeMap<String, Vec<Win>>) {
    if let Ok(t) = serde_json::to_string_pretty(m) {
        let _ = std::fs::write(path(), t);
    }
}

/// Nomes guardados.
pub fn names() -> Vec<String> {
    load_all().into_keys().collect()
}

fn key_of(m: &BTreeMap<String, Vec<Win>>, name: &str) -> Option<String> {
    let f = crate::launcher::fold(name.trim());
    m.keys().find(|k| crate::launcher::fold(k) == f).cloned()
}

fn exe_of(hwnd: HWND) -> String {
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == std::process::id() {
            return String::new();
        }
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(h);
        if ok { String::from_utf16_lossy(&buf[..n as usize]) } else { String::new() }
    }
}

unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
    let out = &mut *(lp.0 as *mut Vec<Live>);
    if !IsWindowVisible(hwnd).as_bool() || GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
        return true.into();
    }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if ex & WS_EX_TOOLWINDOW.0 != 0 {
        return true.into();
    }
    // janelas "escondidas" do Windows (apps da loja suspensos, outras áreas de trabalho)
    let mut cloaked = 0u32;
    let _ = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(hwnd, windows::Win32::Graphics::Dwm::DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
    if cloaked != 0 {
        return true.into();
    }
    let mut cls = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut cls);
    let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
    if ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&cls.as_str()) {
        return true.into();
    }
    let mut t = [0u16; 512];
    let n = GetWindowTextW(hwnd, &mut t);
    if n <= 0 {
        return true.into();
    }
    let exe = exe_of(hwnd);
    if !exe.is_empty() {
        out.push(Live { hwnd, exe, title: String::from_utf16_lossy(&t[..n as usize]) });
    }
    true.into()
}

/// Janelas "de verdade" abertas (as da barra de tarefas), em ordem de cima para baixo.
pub fn live_windows() -> Vec<Live> {
    let mut v: Vec<Live> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut Vec<Live> as isize));
    }
    v
}

/// Guarda as janelas abertas como `name`. Devolve quantas.
pub fn save(name: &str) -> usize {
    let mut list = Vec::new();
    for l in live_windows() {
        let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        if unsafe { GetWindowPlacement(l.hwnd, &mut wp) }.is_err() {
            continue;
        }
        let r: RECT = wp.rcNormalPosition;
        let show = match wp.showCmd {
            2 => 2,
            3 => 3,
            _ => 1,
        };
        list.push(Win { exe: l.exe, title: l.title, x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, show });
    }
    let n = list.len();
    let mut m = load_all();
    let key = key_of(&m, name).unwrap_or_else(|| name.trim().to_string());
    m.insert(key, list);
    save_all(&m);
    n
}

pub fn delete(name: &str) -> bool {
    let mut m = load_all();
    let Some(k) = key_of(&m, name) else { return false };
    m.remove(&k);
    save_all(&m);
    true
}

/// Palavras do título em comum (para achar a janela certa do mesmo programa).
fn title_score(a: &str, b: &str) -> usize {
    if a == b {
        return 1000;
    }
    let fa = crate::launcher::fold(a);
    let fb = crate::launcher::fold(b);
    fa.split_whitespace().filter(|w| w.len() > 2 && fb.split_whitespace().any(|x| x == *w)).count()
}

/// Para cada janela guardada, a janela aberta que vai ocupar o lugar dela
/// (índice em `live`), sem repetir.
fn pair(saved: &[Win], live: &[(String, String)]) -> Vec<Option<usize>> {
    let mut used = vec![false; live.len()];
    let mut out = vec![None; saved.len()];
    // primeiro quem tem o título igual, depois o resto
    for exact in [true, false] {
        for (i, w) in saved.iter().enumerate() {
            if out[i].is_some() {
                continue;
            }
            let best = live
                .iter()
                .enumerate()
                .filter(|(j, (exe, _))| !used[*j] && exe.eq_ignore_ascii_case(&w.exe))
                .map(|(j, (_, t))| (title_score(&w.title, t), j))
                .filter(|(s, _)| !exact || *s >= 1000)
                .max_by_key(|(s, j)| (*s, usize::MAX - j));
            if let Some((_, j)) = best {
                used[j] = true;
                out[i] = Some(j);
            }
        }
    }
    out
}

/// Programas que não dá (ou não faz sentido) abrir de novo pelo .exe.
fn can_launch(exe: &str) -> bool {
    let name = std::path::Path::new(exe).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    !["explorer.exe", "applicationframehost.exe", "systemsettings.exe", "taskmgr.exe", "ilhota.exe"].contains(&name.as_str()) && !exe.to_lowercase().contains("\\windowsapps\\")
}

/// Devolve as janelas para o lugar. Com `launch`, abre os programas que
/// faltam. (arrumadas, abertas agora, nome não achado)
pub fn restore(name: &str, launch: bool) -> Option<(usize, usize)> {
    let m = load_all();
    let saved = m.get(&key_of(&m, name)?)?;
    let live = live_windows();
    let keys: Vec<(String, String)> = live.iter().map(|l| (l.exe.clone(), l.title.clone())).collect();
    let pairs = pair(saved, &keys);
    let mut moved = 0;
    let mut started: Vec<String> = Vec::new();
    for (w, p) in saved.iter().zip(&pairs) {
        match p {
            Some(j) => {
                let wp = WINDOWPLACEMENT {
                    length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
                    showCmd: match w.show {
                        2 => SW_SHOWMINNOACTIVE.0 as u32,
                        3 => SW_SHOWMAXIMIZED.0 as u32,
                        _ => SW_SHOWNORMAL.0 as u32,
                    },
                    rcNormalPosition: RECT { left: w.x, top: w.y, right: w.x + w.w, bottom: w.y + w.h },
                    ..Default::default()
                };
                if unsafe { SetWindowPlacement(live[*j].hwnd, &wp) }.is_ok() {
                    moved += 1;
                }
            }
            None if launch && can_launch(&w.exe) && !started.iter().any(|s| s.eq_ignore_ascii_case(&w.exe)) && !keys.iter().any(|(e, _)| e.eq_ignore_ascii_case(&w.exe)) => {
                if std::process::Command::new(&w.exe).spawn().is_ok() {
                    started.push(w.exe.clone());
                }
            }
            None => {}
        }
    }
    Some((moved, started.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairs_windows() {
        let w = |exe: &str, title: &str| Win { exe: exe.into(), title: title.into(), x: 0, y: 0, w: 1, h: 1, show: 1 };
        let saved = vec![w(r"C:\c\chrome.exe", "Gmail - Google Chrome"), w(r"C:\c\chrome.exe", "YouTube - Google Chrome"), w(r"C:\v\code.exe", "ilhota - Visual Studio Code"), w(r"C:\x\pbi.exe", "Vendas")];
        let live = vec![
            (r"C:\c\chrome.exe".to_string(), "YouTube - Google Chrome".to_string()),
            (r"C:\V\Code.exe".to_string(), "main.rs - ilhota - Visual Studio Code".to_string()),
            (r"C:\c\chrome.exe".to_string(), "Nova guia - Google Chrome".to_string()),
        ];
        assert_eq!(pair(&saved, &live), vec![Some(2), Some(0), Some(1), None]);
        assert!(can_launch(r"C:\x\pbi.exe"));
        assert!(!can_launch(r"C:\Windows\explorer.exe"));
    }
}
