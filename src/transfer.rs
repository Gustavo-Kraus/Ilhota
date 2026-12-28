//! Downloads e cópias em andamento (barrinha na ilha fechada).
//!
//! - Downloads: arquivos temporários dos navegadores na pasta Downloads
//!   (`.crdownload` do Chrome/Edge/Brave, `.part` do Firefox...). O tamanho final
//!   não aparece no disco, então mostra quanto já baixou e a velocidade.
//! - Cópias do Explorer: a janela de progresso ("OperationStatusWindow") tem a
//!   porcentagem no título ("45% concluído").
//!
//! Uma thread vigia a pasta Downloads e a ilha só consulta (`poll`) enquanto
//! algo está em andamento.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;
use crate::platform::WM_APP;
#[cfg(windows)]
use windows::Win32::Foundation::HWND;
#[cfg(not(windows))]
use crate::linux::w32::HWND;

/// Algo mudou em Downloads ou apareceu uma janela de cópia: consulte.
pub const WM_TRANSFER: u32 = WM_APP + 63;

const TEMP_EXT: &[&str] = &["crdownload", "part", "partial", "download", "opdownload"];
#[cfg(windows)]
pub const COPY_CLASS: &str = "OperationStatusWindow";

#[derive(Clone, Debug)]
pub struct Transfer {
    pub key: String,
    pub name: String,
    /// 0..1 quando se sabe (cópias); downloads não dizem o total.
    pub pct: Option<f32>,
    pub bytes: u64,
    /// bytes/s (downloads).
    pub speed: f64,
    pub copy: bool,
}

pub enum Finished {
    Download(PathBuf),
    Copy,
}

struct Seen {
    bytes: u64,
    at: Instant,
    speed: f64,
    name: String,
}

pub struct Watch {
    downloads: Option<PathBuf>,
    seen: HashMap<PathBuf, Seen>,
    copies: HashMap<isize, f32>,
}

impl Watch {
    pub fn start(hwnd: HWND) -> Watch {
        let downloads = pasta();
        if let Some(dir) = &downloads {
            vigiar(dir, hwnd);
        }
        Watch { downloads, seen: HashMap::new(), copies: HashMap::new() }
    }

    /// O que está em andamento agora e o que acabou desde a última consulta.
    pub fn poll(&mut self) -> (Vec<Transfer>, Vec<Finished>) {
        let mut list = Vec::new();
        let mut done = Vec::new();

        // ---- downloads ----
        let mut now_seen = HashMap::new();
        if let Some(dir) = &self.downloads {
            for de in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = de.path();
                let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if !TEMP_EXT.contains(&ext.as_str()) {
                    continue;
                }
                let bytes = de.metadata().map(|m| m.len()).unwrap_or(0);
                let name = download_name(&path);
                let (speed, prev_bytes, prev_at) = match self.seen.get(&path) {
                    Some(s) => (s.speed, s.bytes, s.at),
                    None => (0.0, bytes, Instant::now()),
                };
                let dt = prev_at.elapsed().as_secs_f64();
                let speed = if dt > 0.3 { 0.5 * speed + 0.5 * (bytes.saturating_sub(prev_bytes) as f64 / dt) } else { speed };
                let (b, at) = if dt > 0.3 { (bytes, Instant::now()) } else { (prev_bytes, prev_at) };
                list.push(Transfer { key: path.display().to_string(), name: name.clone(), pct: None, bytes, speed, copy: false });
                now_seen.insert(path, Seen { bytes: b, at, speed, name });
            }
        }
        for (path, s) in self.seen.drain() {
            if !now_seen.contains_key(&path) {
                // sumiu o temporário: terminou se o arquivo final apareceu
                if let Some(final_name) = finished_name(&path, &s.name) {
                    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
                    done.push(Finished::Download(dir.join(final_name)));
                }
            }
        }
        self.seen = now_seen;

        // ---- cópias do Explorer ----
        let mut copies = HashMap::new();
        for (h, title) in janelas_de_copia() {
            let pct = percent(&title);
            let last = pct.or_else(|| self.copies.get(&h).copied()).unwrap_or(0.0);
            copies.insert(h, last);
            list.push(Transfer { key: format!("copy:{h}"), name: "Copiando arquivos".into(), pct, bytes: 0, speed: 0.0, copy: true });
        }
        for (h, last) in self.copies.drain() {
            if !copies.contains_key(&h) && last >= 0.9 {
                done.push(Finished::Copy);
            }
        }
        self.copies = copies;
        (list, done)
    }
}

#[cfg(windows)]
pub fn pasta() -> Option<PathBuf> {
    crate::explorer::fs::known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads)
}

