//! Atualização automática pelos Releases do GitHub.
//!
//! De 12 em 12 horas (e pelo menu da bandeja) pergunta qual é o último release;
//! se for mais novo que este executável, baixa o `ilhota.exe` do release, confere
//! o SHA-256 com o `ilhota.exe.sha256` publicado junto, confere a assinatura
//! ECDSA do `ilhota.exe.sig` com a chave pública embutida aqui e avisa na ilha.
//! O hash só pega arquivo corrompido; a assinatura é o que garante que o release
//! saiu de quem tem a chave privada (segredo do CI). Clicar no aviso roda o novo executável com `--install`, que fecha esta Ilhota, troca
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

/// Chave pública que assina os releases (P-256, ponto SEC1 sem compressão, em hex).
/// A mesma está em `packaging/assinatura-publica.pem`, que o CI usa para conferir.
pub const SIGN_KEY_HEX: &str = "04051ea06f950a01887ae1ce994f07679a2758ebd30315d310f185e5dbca2ec43ce4c3525a052fbc7214096c126157b7fbb03bc3201aef0a59a89c8411ea1b58be";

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
    pub sig_url: String,
    pub notes: String,
}

/// Lê a resposta de `/releases/latest`: só serve se tiver o executável, o hash e a assinatura.
pub fn pick(j: &Value) -> Option<Release> {
    if j["draft"].as_bool() == Some(true) || j["prerelease"].as_bool() == Some(true) {
        return None;
    }
    let tag = j["tag_name"].as_str()?.to_string();
    let assets = j["assets"].as_array()?;
    let url = |name: &str| assets.iter().find(|a| a["name"].as_str() == Some(name)).and_then(|a| a["browser_download_url"].as_str()).map(String::from);
    let exe_url = url(ASSET)?;
    let sha_url = url(&format!("{ASSET}.sha256"))?;
    let sig_url = url(&format!("{ASSET}.sig"))?;
    let notes = short_notes(j["body"].as_str().unwrap_or(""));
    Some(Release { tag, exe_url, sha_url, sig_url, notes })
}

/// Plano B quando a API do GitHub nega (403/429: limite de 60 pedidos por hora por IP, que
/// vários programas na mesma rede esgotam): o feed público de releases diz a última tag e os
/// arquivos têm URL previsível. Hash e assinatura são conferidos do mesmo jeito.
pub fn from_feed(xml: &str) -> Option<Release> {
    let tag = xml.split("/releases/tag/").nth(1)?.split(['"', '<']).next()?.trim().to_string();
    parse_version(&tag)?;
    let url = |name: &str| format!("https://github.com/{REPO}/releases/download/{tag}/{name}");
    Some(Release { exe_url: url(ASSET), sha_url: url(&format!("{ASSET}.sha256")), sig_url: url(&format!("{ASSET}.sig")), notes: String::new(), tag })
}

/// Release com o executável mas sem a assinatura (só para explicar no log por que foi ignorado).
fn unsigned(j: &Value) -> bool {
    let has = |name: &str| j["assets"].as_array().is_some_and(|a| a.iter().any(|a| a["name"].as_str() == Some(name)));
    has(ASSET) && !has(&format!("{ASSET}.sig"))
}

/// Resumo de uma linha das notas do release para o aviso da ilha: a primeira
/// linha que diz algo (pula títulos, "Full Changelog", "Comparar:" e links soltos),
/// sem marcador de lista nem negrito, cortada em 80 letras. Vazio se nada servir.
pub fn short_notes(body: &str) -> String {
    for l in body.lines().map(str::trim) {
        if l.is_empty() || l.starts_with('#') || l.starts_with("**Full Changelog**") || l.starts_with("Comparar:") {
            continue;
        }
        let l = l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")).unwrap_or(l);
        let l = l.replace("**", "");
        let l = l.trim();
        let only_url = (l.starts_with("http://") || l.starts_with("https://")) && !l.contains(char::is_whitespace);
        if l.is_empty() || only_url || l.starts_with("Full Changelog") {
            continue;
        }
        return l.chars().take(80).collect::<String>().trim_end().to_string();
    }
    String::new()
}

