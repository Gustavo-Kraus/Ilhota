//! Atualização automática pelos Releases do GitHub.
//!
//! De 12 em 12 horas (e pelo menu da bandeja) pergunta qual é o último release;
//! se for mais novo que este executável, baixa o `ilhota.exe` do release, confere
//! o SHA-256 com o `ilhota.exe.sha256` publicado junto e avisa na ilha. Clicar
//! no aviso roda o novo executável com `--install`, que fecha esta Ilhota, troca
//! o arquivo e abre a nova. Só roda na cópia instalada (nunca em `target\`).
//!
//! A parte de decidir (versões, escolher o arquivo do release) é pura e serve
//! igual no Linux; lá o arquivo do release vai ser outro (`ilhota-linux-x86_64`).

use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const REPO: &str = "Gustavo-Kraus/Ilhota";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[cfg(windows)]
pub const ASSET: &str = "ilhota.exe";
#[cfg(not(windows))]
pub const ASSET: &str = "ilhota-linux-x86_64";

/// "v1.2.3", "1.2", "0.3.0-beta" → (1,2,3) / (1,2,0) / (0,3,0).
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u32>());
    let a = it.next()?.ok()?;
    let b = it.next().unwrap_or(Ok(0)).ok()?;
    let c = it.next().unwrap_or(Ok(0)).ok()?;
    Some((a, b, c))
}

pub fn newer(tag: &str, current: &str) -> bool {
    match (parse_version(tag), parse_version(current)) {
        (Some(t), Some(c)) => t > c,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub tag: String,
    pub exe_url: String,
    pub sha_url: String,
    pub notes: String,
}

/// Lê a resposta de `/releases/latest`: só serve se tiver o executável e o hash.
pub fn pick(j: &Value) -> Option<Release> {
    if j["draft"].as_bool() == Some(true) || j["prerelease"].as_bool() == Some(true) {
        return None;
    }
    let tag = j["tag_name"].as_str()?.to_string();
    let assets = j["assets"].as_array()?;
    let url = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name)).and_then(|a| a["browser_download_url"].as_str()).map(String::from);
    let exe_url = url(ASSET)?;
    let sha_url = url(&format!("{ASSET}.sha256"))?;
    let notes = j["body"].as_str().unwrap_or("").lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or("").chars().take(80).collect();
    Some(Release { tag, exe_url, sha_url, notes })
}

