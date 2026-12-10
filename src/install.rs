//! Instalação "de usuário" (sem administrador): copia o executável para
//! %LOCALAPPDATA%\Programs\Ilhota, cria o atalho no menu Iniciar e liga o
//! "iniciar com o Windows". `ilhota --install` também serve para atualizar:
//! fecha a Ilhota que está rodando, troca o executável e abre de novo.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::core::{w, Interface, HSTRING};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER};
use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegDeleteTreeW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD, REG_SZ};
use windows::Win32::UI::Shell::{IShellLinkW, ShellExecuteW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, SW_SHOWNORMAL, WM_APP};

/// Pede para a Ilhota que está rodando fechar (usado ao atualizar).
pub const WM_QUIT_APP: u32 = WM_APP + 99;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
/// Entrada em Configurações › Aplicativos › Aplicativos instalados.
const UNINSTALL_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Ilhota";

pub fn install_dir() -> PathBuf {
    crate::platform::pasta_do_usuario("LOCALAPPDATA").join("Programs").join("Ilhota")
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
    // só aponta para a instalação: um exe de Downloads ou target\ sumiria no login seguinte
    if on && !installed_exe().exists() {
        return;
    }
    unsafe {
        if on {
            set_str(RUN_KEY, "Ilhota", &format!("\"{}\"", installed_exe().display()));
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_KEY), w!("Ilhota"));
        }
    }
}

fn set_str(key: &str, name: &str, value: &str) {
    let v: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_SZ.0, Some(v.as_ptr() as *const _), (v.len() * 2) as u32);
    }
}

fn set_dword(key: &str, name: &str, value: u32) {
    unsafe {
        let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), REG_DWORD.0, Some(&value as *const u32 as *const _), 4);
    }
}

/// Registra a Ilhota em "Aplicativos instalados" (desinstalar por lá roda `--uninstall`).
fn register_uninstall(exe: &std::path::Path, ico: &std::path::Path) {
    let k = UNINSTALL_KEY;
    set_str(k, "DisplayName", "Ilhota");
    set_str(k, "DisplayVersion", env!("CARGO_PKG_VERSION"));
    set_str(k, "Publisher", "Ilhota");
    set_str(k, "DisplayIcon", &ico.display().to_string());
    set_str(k, "InstallLocation", &install_dir().display().to_string());
    set_str(k, "UninstallString", &format!("\"{}\" --uninstall", exe.display()));
    set_str(k, "URLInfoAbout", &format!("https://github.com/{}", crate::update::REPO));
    set_dword(k, "NoModify", 1);
    set_dword(k, "NoRepair", 1);
    let size_kb = std::fs::metadata(exe).map(|m| (m.len() / 1024) as u32).unwrap_or(0);
    set_dword(k, "EstimatedSize", size_kb);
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
    register_uninstall(&dest, &ico);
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
    let rodando = running();
    let fechou = !rodando || quit_running();
    if rodando && fechou {
        log.push("fechei a Ilhota".to_string());
    }
    set_autostart(false);
    log.push("desliguei o iniciar com o Windows".into());
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(UNINSTALL_KEY));
    }
    if let Some(l) = shortcut_path() {
        if std::fs::remove_file(l).is_ok() {
            log.push("removi o atalho do menu Iniciar".into());
        }
    }
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let inside = me.is_some_and(|m| install_dir().canonicalize().is_ok_and(|d| m.starts_with(d)));
    if !inside && std::fs::remove_dir_all(install_dir()).is_ok() {
        log.push(format!("apaguei {}", install_dir().display()));
    } else if inside && fechou {
        // o próprio executável está na pasta: apaga logo depois de sair
        use std::os::windows::process::CommandExt;
        let dir = install_dir();
        let _ = std::process::Command::new("cmd.exe").raw_arg(format!("/c ping 127.0.0.1 -n 3 >nul & rmdir /s /q \"{}\"", dir.display())).creation_flags(0x0800_0000).spawn();
        log.push(format!("a pasta {} some em alguns segundos", dir.display()));
    } else if !fechou {
        // exe travado: a pasta não some, então não prometer a remoção
        log.push(format!("a Ilhota não fechou: feche-a pela bandeja e apague a pasta {} depois", install_dir().display()));
    } else {
        log.push(format!("pode apagar a pasta {}", install_dir().display()));
    }
    log.push("a configuração fica em %APPDATA%\\Ilhota".into());
    log.join("\n")
}

/// Aberta com dois cliques fora da pasta de instalação (ex.: em Downloads):
/// pergunta se instala. `true` = instalou (ou falhou e avisou): não abre esta cópia.
pub fn offer_install() -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_ICONERROR, MB_ICONQUESTION, MB_OK, MB_YESNO};
    let Ok(me) = std::env::current_exe() else { return false };
    let low = me.display().to_string().to_lowercase();
    if low.contains("\\target\\") || me.canonicalize().ok() == installed_exe().canonicalize().ok() {
        return false; // build de desenvolvimento ou já é a instalada
    }
    let update = installed_exe().exists();
    let text = if update {
        format!("A Ilhota já está instalada. Trocar pela versão {} deste arquivo?\n\nSim: atualiza e abre.\nNão: só abre este arquivo agora.", env!("CARGO_PKG_VERSION"))
    } else {
        format!("Instalar a Ilhota {}?\n\nFica em {}, no menu Iniciar e abre com o Windows (sem precisar de administrador). Dá para desinstalar em Configurações › Aplicativos.\n\nSim: instala e abre.\nNão: só abre este arquivo agora.", env!("CARGO_PKG_VERSION"), install_dir().display())
    };
    // sem Cancelar: Não e o X abrem só este arquivo, como o texto diz
    let r = unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Ilhota"), MB_YESNO | MB_ICONQUESTION) };
    if r != IDYES {
        return false;
    }
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    if let Err(e) = install(true) {
        unsafe {
            MessageBoxW(None, &HSTRING::from(format!("Não consegui instalar: {e}")), w!("Ilhota"), MB_OK | MB_ICONERROR);
        }
    }
    true
}

/// Sem console (ex.: desinstalar por Configurações › Aplicativos): mostra numa caixa.
pub fn tell(text: &str) {
    use windows::Win32::System::Console::GetConsoleWindow;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
    if unsafe { GetConsoleWindow() }.0.is_null() {
        unsafe {
            MessageBoxW(None, &HSTRING::from(text), w!("Ilhota"), MB_OK | MB_ICONINFORMATION);
        }
    } else {
        println!("{text}");
    }
}
