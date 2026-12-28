//! Pastas do usuário (xdg-user-dirs): Downloads, Imagens… com o nome no idioma dele.

use std::path::PathBuf;

pub fn casa() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

/// `nome`: DESKTOP, DOCUMENTS, DOWNLOAD, MUSIC, PICTURES, VIDEOS.
pub fn de(nome: &str) -> Option<PathBuf> {
    let cfg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| casa().join(".config"));
    let p = achar(&std::fs::read_to_string(cfg.join("user-dirs.dirs")).unwrap_or_default(), nome, &casa())
        .unwrap_or_else(|| casa().join(match nome {
            "DESKTOP" => "Desktop",
            "DOCUMENTS" => "Documents",
            "DOWNLOAD" => "Downloads",
            "MUSIC" => "Music",
            "PICTURES" => "Pictures",
            _ => "Videos",
        }));
    // apontar para a própria pasta pessoal é o jeito do XDG dizer "não tenho"
    (p.is_dir() && p != casa()).then_some(p)
}

fn achar(txt: &str, nome: &str, casa: &std::path::Path) -> Option<PathBuf> {
    let v = txt.lines().find_map(|l| l.trim().strip_prefix("XDG_")?.strip_prefix(nome)?.strip_prefix("_DIR="))?.trim_matches('"');
    Some(match v.strip_prefix("$HOME") {
        Some(r) => casa.join(r.trim_matches('/')),
        None => PathBuf::from(v),
    })
}

#[cfg(test)]
#[test]
fn le_o_arquivo_do_xdg() {
    let t = "# x\nXDG_DESKTOP_DIR=\"$HOME/Área de trabalho\"\nXDG_MUSIC_DIR=\"/dados/som\"\n";
    let c = std::path::Path::new("/home/a");
    assert_eq!(achar(t, "DESKTOP", c), Some("/home/a/Área de trabalho".into()));
    assert_eq!(achar(t, "MUSIC", c), Some("/dados/som".into()));
    assert_eq!(achar(t, "VIDEOS", c), None);
}