/// Primeiro campo do arquivo `.sha256` ("<hex>  ilhota.exe").
pub fn parse_sha(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?.to_ascii_lowercase();
    (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

pub fn sha_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// O que a thread conta para a janela.
#[derive(Clone, Debug)]
pub enum Event {
    /// Baixado e conferido: (versão, arquivo, resumo).
    Ready(String, PathBuf, String),
    /// Procura pedida pelo menu: já está na última.
    UpToDate,
    /// Procura pedida pelo menu: deu erro.
    Failed(String),
}

pub enum Cmd {
    CheckNow,
}

pub struct Updater {
    pub events: Arc<Mutex<Vec<Event>>>,
    /// Versão já baixada esperando o clique.
    pub ready: Arc<Mutex<Option<(String, PathBuf)>>>,
    /// Procura sozinha (Configurações › Avançado › Atualizar sozinha).
    pub auto: Arc<AtomicBool>,
    tx: Sender<Cmd>,
}

impl Updater {
    pub fn check_now(&self) {
        let _ = self.tx.send(Cmd::CheckNow);
    }
}

/// (pasta da instalação, executável instalado).
#[cfg(windows)]
fn installed() -> (PathBuf, PathBuf) {
    (crate::install::install_dir(), crate::install::installed_exe())
}

/// Linux: ~/.local/share/ilhota e ~/.local/bin/ilhota.
#[cfg(not(windows))]
fn installed() -> (PathBuf, PathBuf) {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    (home.join(".local/share/ilhota"), home.join(".local/bin/ilhota"))
}

/// Pasta onde o novo executável espera ser instalado.
pub fn staging_dir() -> PathBuf {
    installed().0.join("atualizacao")
}

/// Esta cópia é a instalada? (dev builds em `target\` nunca se atualizam)
pub fn is_installed_copy() -> bool {
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let inst = installed().1.canonicalize().ok();
    me.is_some() && me == inst
}

/// `auto`: procura sozinha a cada 12 h; se falso, só quando pedirem pelo menu.
pub fn start(auto: bool, notify: impl Fn() + Send + 'static) -> Updater {
    let auto = Arc::new(AtomicBool::new(auto));
    let a2 = auto.clone();
    let (tx, rx) = channel();
    let events = Arc::new(Mutex::new(Vec::new()));
    let ready = Arc::new(Mutex::new(None));
    let (ev, rd) = (events.clone(), ready.clone());
    let _ = std::thread::Builder::new().name("atualizacao".into()).spawn(move || run(a2, rx, ev, rd, notify));
    Updater { events, ready, auto, tx }
}

fn run(auto: Arc<AtomicBool>, rx: Receiver<Cmd>, events: Arc<Mutex<Vec<Event>>>, ready: Arc<Mutex<Option<(String, PathBuf)>>>, notify: impl Fn()) {
    // sobra de uma atualização já instalada
    let _ = std::fs::remove_dir_all(staging_dir());
    // primeira olhada 2 min depois de abrir (não pesa na inicialização)
    let mut wait = Duration::from_secs(120);
    loop {
        let manual = match rx.recv_timeout(wait) {
            Ok(Cmd::CheckNow) => true,
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        wait = Duration::from_secs(12 * 3600);
        if !manual && !auto.load(Ordering::Relaxed) {
            continue;
        }
        if let Some((v, p)) = ready.lock().unwrap().clone() {
            // já baixada: só lembra
            if manual {
                events.lock().unwrap().push(Event::Ready(v, p, String::new()));
                notify();
            }
            continue;
        }
        let ev = match check_and_download() {
            Ok(Some((rel, path))) => {
                let v = rel.tag.trim_start_matches('v').to_string();
                *ready.lock().unwrap() = Some((v.clone(), path.clone()));
                crate::log(&format!("atualização: {} baixada e conferida", rel.tag));
                Some(Event::Ready(v, path, rel.notes))
            }
            Ok(None) => manual.then_some(Event::UpToDate),
            Err(e) => {
                crate::log(&format!("atualização: {e}"));
                manual.then_some(Event::Failed(e))
            }
        };
        if let Some(e) = ev {
            events.lock().unwrap().push(e);
            notify();
        }
    }
}

fn check_and_download() -> Result<Option<(Release, PathBuf)>, String> {
    let ua = [("User-Agent", "Ilhota"), ("Accept", "application/vnd.github+json")];
    let r = crate::http::get(&format!("https://api.github.com/repos/{REPO}/releases/latest"), &ua)?;
    if r.status == 404 {
        return Ok(None); // nenhum release publicado ainda
    }
    if !r.ok() {
        return Err(format!("GitHub respondeu {}", r.status));
    }
    let j = r.json().ok_or("resposta do GitHub ilegível")?;
    let Some(rel) = pick(&j) else { return Ok(None) };
    if !newer(&rel.tag, CURRENT) {
        return Ok(None);
    }
    let sha = crate::http::get(&rel.sha_url, &ua[..1])?;
    let want = parse_sha(&String::from_utf8_lossy(&sha.body)).ok_or("hash do release ilegível")?;
    let exe = crate::http::get(&rel.exe_url, &ua[..1])?;
    if !exe.ok() || exe.body.len() < 100_000 {
        return Err(format!("download falhou ({})", exe.status));
    }
    let got = sha_hex(&exe.body);
    if got != want {
        return Err("o arquivo baixado não bate com o hash publicado; ignorei".into());
    }
    let dir = staging_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let ext = if cfg!(windows) { ".exe" } else { "" };
    let path = dir.join(format!("ilhota-{}{ext}", rel.tag.trim_start_matches('v')));
    std::fs::write(&path, &exe.body).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }
    Ok(Some((rel, path)))
}

/// Roda o executável novo com `--install` (ele fecha esta Ilhota e troca).
pub fn apply(path: &std::path::Path) {
    let _ = std::process::Command::new(path).arg("--install").spawn();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.3"), Some((0, 3, 0)));
        assert_eq!(parse_version("v0.3.0-beta.1"), Some((0, 3, 0)));
        assert_eq!(parse_version("latest"), None);
        assert!(newer("v0.10.0", "0.9.9"));
        assert!(newer("v1.0.0", "0.99.0"));
        assert!(!newer("v0.2.0", "0.2.0"));
        assert!(!newer("v0.1.9", "0.2.0"));
        assert!(!newer("nightly", "0.2.0"));
    }

    #[test]
    fn picks_assets() {
        let j = json!({
            "tag_name": "v0.3.0", "draft": false, "prerelease": false,
            "body": "## Novidades\n\nLançador mais rápido\n- outra coisa",
            "assets": [
                {"name": format!("{ASSET}.sha256"), "browser_download_url": "https://x/sha"},
                {"name": ASSET, "browser_download_url": "https://x/exe"},
                {"name": "outro.zip", "browser_download_url": "https://x/zip"},
            ]
        });
        let r = pick(&j).unwrap();
        assert_eq!((r.tag.as_str(), r.exe_url.as_str(), r.sha_url.as_str(), r.notes.as_str()), ("v0.3.0", "https://x/exe", "https://x/sha", "Lançador mais rápido"));
        // sem o hash não serve
        let mut k = j.clone();
        k["assets"].as_array_mut().unwrap().remove(0);
        assert!(pick(&k).is_none());
        let mut k = j.clone();
        k["prerelease"] = json!(true);
        assert!(pick(&k).is_none());
    }

    #[test]
    fn hashes() {
        let h = sha_hex(b"abc");
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(parse_sha(&format!("{}  ilhota.exe\n", h.to_uppercase())), Some(h));
        assert_eq!(parse_sha("nada"), None);
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn check() {
        println!("{:?}", super::check_and_download().map(|o| o.map(|(r, p)| (r.tag, p))));
    }
}