pub(crate) fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// Confere a assinatura ECDSA P-256/SHA-256 (DER, como sai do `openssl dgst -sign`)
/// sobre os bytes exatos. O openssl não normaliza o S, então metade das assinaturas
/// vem com S "alto": normaliza antes de conferir para aceitar as duas formas.
pub fn verify_sig(public_key_sec1: &[u8], data: &[u8], sig_der: &[u8]) -> bool {
    use p256::ecdsa::signature::Verifier;
    use p256::ecdsa::{Signature, VerifyingKey};
    let Ok(key) = VerifyingKey::from_sec1_bytes(public_key_sec1) else { return false };
    let Ok(sig) = Signature::from_der(sig_der) else { return false };
    let sig = sig.normalize_s().unwrap_or(sig);
    key.verify(data, &sig).is_ok()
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
    check_and_download_into(CURRENT, &staging_dir())
}

/// Procura um release mais novo que `current`, baixa, confere hash e assinatura
/// e grava em `dir`.
fn check_and_download_into(current: &str, dir: &std::path::Path) -> Result<Option<(Release, PathBuf)>, String> {
    let ua = [("User-Agent", "Ilhota"), ("Accept", "application/vnd.github+json")];
    let r = crate::http::get(&format!("https://api.github.com/repos/{REPO}/releases/latest"), &ua)?;
    if r.status == 404 {
        return Ok(None); // nenhum release publicado ainda
    }
    let mut feed = None;
    let j = if r.status == 403 || r.status == 429 {
        let f = crate::http::get(&format!("https://github.com/{REPO}/releases.atom"), &ua[..1])?;
        if !f.ok() {
            return Err(format!("GitHub respondeu {}", r.status));
        }
        feed = from_feed(&String::from_utf8_lossy(&f.body));
        Value::Null
    } else if !r.ok() {
        return Err(format!("GitHub respondeu {}", r.status));
    } else {
        r.json().ok_or("resposta do GitHub ilegível")?
    };
    let Some(rel) = (if j.is_null() { feed } else { pick(&j) }) else {
        // só reclama de release mais novo (os antigos não importam)
        if unsigned(&j) && j["tag_name"].as_str().is_some_and(|t| newer(t, current)) {
            crate::log(&format!("atualização: {} não tem {ASSET}.sig (assinatura); ignorei", j["tag_name"].as_str().unwrap_or("?")));
        }
        return Ok(None);
    };
    if !newer(&rel.tag, current) {
        return Ok(None);
    }
    let sha = crate::http::get(&rel.sha_url, &ua[..1])?;
    let want = parse_sha(&String::from_utf8_lossy(&sha.body)).ok_or("hash do release ilegível")?;
    let sig = crate::http::get(&rel.sig_url, &ua[..1])?;
    if !sig.ok() || sig.body.is_empty() {
        return Err(format!("download da assinatura falhou ({})", sig.status));
    }
    let exe = crate::http::get(&rel.exe_url, &ua[..1])?;
    if !exe.ok() || exe.body.len() < 100_000 {
        return Err(format!("download falhou ({})", exe.status));
    }
    let got = sha_hex(&exe.body);
    if got != want {
        return Err("o arquivo baixado não bate com o hash publicado; ignorei".into());
    }
    let key = unhex(SIGN_KEY_HEX).ok_or("chave pública inválida")?;
    if !verify_sig(&key, &exe.body, &sig.body) {
        return Err("a assinatura do arquivo baixado não confere; ignorei".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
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
    // uma troca por vez: "procurar de novo" com a versão já baixada não abre outro --install
    static TROCANDO: AtomicBool = AtomicBool::new(false);
    if TROCANDO.swap(true, Ordering::SeqCst) {
        return;
    }
    if std::process::Command::new(path).arg("--install").spawn().is_err() {
        TROCANDO.store(false, Ordering::SeqCst);
        return;
    }
    // o motor roda o mesmo exe: aberto, o arquivo não troca
    #[cfg(windows)]
    crate::papel::guarda::encerrar();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn feed_do_github() {
        let xml = r#"<feed><entry><id>tag:github.com,2008:Repository/1/v0.6.3</id><link rel="alternate" type="text/html" href="https://github.com/Gustavo-Kraus/Ilhota/releases/tag/v0.6.3"/><title>Ilhota v0.6.3</title></entry><entry><link href="https://github.com/Gustavo-Kraus/Ilhota/releases/tag/v0.6.2"/></entry></feed>"#;
        let r = from_feed(xml).unwrap();
        assert_eq!(r.tag, "v0.6.3");
        assert!(r.sig_url.ends_with(&format!("/releases/download/v0.6.3/{ASSET}.sig")));
        assert!(from_feed("<feed></feed>").is_none());
    }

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
                {"name": format!("{ASSET}.sig"), "browser_download_url": "https://x/sig"},
            ]
        });
        let r = pick(&j).unwrap();
        assert_eq!((r.tag.as_str(), r.exe_url.as_str(), r.sha_url.as_str(), r.sig_url.as_str(), r.notes.as_str()), ("v0.3.0", "https://x/exe", "https://x/sha", "https://x/sig", "Lançador mais rápido"));
        assert!(!unsigned(&j));
        // sem o hash não serve
        let mut k = j.clone();
        k["assets"].as_array_mut().unwrap().remove(0);
        assert!(pick(&k).is_none());
        // sem a assinatura também não (é o caso dos releases até 0.5.0)
        let mut k = j.clone();
        k["assets"].as_array_mut().unwrap().remove(3);
        assert!(pick(&k).is_none());
        assert!(unsigned(&k));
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

    #[test]
    fn release_notes() {
        // o que o --generate-notes publicou no 0.5.0: nada que preste, o aviso mostra só a versão
        assert_eq!(short_notes("**Full Changelog**: https://github.com/Gustavo-Kraus/Ilhota/compare/v0.4.0...v0.5.0"), "");
        assert_eq!(short_notes(""), "");
        assert_eq!(short_notes("## Novidades\n\nhttps://exemplo.com/x\n"), "");
        // formato novo do workflow
        let body = "## Novidades\n- API: corta textos por letra e recusa pedidos de páginas da web\n- Dock: quase parada em tela cheia\n\nComparar: https://github.com/Gustavo-Kraus/Ilhota/compare/v0.5.0...v0.6.0\n";
        assert_eq!(short_notes(body), "API: corta textos por letra e recusa pedidos de páginas da web");
        assert_eq!(short_notes("* **Explorador** novo\r\n"), "Explorador novo");
        // longo e acentuado: corta por letra, não por byte
        let long = format!("- {}", "Atualização com ações e conexões é ótima ".repeat(4));
        let s = short_notes(&long);
        assert_eq!(s.chars().count(), 80);
        assert!(s.starts_with("Atualização com ações"));
        assert!(long.contains(&s));
    }

    // Par de chaves SÓ DE TESTE, gerado com openssl para estes testes (a privada foi
    // descartada). Nada a ver com a chave de produção.
    const TEST_PUB: &str = "04f73bc684ad3987ecbfeadce2ae22a89bed501862e5398ab20989c0da72526a2ebaf07e1e270dd2033e46e738aeb740375eeff145482c62bf02df4fa694f35da7";
    const OTHER_PUB: &str = "04f4c100078ea5ba1d9f2d3ca84caa45d3f1c712566d75cbd9dc20dba8aeae266e124b7e67c982316933d564b44510cb0601ab358566c134c4762cb4cb93ee6d84";
    const PAYLOAD: &[u8] = b"Ilhota: amostra fixa para os testes de assinatura\n";
    // `openssl dgst -sha256 -sign a.pem -out s.sig payload` 18 vezes: metade com S alto
    const TEST_SIGS: &[&str] = &[
        "3045022100f2ceb19e5f6cb0355a7db11c95b24c60d66767b016db23f867b7d27aba54719802207998dc3505e4dd5b1c6201c53fdcb9a3d8a3d6e09e9ec0de219f6d7d6f8d6979",
        "3046022100855fdc9893e69727579f1bc7881706da1e05b5dc471e26e225805e130a31ddba022100b4e076d1195f4aa48704c289c7ea1d45f14ccf397f73e926d0374c52a470b1bc",
        "3046022100f40a4b534eb23144538079d0370cc8c23191fdd6eb363d952176c9b62aca50ee022100dfa73a4f02c5c67e4e74ff43b34ba8a997e1c3797b8b551ed2df96f750021e44",
        "3045022034317fe57f44b0ae7e998cc8012a6f20385ccf4168588d94b1e0fd3d58907c68022100a0465c4cb739b36013f028872e8a0c7d91f790d678e42cf3bfc415ba1921ba2d",
        "3046022100c0c9dff9c7a8dc1ade1e01c0b6c1d917f9ce836660dd59286f2fa3368229696f022100b8c61008a3bb37c0c666115b79f3d076802b6ee39d1e6580eb2a27c6e39e5048",
        "3046022100b5f266ae48330a3d7f21864577aea20a4f3cf66d69da0cc27ab798ebb49ecd08022100ac067bc2cf9443cf30f376366a114b67e2ee9d23f8197220e2c2127df8a132ab",
        "30440220041f4d16b2f8e78592f4cd1379dfab51e8b02077d14eb032c3597e0da2f8e79f02204c69355d017572056c953c8c586b3465cb3a13e5261e4ba33aacfffd94241f08",
        "3046022100813640f200ffe285e82fa7a2656e0b9f3cd8aa690dc0dcece9f563383733bce2022100f5c99eab237cd28cebd207a89a317308d736b1f23dd49db81ed6a92655abdee9",
        "3045022054d6bf24f3ea2b3e5754f9c0a0936289fe41aa8a24c92ea0f6084fdd16564150022100a52de1b329ad3bf2a46f0d2e5489204d64d01a8bbe5c0f9ee302279b5a756287",
        "3044022079f6c3e47b95fd85f9e0090b3294025721f5d5a8aebca79de83d45d60f746be6022076c17b9bca651715ecde1448ea2bfe045e7efc9bc1e905512dbd91071ef0248d",
        "3045022100ee10b148beafdb1897ca5ea5e235b48f912184c6d8085de6943855081e046c1b02201def0517107e25ce5d0657269f330b3735e4be87e061e2d3808a1688cecb31be",
        "3045022057e43138e8db1caf26a49cc710acbb21d31ec3929bd23a9939d661397c9bfcdb022100eda6b154ae7f317f27d61899fbd79b03663337c96b2cc321ed75a578ff13c22f",
        "3045022100d26a6ad37d912027b4d2aef7e2f9dd4b8f658e6f1c2d2f542d4701d62b751c5e022041c68c521563e26386caa0738b4e00606fb3dd5762bea4a814713642be0e4396",
        "3045022100d549b49047c4740ef9eab5b98e6a82709de97042a306d5f9c8b21fbcef7ce41402206fbb779a8c6ac78b1a4d321340819e0a18039f512e0b8a1dbf0e36f2a616d15a",
        "30440220564a0defb06d6533864b8590beec0a15f6b60d775c8974de680dbb89312435da022028d3c23f58e12e8cb0f8f455a038ddc791194eab1e298d76651fc07f4f03c26b",
        "304502201b337e0cf80d01c1d6a69d4d83f56541adaeed902ab72ebc02100ccfc1a17945022100d7171139f613084cb9518118a7d471524f7bf6ad5cb15f4083af2bcec457eb7d",
        "3045022100bf724ae1ae1c95ec3991c4634b7a30907ab91459d1908714cd1fafdb82d3441302201c3fe1b3fd7ffa3f7d4c1857c4120dee579f3c1c0bd67d1ccf4af5d8dad693fe",
        "3044022024f15042e603225c5b07491ae9052f5910380c73ab78657d17f4f53db080332802206d17cd9fc4a2f0f5ba7f756a9acfd7269c8bc8353e3b3026d595161476fed16a",
    ];
    // a mesma amostra assinada pela outra chave de teste
    const OTHER_SIG: &str = "3044022073f79890d6bf3775b8c0c9f1930b35240d79225fcad9bda6ed7b26e398df1d1f02204952655ff8f5b87f835d81b43ecc4aec25a9513be5b6b923994a7502a877b93d";

    #[test]
    fn signatures() {
        use p256::ecdsa::Signature;
        let key = unhex(TEST_PUB).unwrap();
        let mut high = 0;
        for h in TEST_SIGS {
            let der = unhex(h).unwrap();
            assert!(verify_sig(&key, PAYLOAD, &der), "{h}");
            high += Signature::from_der(&der).unwrap().normalize_s().is_some() as usize;
            // um byte trocado no arquivo derruba
            let mut bad = PAYLOAD.to_vec();
            bad[0] ^= 1;
            assert!(!verify_sig(&key, &bad, &der));
            assert!(!verify_sig(&key, b"", &der));
        }
        // tem dos dois jeitos (S alto e baixo), senão o teste não prova nada
        assert!(high > 0 && high < TEST_SIGS.len(), "{high}");
        let other = unhex(OTHER_SIG).unwrap();
        assert!(verify_sig(&unhex(OTHER_PUB).unwrap(), PAYLOAD, &other));
        // assinatura de outra chave, lixo e vazio: recusa
        assert!(!verify_sig(&key, PAYLOAD, &other));
        assert!(!verify_sig(&key, PAYLOAD, b""));
        assert!(!verify_sig(&key, PAYLOAD, b"isto nao e uma assinatura"));
        assert!(!verify_sig(&key, PAYLOAD, &[0x30; 72]));
        // chave inválida também
        assert!(!verify_sig(b"", PAYLOAD, &unhex(TEST_SIGS[0]).unwrap()));
        // a chave de produção carrega
        assert!(p256::ecdsa::VerifyingKey::from_sec1_bytes(&unhex(SIGN_KEY_HEX).unwrap()).is_ok());
    }

    /// Decodifica base64 padrão (só para ler o PEM no teste).
    fn b64(s: &str) -> Vec<u8> {
        const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
        for c in s.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
            acc = acc << 6 | A.iter().position(|&a| a == c).expect("base64") as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
                acc &= (1 << bits) - 1;
            }
        }
        out
    }

    #[test]
    fn public_pem_matches_constant() {
        use p256::pkcs8::DecodePublicKey;
        let pem = include_str!("../packaging/assinatura-publica.pem");
        let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        assert!(pem.contains("-----BEGIN PUBLIC KEY-----"));
        let from_pem = p256::PublicKey::from_public_key_der(&b64(&body)).unwrap();
        let from_hex = p256::PublicKey::from_sec1_bytes(&unhex(SIGN_KEY_HEX).unwrap()).unwrap();
        assert_eq!(from_pem, from_hex);
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn check() {
        println!("{:?}", super::check_and_download().map(|o| o.map(|(r, p)| (r.tag, p))));
    }

    /// Faz de conta que é `ILHOTA_TESTE_DE` (ex.: 0.6.1) e baixa o release
    /// publicado para `ILHOTA_TESTE_PASTA`, conferindo hash e assinatura.
    #[test]
    #[ignore]
    fn atualiza_de_versao_antiga() {
        let de = std::env::var("ILHOTA_TESTE_DE").unwrap_or_else(|_| "0.0.1".into());
        let dir = std::path::PathBuf::from(std::env::var("ILHOTA_TESTE_PASTA").expect("ILHOTA_TESTE_PASTA"));
        let r = super::check_and_download_into(&de, &dir).expect("atualização falhou");
        let (rel, path) = r.expect("não achou versão mais nova");
        println!("de {de} para {}: {} ({} bytes)", rel.tag, path.display(), std::fs::metadata(&path).unwrap().len());
        println!("notas: {}", rel.notes);
    }
}