#[cfg(windows)]
fn vigiar(dir: &Path, hwnd: HWND) {
    use windows::core::HSTRING;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::Storage::FileSystem::{FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_SIZE};
    use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};
    use windows::Win32::UI::WindowsAndMessaging::PostMessageW;
    let (dir, raw) = (dir.to_path_buf(), hwnd.0 as isize);
    let _ = std::thread::Builder::new().name("downloads".into()).spawn(move || unsafe {
        // se a vigia quebrar, fecha o handle e reabre depois de uma pausa; sem reabrir, para com log
        loop {
            let Ok(h) = FindFirstChangeNotificationW(&HSTRING::from(dir.as_os_str()), false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE) else {
                crate::log("downloads: não consegui vigiar a pasta de Downloads");
                return;
            };
            loop {
                WaitForSingleObject(h, INFINITE);
                let _ = PostMessageW(HWND(raw as _), WM_TRANSFER, WPARAM(0), LPARAM(0));
                // um download avisa a cada pedacinho: no máximo 2 por segundo
                std::thread::sleep(std::time::Duration::from_millis(500));
                if FindNextChangeNotification(h).is_err() {
                    break;
                }
            }
            let _ = FindCloseChangeNotification(h);
            crate::log("downloads: a vigia da pasta parou; tentando de novo");
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}

#[cfg(windows)]
fn janelas_de_copia() -> Vec<(isize, String)> {
    use windows::Win32::Foundation::{BOOL, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowTextW, IsWindowVisible};
    unsafe extern "system" fn enum_copy(h: HWND, lp: LPARAM) -> BOOL {
        let mut buf = [0u16; 64];
        let n = GetClassNameW(h, &mut buf) as usize;
        if String::from_utf16_lossy(&buf[..n]) == COPY_CLASS && IsWindowVisible(h).as_bool() {
            let mut t = [0u16; 256];
            let tn = GetWindowTextW(h, &mut t) as usize;
            let v = &mut *(lp.0 as *mut Vec<(isize, String)>);
            v.push((h.0 as isize, String::from_utf16_lossy(&t[..tn])));
        }
        BOOL(1)
    }
    let mut wins: Vec<(isize, String)> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(enum_copy), LPARAM(&mut wins as *mut _ as isize));
    }
    wins
}

#[cfg(target_os = "linux")]
pub fn pasta() -> Option<PathBuf> {
    crate::linux::pastas::de("DOWNLOAD")
}

#[cfg(target_os = "linux")]
fn vigiar(dir: &Path, _: HWND) {
    let ev = libc::IN_CREATE | libc::IN_MODIFY | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO;
    crate::linux::inotify::vigiar("downloads", &[dir], ev, || {
        crate::platform::post(0, WM_TRANSFER, 0, 0);
        std::thread::sleep(std::time::Duration::from_millis(500)); // no máximo 2 avisos por segundo
        true
    });
}

/// O Plasma já mostra o progresso das cópias nas notificações dele.
#[cfg(target_os = "linux")]
fn janelas_de_copia() -> Vec<(isize, String)> {
    Vec::new()
}

/// "45% concluído" → 0.45; "12,5% concluído" (vírgula decimal) → 0.125.
pub fn percent(title: &str) -> Option<f32> {
    let i = title.find('%')?;
    let num: String = title[..i].chars().rev().take_while(|c| c.is_ascii_digit() || *c == ',' || *c == '.').collect::<Vec<_>>().into_iter().rev().collect();
    let num = num.trim_start_matches([',', '.']).replace(',', ".");
    num.parse::<f32>().ok().map(|v| (v / 100.0).clamp(0.0, 1.0))
}

/// Nome que o usuário reconhece: "relatorio.pdf.crdownload" → "relatorio.pdf".
pub fn download_name(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let low = stem.to_lowercase();
    if low.starts_with("não confirmado") || low.starts_with("unconfirmed") || stem.is_empty() {
        "arquivo".into()
    } else {
        stem
    }
}

fn finished_name(temp: &Path, name: &str) -> Option<String> {
    let dir = temp.parent()?;
    if name != "arquivo" {
        return dir.join(name).exists().then(|| name.to_string());
    }
    // temporário sem nome ainda: o único arquivo novo (não temporário) da pasta; se houver mais de um, não chuta
    let is_temp = |p: &Path| p.extension().is_some_and(|e| TEMP_EXT.contains(&e.to_string_lossy().to_lowercase().as_str()));
    let novos: Vec<_> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|d| d.file_type().is_ok_and(|t| t.is_file()) && !is_temp(&d.path()))
        .filter(|d| d.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|e| e.as_secs() < 10))
        .collect();
    match novos.as_slice() {
        [unico] => Some(unico.file_name().to_string_lossy().to_string()),
        _ => None,
    }
}

pub fn speed_text(bps: f64) -> String {
    if bps < 1.0 {
        return String::new();
    }
    format!("{}/s", crate::explorer::fs::size_text(bps as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(percent("45% concluído"), Some(0.45));
        assert_eq!(percent("Copiando 100% concluído"), Some(1.0));
        assert_eq!(percent("Calculando..."), None);
        assert_eq!(percent("12,5% concluído"), Some(0.125));
        assert_eq!(percent(",45%"), Some(0.45));
    }

    #[test]
    fn names() {
        assert_eq!(download_name(Path::new(r"relatorio.pdf.crdownload")), "relatorio.pdf");
        assert_eq!(download_name(Path::new(r"Não confirmado 123456.crdownload")), "arquivo");
        assert_eq!(download_name(Path::new(r"video.mp4.part")), "video.mp4");
    }
}

#[cfg(all(test, windows))]
mod live {
    #[test]
    #[ignore]
    fn poll_downloads() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let mut w = super::Watch::start(windows::Win32::Foundation::HWND::default());
        println!("downloads = {:?}", w.downloads);
        let tmp = w.downloads.clone().unwrap().join("teste-ilhota2.bin.crdownload");
        std::fs::write(&tmp, vec![0u8; 1000]).unwrap();
        let (l, _) = w.poll();
        println!("lista = {:?}", l);
        std::fs::remove_file(&tmp).unwrap();
    }
}
