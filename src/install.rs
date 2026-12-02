//! Instalação "de usuário" (sem administrador): copia o executável para
//! %LOCALAPPDATA%\Programs\Ilhota, cria o atalho no menu Iniciar e liga o
//! "iniciar com o Windows". `ilhota --install` também serve para atualizar:
//! fecha a Ilhota que está rodando, troca o executável e abre de novo.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, HSTRING};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
use windows::Win32::UI::Shell::{IShellLinkW, ShellExecuteW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, SW_SHOWNORMAL, WM_APP};

/// Pede para a Ilhota que está rodando fechar (usado ao atualizar).
pub const WM_QUIT_APP: u32 = WM_APP + 99;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";

pub fn install_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
    base.join("Programs").join("Ilhota")
}

pub fn installed_exe() -> PathBuf {
    install_dir().join("ilhota.exe")
}

fn shortcut_path() -> Option<PathBuf> {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from)?;
    Some(appdata.join("Microsoft\\Windows\\Start Menu\\Programs\\Ilhota.lnk"))
}

/// Liga/desliga o "iniciar com o Windows" (chave Run do usuário).
pub fn set_autostart(on: bool) {
    unsafe {
        if on {
            let exe = if installed_exe().exists() { installed_exe() } else { std::env::current_exe().unwrap_or_else(|_| installed_exe()) };
            let value: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain(std::iter::once(0)).collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), w!("Ilhota"), REG_SZ.0, Some(value.as_ptr() as *const _), (value.len() * 2) as u32);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), w!("Ilhota"));
        }
    }
}

fn running() -> bool {
    unsafe { FindWindowW(w!("IlhotaWindow"), None).is_ok_and(|h| !h.0.is_null()) }
}

/// Fecha a Ilhota que está rodando e espera ela sair.
fn quit_running() -> bool {
    unsafe {
        if let Ok(h) = FindWindowW(w!("IlhotaWindow"), None) {
            if !h.0.is_null() {
                let _ = PostMessageW(h, WM_QUIT_APP, WPARAM(0), LPARAM(0));
            }
        }
    }
    let start = Instant::now();
    while running() {
        if start.elapsed() > Duration::from_secs(8) {
            // versão antiga que não entende o pedido: encerra o processo dela
            if !terminate_running() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(500));
            if running() {
                return false;
            }
            break;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    std::thread::sleep(Duration::from_millis(400)); // o processo solta o arquivo
    true
}

/// Encerra os processos que têm a janela da Ilhota (só o nosso próprio programa).
fn terminate_running() -> bool {
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    let mut any = false;
    for _ in 0..4 {
        let Ok(h) = (unsafe { FindWindowW(w!("IlhotaWindow"), None) }) else { break };
        if h.0.is_null() {
            break;
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid == 0 || pid == std::process::id() {
                break;
            }
            if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                any |= TerminateProcess(p, 0).is_ok();
                let _ = windows::Win32::Foundation::CloseHandle(p);
            }
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    any
}

fn make_shortcut(exe: &std::path::Path, ico: &std::path::Path) -> Result<(), String> {
    let lnk = shortcut_path().ok_or("sem pasta do menu Iniciar")?;
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        link.SetPath(&HSTRING::from(exe.as_os_str())).map_err(|e| e.to_string())?;
        let _ = link.SetWorkingDirectory(&HSTRING::from(install_dir().as_os_str()));
        let _ = link.SetDescription(w!("Ilhota: notch / ilha dinâmica para o Windows"));
        let _ = link.SetIconLocation(&HSTRING::from(ico.as_os_str()), 0);
        let file: IPersistFile = link.cast().map_err(|e| e.to_string())?;
        file.Save(&HSTRING::from(lnk.as_os_str()), true).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// `ilhota --install`: instala ou atualiza. Devolve um resumo para o console.
pub fn install(start: bool) -> Result<String, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let dest = installed_exe();
    let mut log = Vec::new();
    if running() {
        if !quit_running() {
            return Err("a Ilhota aberta não fechou; feche pela bandeja e tente de novo".into());
        }
        log.push("fechei a Ilhota que estava aberta".to_string());
    }
    std::fs::create_dir_all(install_dir()).map_err(|e| e.to_string())?;
    let same = me.canonicalize().ok() == dest.canonicalize().ok();
    if !same {
        let mut ok = false;
        for _ in 0..20 {
            if std::fs::copy(&me, &dest).is_ok() {
                ok = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if !ok {
            return Err(format!("não consegui copiar para {}", dest.display()));
        }
        log.push(format!("copiei o executável para {}", dest.display()));
    }
    let ico = install_dir().join("ilhota.ico");
    if let Some(bytes) = crate::icon::ico_bytes(&install_dir()) {
        let _ = std::fs::write(&ico, bytes);
    }
    match make_shortcut(&dest, &ico) {
        Ok(()) => log.push("criei o atalho \"Ilhota\" no menu Iniciar".into()),
        Err(e) => log.push(format!("atalho do menu Iniciar falhou: {e}")),
    }
    let (cfg, _) = crate::config::load();
    set_autostart(cfg.start_with_windows);
    if cfg.start_with_windows {
        log.push("ligada para iniciar com o Windows".into());
    }
    if start {
        unsafe {
            ShellExecuteW(None, w!("open"), &HSTRING::from(dest.as_os_str()), None, &HSTRING::from(install_dir().as_os_str()), SW_SHOWNORMAL);
        }
        log.push("abri a Ilhota instalada".into());
    }
    Ok(log.join("\n"))
}

/// `ilhota --uninstall`: tira atalho e início automático (a configuração fica).
pub fn uninstall() -> String {
    let mut log = Vec::new();
    if running() && quit_running() {
        log.push("fechei a Ilhota".to_string());
    }
    set_autostart(false);
    log.push("desliguei o iniciar com o Windows".into());
    if let Some(l) = shortcut_path() {
        if std::fs::remove_file(l).is_ok() {
            log.push("removi o atalho do menu Iniciar".into());
        }
    }
    let me = std::env::current_exe().ok();
    if me.as_deref() != Some(installed_exe().as_path()) && std::fs::remove_dir_all(install_dir()).is_ok() {
        log.push(format!("apaguei {}", install_dir().display()));
    } else {
        log.push(format!("pode apagar a pasta {} (a configuração fica em %APPDATA%\\Ilhota)", install_dir().display()));
    }
    log.join("\n")
}
