//! Camada fina entre Windows e Linux para o que os módulos comuns precisam:
//! mandar um aviso para a janela, hora local e abrir links/arquivos.
//!
//! No Windows, `post` é o `PostMessageW` de sempre. No Linux os avisos entram
//! numa fila e acordam o laço de eventos (Wayland), que chama `take_messages`.

pub const WM_APP: u32 = 0x8000;

/// Avisa a janela (`hwnd` é o identificador do Windows; ignorado no Linux).
#[cfg(windows)]
pub fn post(hwnd: isize, msg: u32, wp: usize, lp: isize) {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(HWND(hwnd as _), msg, WPARAM(wp), LPARAM(lp));
    }
}

#[cfg(not(windows))]
mod queue {
    use std::sync::{Mutex, OnceLock};
    pub static QUEUE: Mutex<Vec<(u32, usize, isize)>> = Mutex::new(Vec::new());
    pub static WAKE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
}

#[cfg(not(windows))]
pub fn post(_hwnd: isize, msg: u32, wp: usize, lp: isize) {
    queue::QUEUE.lock().unwrap().push((msg, wp, lp));
    if let Some(w) = queue::WAKE.get() {
        w();
    }
}

/// Linux: quem acorda o laço de eventos quando chega aviso.
#[cfg(not(windows))]
pub fn set_waker(f: impl Fn() + Send + Sync + 'static) {
    let _ = queue::WAKE.set(Box::new(f));
}

/// Linux: avisos pendentes (mensagem, wparam, lparam).
#[cfg(not(windows))]
pub fn take_messages() -> Vec<(u32, usize, isize)> {
    std::mem::take(&mut *queue::QUEUE.lock().unwrap())
}

/// Hora local com os mesmos nomes de campo do `SYSTEMTIME` do Windows.
#[derive(Clone, Copy, Debug, Default)]
#[allow(non_snake_case, dead_code)]
pub struct LocalTime {
    pub wYear: u16,
    pub wMonth: u16,
    /// 0 = domingo.
    pub wDayOfWeek: u16,
    pub wDay: u16,
    pub wHour: u16,
    pub wMinute: u16,
    pub wSecond: u16,
    pub wMilliseconds: u16,
}

#[cfg(windows)]
pub fn local_time() -> LocalTime {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    LocalTime { wYear: t.wYear, wMonth: t.wMonth, wDayOfWeek: t.wDayOfWeek, wDay: t.wDay, wHour: t.wHour, wMinute: t.wMinute, wSecond: t.wSecond, wMilliseconds: t.wMilliseconds }
}

#[cfg(not(windows))]
pub fn local_time() -> LocalTime {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        libc::localtime_r(&secs, &mut tm);
    }
    LocalTime {
        wYear: (tm.tm_year + 1900) as u16,
        wMonth: (tm.tm_mon + 1) as u16,
        wDayOfWeek: tm.tm_wday as u16,
        wDay: tm.tm_mday as u16,
        wHour: tm.tm_hour as u16,
        wMinute: tm.tm_min as u16,
        wSecond: tm.tm_sec as u16,
        wMilliseconds: now.subsec_millis() as u16,
    }
}

/// Agora em unidades de 100 ns desde 1601 (o `FILETIME` do Windows).
pub fn filetime_now() -> i64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    (unix.as_nanos() / 100) as i64 + 116_444_736_000_000_000
}

/// Abre um link, arquivo ou pasta com o programa padrão.
pub fn open(target: &str) {
    #[cfg(windows)]
    unsafe {
        use windows::core::{w, HSTRING};
        windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
    }
    #[cfg(not(windows))]
    {
        // espera o xdg-open numa thread: sem isso cada abertura deixa um processo zumbi
        let t = target.to_owned();
        let _ = std::thread::spawn(move || {
            let _ = std::process::Command::new("xdg-open").arg(t).status();
        });
    }
}

/// Nome do computador na rede.
pub fn nome_do_pc() -> String {
    #[cfg(windows)]
    let n = std::env::var("COMPUTERNAME").ok();
    #[cfg(not(windows))]
    let n = std::fs::read_to_string("/proc/sys/kernel/hostname").ok();
    n.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| "Ilhota".into())
}

/// Abre um link e diz se deu (falso = sem navegador padrão).
pub fn abriu(url: &str) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::core::{w, HSTRING};
        let r = windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &HSTRING::from(url), None, None, windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL);
        r.0 as usize > 32 // até 32 é erro
    }
    #[cfg(not(windows))]
    std::process::Command::new("xdg-open").arg(url).status().is_ok_and(|s| s.success())
}

/// Pasta do usuário dada por uma variável (APPDATA, LOCALAPPDATA). Sem ela, sai com
/// erro em vez de gravar no diretório atual.
#[cfg(windows)]
pub fn pasta_do_usuario(var: &str) -> std::path::PathBuf {
    std::env::var_os(var).map(std::path::PathBuf::from).unwrap_or_else(|| {
        eprintln!("Ilhota: a variável {var} não existe; não dá para achar a pasta do usuário.");
        std::process::exit(1)
    })
}

/// Pasta de configuração: %APPDATA%\Ilhota ou ~/.config/ilhota.
pub fn config_dir() -> std::path::PathBuf {
    // testes e scripts nunca tocam a configuração/log reais do usuário
    if cfg!(test) {
        return std::env::temp_dir().join("ilhota-config-teste");
    }
    if let Some(d) = std::env::var_os("ILHOTA_DIR") {
        return d.into();
    }
    #[cfg(windows)]
    {
        pasta_do_usuario("APPDATA").join("Ilhota")
    }
    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config"))).unwrap_or_else(|| ".".into());
        base.join("ilhota")
    }
}

/// Texto que muda com o sistema.
pub const fn por_sistema(windows: &'static str, linux: &'static str) -> &'static str {
    if cfg!(windows) { windows } else { linux }
}
