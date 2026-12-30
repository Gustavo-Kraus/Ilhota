//! Instalação no Linux, sem root: tudo dentro da pasta do usuário.
//!
//! - executável em ~/.local/bin/ilhota
//! - atalho no menu (~/.local/share/applications) e no início da sessão (~/.config/autostart)
//! - uma Ilhota por vez: o PID fica em ~/.local/share/ilhota/pid

use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/share")).join("ilhota")
}

fn bin_path() -> PathBuf {
    home().join(".local/bin/ilhota")
}

/// Pasta de config do XDG, sem passar por `config_dir()` (que muda com ILHOTA_DIR).
fn autostart_path() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(".config")).join("autostart/ilhota.desktop")
}

fn menu_path() -> PathBuf {
    data_dir().parent().map(Path::to_path_buf).unwrap_or_default().join("applications/ilhota.desktop")
}

fn pid_path() -> PathBuf {
    // config à parte (ILHOTA_DIR) é outra ilha: não disputa a trava com a instalada
    if std::env::var_os("ILHOTA_DIR").is_some() { crate::config::dir() } else { data_dir() }.join("pid")
}

/// Caminho para o `Exec=`: entre aspas, com `"`, `` ` ``, `$`, `\` e `%` escapados
/// (a spec pede isso; sem aspas um espaço no caminho corta o comando).
fn exec_quote(p: &Path) -> String {
    let mut s = String::from("\"");
    for c in p.display().to_string().chars() {
        match c {
            '%' => s.push_str("%%"),
            // no arquivo: barra escapada (\\) seguida do caractere reservado
            '"' | '`' | '$' => {
                s.push_str("\\\\");
                s.push(c);
            }
            '\\' => s.push_str("\\\\\\\\"),
            _ => s.push(c),
        }
    }
    s.push('"');
    s
}

fn desktop_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Ilhota\nComment=Ilha dinâmica no topo da tela\nExec={}\nIcon=media-playback-start\nTerminal=false\nCategories=Utility;\nX-KDE-autostart-after=panel\nX-KDE-Wayland-Interfaces=org_kde_plasma_window_management\n",
        exec_quote(exe)
    )
}

/// Pedido para fechar (SIGTERM, atualização).
pub const WM_QUIT_APP: u32 = crate::platform::WM_APP + 99;

/// Abrir junto com a sessão. Só a cópia instalada mexe nisso.
pub fn set_autostart(on: bool) {
    let p = autostart_path();
    if !crate::update::is_installed_copy() {
        return;
    }
    // a atualização só troca o executável: um atalho antigo não tem a permissão que o KWin
    // exige para mostrar a lista de janelas
    for a in [menu_path(), p.clone()] {
        if std::fs::read_to_string(&a).is_ok_and(|t| !t.contains("X-KDE-Wayland-Interfaces")) {
            let _ = std::fs::write(&a, desktop_entry(&bin_path()));
        }
    }
    if on == p.exists() {
        return;
    }
    let r = if on { std::fs::write(&p, desktop_entry(&bin_path())) } else { std::fs::remove_file(&p) };
    if let Err(e) = r {
        crate::log(&format!("início automático: {e}"));
    }
}

/// SIGTERM e Ctrl+C fecham direito, salvando o que falta. Chamar antes de criar threads.
pub fn sinais() {
    unsafe {
        let mut s: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut s);
        libc::sigaddset(&mut s, libc::SIGTERM);
        libc::sigaddset(&mut s, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &s, std::ptr::null_mut());
        let _ = std::thread::Builder::new().name("sinais".into()).spawn(move || {
            let mut n = 0;
            libc::sigwait(&s, &mut n);
            crate::platform::post(0, WM_QUIT_APP, 0, 0);
            // a ilha travou: não fica presa
            std::thread::sleep(std::time::Duration::from_secs(3));
            std::process::exit(1);
        });
    }
}

/// PID da Ilhota que está rodando agora (se for mesmo ela).
fn running_pid() -> Option<i32> {
    let pid: i32 = std::fs::read_to_string(pid_path()).ok()?.trim().parse().ok()?;
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    // zumbi (caiu e o pai ainda não recolheu) não conta como aberta
    (pid != std::process::id() as i32 && comm.trim().starts_with("ilhota") && crate::queda::vivo(pid as u32)).then_some(pid)
}

fn stop_running() {
    if let Some(pid) = running_pid() {
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
        for _ in 0..30 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if running_pid().is_none() {
                break;
            }
        }
    }
}

/// Trava do PID, mantida até o processo sair (sem ela, duas inicializações quase juntas passam).
static TRAVA: std::sync::OnceLock<std::fs::File> = std::sync::OnceLock::new();

/// Começo do app: se já tem outra rodando, sai. Senão marca o PID.
pub fn claim_single_instance() -> bool {
    use std::io::Write;
    use std::os::unix::io::AsRawFd;
    let _ = std::fs::create_dir_all(data_dir());
    let Ok(mut f) = std::fs::OpenOptions::new().create(true).read(true).write(true).truncate(false).open(pid_path()) else { return true };
    // flock é atômico; running_pid cobre a instância de versão antiga, sem trava
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 || running_pid().is_some() {
        return false;
    }
    let _ = f.set_len(0);
    let _ = f.write_all(std::process::id().to_string().as_bytes());
    let _ = TRAVA.set(f);
    true
}

/// `ilhota --install`: copia, cria os atalhos, fecha a antiga e abre a nova.
pub fn install() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let dest = bin_path();
    std::fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    if me.canonicalize().ok() != dest.canonicalize().ok() {
        // copia ao lado e renomeia: troca mesmo com a antiga rodando
        let tmp = dest.with_extension("novo");
        std::fs::copy(&me, &tmp).map_err(|e| format!("copiar para {}: {e}", dest.display()))?;
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755));
        std::fs::rename(&tmp, &dest).map_err(|e| e.to_string())?;
    }
    for p in [autostart_path(), menu_path()] {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        std::fs::write(&p, desktop_entry(&dest)).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    stop_running();
    let _ = std::fs::remove_dir_all(crate::update::staging_dir());
    std::process::Command::new(&dest).spawn().map_err(|e| e.to_string())?;
    println!("Ilhota instalada em {} e abrindo. Ela abre sozinha quando você entra no Plasma.", dest.display());
    Ok(())
}

/// `ilhota --uninstall`: fecha e apaga executável e atalhos (a configuração fica).
pub fn uninstall() {
    stop_running();
    for p in [bin_path(), autostart_path(), menu_path(), pid_path()] {
        let _ = std::fs::remove_file(p);
    }
    println!("Ilhota removida. A configuração continua em {}.", crate::platform::config_dir().display());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_com_aspas_e_escapes() {
        assert_eq!(exec_quote(Path::new("/home/joao/ilhota")), "\"/home/joao/ilhota\"");
        assert_eq!(exec_quote(Path::new("/home/Joao Silva/100%/$x")), r#""/home/Joao Silva/100%%/\\$x""#);
    }
}
