//! Terminal padrão do usuário.

use std::path::{Path, PathBuf};
use std::process::Command;

pub fn no_path(nome: &str) -> Option<PathBuf> {
    if nome.contains('/') {
        return Some(PathBuf::from(nome)).filter(|p| p.is_file());
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(nome)).find(|p| p.is_file())
}

/// Valor de `chave` na seção `[secao]` de um arquivo .ini do KDE.
pub fn kde(arquivo: &str, secao: &str, chave: &str) -> Option<String> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))?;
    // o que vem do tema global fica em kdedefaults; o que a pessoa mudou à mão ganha
    [base.join(arquivo), base.join("kdedefaults").join(arquivo)].iter().find_map(|p| valor_ini(&std::fs::read_to_string(p).ok()?, secao, chave))
}

pub fn valor_ini(texto: &str, secao: &str, chave: &str) -> Option<String> {
    let mut dentro = false;
    for l in texto.lines().map(str::trim) {
        if let Some(s) = l.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            dentro = s == secao;
        } else if dentro {
            if let Some((k, v)) = l.split_once('=') {
                if k.trim() == chave {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

/// Comando que abre o terminal em `pasta`, rodando `args` se houver.
pub fn comando(titulo: Option<&str>, pasta: Option<&Path>, args: &[String]) -> Option<Command> {
    let preferido = kde("kdeglobals", "General", "TerminalApplication").or_else(|| std::env::var("TERMINAL").ok());
    let nomes = preferido.iter().map(String::as_str).chain(["konsole", "ghostty", "kitty", "alacritty", "wezterm", "foot", "gnome-terminal", "xfce4-terminal", "xterm"]);
    let (nome, exe) = nomes.filter_map(|n| n.split_whitespace().next()).find_map(|n| Some((n.rsplit('/').next()?.to_string(), no_path(n)?)))?;
    let mut c = Command::new(exe);
    if let Some(p) = pasta {
        c.current_dir(p);
        match nome.as_str() {
            "konsole" => drop(c.arg("--workdir").arg(p)),
            "gnome-terminal" => drop(c.arg(format!("--working-directory={}", p.display()))),
            _ => {}
        }
    }
    if let (Some(t), "konsole") = (titulo, nome.as_str()) {
        c.args(["-p", &format!("tabtitle={}", t.replace(['=', ';'], " "))]);
    }
    if !args.is_empty() {
        match nome.as_str() {
            "gnome-terminal" => drop(c.arg("--")),
            "wezterm" => drop(c.args(["start", "--"])),
            "kitty" | "foot" => {}
            _ => drop(c.arg("-e")),
        }
        c.args(args);
    }
    Some(c)
}

/// Roda sem deixar processo zumbi quando ele terminar.
pub fn soltar(mut c: Command) -> std::io::Result<()> {
    use std::process::Stdio;
    let mut filho = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let _ = std::thread::Builder::new().name("filho".into()).stack_size(64 * 1024).spawn(move || filho.wait());
    Ok(())
}

#[cfg(test)]
mod testes {
    #[test]
    fn le_ini_do_kde() {
        let t = "[A]\nx=1\n[General]\nTerminalApplication = kitty --single\n[B]\nTerminalApplication=z";
        assert_eq!(super::valor_ini(t, "General", "TerminalApplication").as_deref(), Some("kitty --single"));
        assert_eq!(super::valor_ini(t, "B", "x"), None);
    }
}
