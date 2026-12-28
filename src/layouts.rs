//! Layouts de janelas: guarda onde cada janela aberta está (programa, título,
//! posição, tamanho, maximizada) e devolve tudo para o lugar depois.
//! Fica em `janelas.json` na pasta da config.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
#[cfg(target_os = "linux")]
use crate::linux::w32::RECT;
#[cfg(windows)]
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT, RECT};
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY};
#[cfg(windows)]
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
#[cfg(windows)]
pub struct Live {
    pub hwnd: HWND,
    pub exe: String,
    pub title: String,
}

fn path() -> PathBuf {
    crate::config::dir().join("janelas.json")
}

fn load_all() -> BTreeMap<String, Vec<Win>> {
    let p = path();
    let Ok(t) = std::fs::read_to_string(&p) else { return BTreeMap::new() };
    serde_json::from_str(&t).unwrap_or_else(|_| {
        // guarda o arquivo ilegível antes que o próximo save o sobrescreva
        let _ = std::fs::copy(&p, p.with_extension("json.bak"));
        BTreeMap::new()
    })
}

/// Grava por arquivo temporário + rename, para um corte no meio não deixar o JSON truncado.
fn save_all(m: &BTreeMap<String, Vec<Win>>) -> bool {
    let Ok(t) = serde_json::to_string_pretty(m) else { return false };
    let p = path();
    let tmp = p.with_extension("json.tmp");
    std::fs::write(&tmp, t).is_ok() && std::fs::rename(&tmp, &p).is_ok()
}

/// Nomes guardados.
pub fn names() -> Vec<String> {
    load_all().into_keys().collect()
}

fn key_of(m: &BTreeMap<String, Vec<Win>>, name: &str) -> Option<String> {
    let f = crate::launcher::fold(name.trim());
    m.keys().find(|k| crate::launcher::fold(k) == f).cloned()
}

#[cfg(windows)]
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

#[cfg(windows)]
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

#[cfg(windows)]
/// Janelas "de verdade" abertas (as da barra de tarefas), em ordem de cima para baixo.
pub fn live_windows() -> Vec<Live> {
    let mut v: Vec<Live> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut v as *mut Vec<Live> as isize));
    }
    v
}

/// Onde cada janela aberta está.
#[cfg(windows)]
fn agora() -> Vec<Win> {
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
    list
}

#[cfg(target_os = "linux")]
fn agora() -> Vec<Win> {
    abertas().iter().map(|j| Win { exe: j.app_id.clone(), title: j.titulo.clone(), x: j.geo.0, y: j.geo.1, w: j.geo.2, h: j.geo.3, show: if j.minimizada() { 2 } else if j.maximizada() { 3 } else { 1 } }).collect()
}

#[cfg(target_os = "linux")]
fn abertas() -> Vec<crate::linux::plasma::Aberta> {
    crate::linux::ilha::abertas().iter().filter(|j| !j.fora_da_barra() && !j.app_id.is_empty() && j.app_id != "ilhota" && j.mae == 0).cloned().collect()
}

/// Guarda as janelas abertas como `name`. Devolve quantas.
pub fn save(name: &str) -> usize {
    let list = agora();
    let n = list.len();
    let mut m = load_all();
    let key = key_of(&m, name).unwrap_or_else(|| name.trim().to_string());
    m.insert(key, list);
    // falha de escrita não conta como salvo
    if !save_all(&m) {
        return 0;
    }
    n
}

pub fn delete(name: &str) -> bool {
    let mut m = load_all();
    let Some(k) = key_of(&m, name) else { return false };
    m.remove(&k);
    save_all(&m)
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

#[cfg(windows)]
/// Programas que não dá (ou não faz sentido) abrir de novo pelo .exe.
/// Só caminho absoluto de .exe: o caminho vem de um JSON editável.
fn can_launch(exe: &str) -> bool {
    let p = std::path::Path::new(exe);
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    p.is_absolute()
        && p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        && !["explorer.exe", "applicationframehost.exe", "systemsettings.exe", "taskmgr.exe", "ilhota.exe"].contains(&name.as_str())
        && !exe.to_lowercase().contains("\\windowsapps\\")
}

#[cfg(any(windows, test))]
/// Leva o retângulo para dentro da área de trabalho `t`, mantendo o tamanho (o que couber).
fn encaixa(r: RECT, t: RECT) -> RECT {
    let w = (r.right - r.left).min(t.right - t.left);
    let h = (r.bottom - r.top).min(t.bottom - t.top);
    let x = r.left.clamp(t.left, t.right - w);
    let y = r.top.clamp(t.top, t.bottom - h);
    RECT { left: x, top: y, right: x + w, bottom: y + h }
}

#[cfg(windows)]
/// Se o retângulo salvo não cai em nenhum monitor (monitor desligado, DPI mudado),
/// devolve para a área de trabalho do primário.
fn na_tela(r: RECT) -> RECT {
    unsafe {
        if !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).0.is_null() {
            return r;
        }
        let prim = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(prim, &mut mi).as_bool() {
            encaixa(r, mi.rcWork)
        } else {
            r
        }
    }
}

#[cfg(test)]
mod tests_encaixa {
    use super::*;

    #[test]
    fn encaixa_na_area_de_trabalho() {
        let t = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let r = RECT { left: 2400, top: 100, right: 3000, bottom: 500 };
        assert_eq!(encaixa(r, t), RECT { left: 1320, top: 100, right: 1920, bottom: 500 });
        let grande = RECT { left: -50, top: -50, right: 3000, bottom: 2000 };
        assert_eq!(encaixa(grande, t), RECT { left: 0, top: 0, right: 1920, bottom: 1040 });
    }
}

/// Devolve as janelas para o lugar. Com `launch`, abre os programas que
/// faltam. (arrumadas, abertas agora, nome não achado)
#[cfg(windows)]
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
                    rcNormalPosition: na_tela(RECT { left: w.x, top: w.y, right: w.x + w.w, bottom: w.y + w.h }),
                    ..Default::default()
                };
                if unsafe { SetWindowPlacement(live[*j].hwnd, &wp) }.is_ok() {
                    moved += 1;
                }
            }
            None if launch && can_launch(&w.exe) && std::path::Path::new(&w.exe).exists() && !started.iter().any(|s| s.eq_ignore_ascii_case(&w.exe)) && !keys.iter().any(|(e, _)| e.eq_ignore_ascii_case(&w.exe)) => {
                if std::process::Command::new(&w.exe).spawn().is_ok() {
                    started.push(w.exe.clone());
                }
            }
            None => {}
        }
    }
    Some((moved, started.len()))
}

/// No Wayland só o compositor move janelas: um script de uma vez só, rodado pelo KWin.
/// Ele mesmo traz para a tela o que ficou num monitor desligado.
#[cfg(target_os = "linux")]
pub fn restore(name: &str, launch: bool) -> Option<(usize, usize)> {
    use crate::linux::programas;
    let m = load_all();
    let saved = m.get(&key_of(&m, name)?)?;
    let live = abertas();
    let keys: Vec<(String, String)> = live.iter().map(|l| (l.app_id.clone(), l.titulo.clone())).collect();
    let (mut lugar, mut abriu) = (Vec::new(), Vec::<&str>::new());
    for (w, p) in saved.iter().zip(pair(saved, &keys)) {
        match p {
            Some(j) => lugar.push(serde_json::json!({"id": live[j].uuid, "x": w.x, "y": w.y, "w": w.w, "h": w.h, "s": w.show})),
            None if launch && !abriu.contains(&w.exe.as_str()) && !keys.iter().any(|k| k.0 == w.exe) => {
                if programas::da_janela(&w.exe).is_some_and(|p| programas::abrir(&p, &[]).is_ok()) {
                    abriu.push(&w.exe);
                }
            }
            None => {}
        }
    }
    let n = lugar.len();
    if n > 0 {
        let js = script(&lugar);
        std::thread::spawn(move || {
            if let Err(e) = roda_no_kwin(&js) {
                crate::log(&format!("layout: {e}"));
            }
        });
    }
    Some((n, abriu.len()))
}

#[cfg(target_os = "linux")]
fn script(lugar: &[serde_json::Value]) -> String {
    // JSON é JavaScript válido: títulos nem entram, só ids e números
    format!(
        r#"const L = {};
for (const w of workspace.windowList()) {{
    const l = L.find(l => l.id === w.internalId.toString());
    if (!l) continue;
    w.minimized = false;
    w.setMaximize(false, false);
    const t = workspace.virtualScreenGeometry;
    const x = Math.max(t.x, Math.min(l.x, t.x + t.width - l.w)), y = Math.max(t.y, Math.min(l.y, t.y + t.height - l.h));
    w.frameGeometry = {{x: x, y: y, width: l.w, height: l.h}};
    if (l.s === 3) w.setMaximize(true, true);
    if (l.s === 2) w.minimized = true;
}}
"#,
        serde_json::Value::from(lugar.to_vec())
    )
}

#[cfg(target_os = "linux")]
fn roda_no_kwin(js: &str) -> Result<(), String> {
    let e = |e: zbus::Error| e.to_string();
    let arq = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("ilhota-layout.js");
    std::fs::write(&arq, js).map_err(|e| e.to_string())?;
    let c = zbus::blocking::Connection::session().map_err(e)?;
    let s = zbus::blocking::Proxy::new(&c, "org.kde.KWin", "/Scripting", "org.kde.kwin.Scripting").map_err(e)?;
    let _ = s.call_method("unloadScript", &("ilhota-layout",));
    let id: i32 = s.call("loadScript", &(arq.to_string_lossy().as_ref(), "ilhota-layout")).map_err(e)?;
    if id < 0 {
        return Err("o KWin não aceitou o script".into());
    }
    c.call_method(Some("org.kde.KWin"), format!("/Scripting/Script{id}"), Some("org.kde.kwin.Script"), "run", &()).map_err(e)?;
    let _ = s.call_method("unloadScript", &("ilhota-layout",));
    let _ = std::fs::remove_file(arq);
    Ok(())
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
        #[cfg(windows)]
        assert!(can_launch(r"C:\x\pbi.exe") && !can_launch(r"C:\Windows\explorer.exe"));
    }
}
