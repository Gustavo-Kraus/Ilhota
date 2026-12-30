//! Downloads de jogos da Steam e da Epic como atividades da ilha (barra de
//! progresso, aba Atividades, aviso "pronto para jogar").
//!
//! - Steam: cada jogo tem um `appmanifest_N.acf` nas bibliotecas
//!   (`libraryfolders.vdf`); durante o download ele traz `StateFlags` e
//!   `BytesDownloaded`/`BytesToDownload`.
//! - Epic: instalação em andamento fica em `Manifests\Pending\*.item` (ou com
//!   `bIsIncompleteInstall`); a Epic não grava o progresso, então a conta é o
//!   tamanho da pasta do jogo sobre `InstallSize` (aproximado).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::activity::{End, Shared, Update};

/// Strings entre aspas de uma linha do VDF, com `\\` e `\"` desescapados.
/// Aspa escapada dentro do valor não fecha a string.
fn vdf_strings(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut it = line.chars();
    while let Some(c) = it.next() {
        if c != '"' {
            continue;
        }
        let mut s = String::new();
        let mut fechada = false;
        while let Some(c) = it.next() {
            match c {
                '\\' => match it.next() {
                    Some('"') => s.push('"'),
                    Some('\\') => s.push('\\'),
                    Some(o) => {
                        s.push('\\');
                        s.push(o);
                    }
                    None => s.push('\\'),
                },
                '"' => {
                    fechada = true;
                    break;
                }
                _ => s.push(c),
            }
        }
        if fechada {
            out.push(s);
        }
    }
    out
}

/// Pares chave/valor de um arquivo VDF/ACF da Steam (só o nível que interessa;
/// as chaves de blocos internos também entram, mas o primeiro valor ganha).
pub fn vdf_pairs(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let p = vdf_strings(line);
        // "chave"  "valor"
        if p.len() >= 2 {
            out.entry(p[0].clone()).or_insert_with(|| p[1].clone());
        }
    }
    out
}

/// Pastas das bibliotecas da Steam no `libraryfolders.vdf`.
pub fn library_paths(text: &str) -> Vec<PathBuf> {
    text.lines()
        .filter_map(|l| {
            let p = vdf_strings(l);
            (p.len() >= 2 && p[0] == "path").then(|| PathBuf::from(&p[1]))
        })
        .collect()
}

/// Download da Steam em andamento: (nome, baixado, total, fase).
#[derive(Clone, Debug, PartialEq)]
pub struct SteamJob {
    pub name: String,
    pub done: u64,
    pub total: u64,
    /// true = atualização (já estava instalado), false = instalação.
    pub update: bool,
    pub paused: bool,
}

const UPDATE_RUNNING: u64 = 256;
const UPDATE_PAUSED: u64 = 512;
const UPDATE_STARTED: u64 = 1024;
const DOWNLOADING: u64 = 1 << 20;
const STAGING: u64 = 1 << 21;
const COMMITTING: u64 = 1 << 22;
const FULLY_INSTALLED: u64 = 4;

pub fn steam_job(m: &HashMap<String, String>) -> Option<SteamJob> {
    let num = |k: &str| m.get(k).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    let flags = num("StateFlags");
    let running = flags & (UPDATE_RUNNING | UPDATE_STARTED | DOWNLOADING | STAGING | COMMITTING) != 0;
    let paused = flags & UPDATE_PAUSED != 0;
    let (mut done, mut total) = (num("BytesDownloaded"), num("BytesToDownload"));
    if total == 0 {
        (done, total) = (num("BytesStaged"), num("BytesToStage"));
    }
    if !(running || paused) || (total == 0 && !running) {
        return None;
    }
    Some(SteamJob { name: m.get("name").cloned().unwrap_or_else(|| "Jogo da Steam".into()), done: done.min(total.max(done)), total, update: num("SizeOnDisk") > 0, paused })
}

/// Campos de uma mensagem protobuf: (número, varint, bytes). Para no primeiro que não entende.
fn pb(mut b: &[u8]) -> impl Iterator<Item = (u64, u64, &[u8])> {
    fn varint(b: &mut &[u8]) -> Option<u64> {
        let mut r = 0;
        for s in (0..64).step_by(7) {
            let (&c, resto) = b.split_first()?;
            *b = resto;
            r |= u64::from(c & 127) << s;
            if c < 128 {
                return Some(r);
            }
        }
        None
    }
    std::iter::from_fn(move || {
        let k = varint(&mut b)?;
        let (v, n) = match k & 7 {
            0 => (varint(&mut b)?, 0),
            2 => (0, usize::try_from(varint(&mut b)?).ok()?),
            1 => (0, 8),
            5 => (0, 4),
            _ => return None,
        };
        let (dados, resto) = (b.get(..n)?, b.get(n..)?);
        b = resto;
        Some((k >> 3, v, dados))
    })
}

type Chunks = HashMap<[u8; 20], u64>;

/// Manifesto do depot (`depotcache`): SHA-1 de cada pedaço do jogo → bytes comprimidos (os baixados).
fn depot_chunks(m: &[u8]) -> Chunks {
    let mut v = Chunks::new();
    // a primeira seção é a lista de arquivos: u32 0x71F617D0, u32 tamanho, protobuf
    let Some(n) = m.strip_prefix(&0x71F6_17D0u32.to_le_bytes()).and_then(|r| r.get(..4)) else { return v };
    let Some(lista) = m.get(8..8 + u32::from_le_bytes([n[0], n[1], n[2], n[3]]) as usize) else { return v };
    for (_, _, arquivo) in pb(lista).filter(|c| c.0 == 1) {
        for (_, _, pedaco) in pb(arquivo).filter(|c| c.0 == 6) {
            let (mut sha, mut tamanho) = (None, 0);
            for (campo, n, dados) in pb(pedaco) {
                match campo {
                    1 => sha = <[u8; 20]>::try_from(dados).ok(),
                    5 => tamanho = n,
                    _ => {}
                }
            }
            if let Some(s) = sha {
                v.insert(s, tamanho);
            }
        }
    }
    v
}

/// Bytes já baixados, pelos arquivos `downloading/state_<app>_<depot>.patch`, que a Steam atualiza ao
/// vivo: cabeçalho de 24 bytes (o id do manifesto em 8..16) e um registro de 24 por pedaço pronto.
/// Formato não documentado: se mudar, dá `None` e a ilha fica sem porcentagem.
fn live_done(app: &str, lib: &Path, root: &Path, cache: &mut HashMap<String, Chunks>) -> Option<u64> {
    let mut total = 0;
    let prefixo = format!("state_{app}_");
    for e in std::fs::read_dir(lib.join("steamapps").join("downloading")).ok()?.flatten() {
        let nome = e.file_name().to_string_lossy().to_string();
        let Some(depot) = nome.strip_prefix(&prefixo).and_then(|r| r.strip_suffix(".patch")) else { continue };
        let patch = std::fs::read(e.path()).ok()?;
        if !patch.starts_with(b"MO42") || patch.len() <= 24 {
            continue;
        }
        let gid = u64::from_le_bytes(patch.get(8..16)?.try_into().ok()?);
        let manifesto = format!("{depot}_{gid}.manifest");
        if !cache.contains_key(&manifesto) {
            let c = depot_chunks(&std::fs::read(root.join("depotcache").join(&manifesto)).ok()?);
            cache.insert(manifesto.clone(), c);
        }
        total += patch_done(&patch, &cache[&manifesto]);
    }
    (total > 0).then_some(total)
}

fn patch_done(patch: &[u8], chunks: &Chunks) -> u64 {
    patch.get(24..).unwrap_or_default().chunks_exact(24).filter_map(|r| chunks.get(&r[..20])).sum()
}

/// "1,2 GB" / "830 MB".
pub fn size(b: u64) -> String {
    let gb = b as f64 / 1e9;
    if gb >= 1.0 {
        format!("{:.1} GB", gb).replace('.', ",")
    } else {
        format!("{} MB", (b as f64 / 1e6).round() as u64)
    }
}

/// "1,2 GB de 40,0 GB · 25 MB/s".
pub fn detail(done: u64, total: u64, speed: f64) -> String {
    let mut s = if total > 0 { format!("{} de {}", size(done), size(total)) } else { size(done) };
    if speed >= 1e5 {
        s += &format!(" · {} MB/s", format!("{:.1}", speed / 1e6).replace('.', ","));
    }
    s
}

struct Track {
    title: String,
    last: u64,
    at: Instant,
    speed: f64,
    /// O número de baixados já mudou desde que começamos a olhar.
    moved: bool,
}

/// A Steam só grava `BytesDownloaded` de vez em quando (fica em 0 por horas, baixando): porcentagem
/// só quando o número é vivo (Epic mede a pasta) ou já o vimos mudar.
fn shown(id: &str, moved: bool) -> bool {
    moved || !id.starts_with("steam-")
}

/// Liga/desliga pela config (`game_downloads`).
pub static ENABLED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Thread que vigia as lojas e mexe nas atividades.
pub fn start(hwnd: isize, acts: Shared) {
    std::thread::spawn(move || {
        let mut seen: HashMap<String, Track> = HashMap::new();
        let mut cache: HashMap<PathBuf, (SystemTime, Option<SteamJob>)> = HashMap::new();
        // Option: Instant::now() - 3600 s estoura se o PC ligou há menos de 1 h
        let mut libs: (Option<Instant>, Vec<PathBuf>) = (None, Vec::new());
        let mut epic_bytes: HashMap<String, (Instant, u64)> = HashMap::new();
        let mut depots: HashMap<String, Chunks> = HashMap::new();
        let root = steam_root();
        let mut vivos: std::collections::HashSet<String> = Default::default();
        loop {
            vivos.clear();
            let on = ENABLED.load(std::sync::atomic::Ordering::Relaxed);
            if on && libs.0.map_or(true, |t| t.elapsed() > Duration::from_secs(300)) {
                libs = (Some(Instant::now()), steam_libraries());
            }
            let mut now_jobs: Vec<(String, String, u64, u64, bool)> = Vec::new();
            for lib in libs.1.iter().filter(|_| on) {
                let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) else { continue };
                for e in rd.flatten() {
                    let p = e.path();
                    let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
                        continue;
                    }
                    let Ok(mt) = e.metadata().and_then(|m| m.modified()) else { continue };
                    let job = match cache.get(&p) {
                        Some((t, j)) if *t == mt => j.clone(),
                        _ => {
                            let j = std::fs::read_to_string(&p).ok().and_then(|t| steam_job(&vdf_pairs(&t)));
                            cache.insert(p.clone(), (mt, j.clone()));
                            j
                        }
                    };
                    if let Some(j) = job.filter(|j| !j.paused) {
                        let id = format!("steam-{}", n.trim_start_matches("appmanifest_").trim_end_matches(".acf"));
                        let app = id.trim_start_matches("steam-");
                        let vivo = root.as_ref().and_then(|r| live_done(app, lib, r, &mut depots)).filter(|v| *v <= j.total);
                        if vivo.is_some() {
                            vivos.insert(id.clone());
                        }
                        let done = vivo.map_or(j.done, |v| v.max(j.done));
                        now_jobs.push((id, j.name, done, j.total, j.update));
                    }
                }
            }
            if vivos.is_empty() {
                depots.clear();
            }
            for (id, name, done, total) in if on { epic_jobs(&mut epic_bytes) } else { Vec::new() } {
                now_jobs.push((id, name, done, total, false));
            }

            let mut changed = false;
            if let Ok(mut st) = acts.lock() {
                for (id, name, done, total, update) in &now_jobs {
                    let tr = seen.entry(id.clone()).or_insert(Track { title: name.clone(), last: *done, at: Instant::now(), speed: 0.0, moved: false });
                    let dt = tr.at.elapsed().as_secs_f64();
                    if *done != tr.last && dt > 0.5 {
                        let inst = done.saturating_sub(tr.last) as f64 / dt;
                        tr.speed = if tr.speed == 0.0 { inst } else { tr.speed * 0.6 + inst * 0.4 };
                        tr.moved = true;
                        tr.last = *done;
                        tr.at = Instant::now();
                    } else if dt > 30.0 {
                        tr.speed = 0.0;
                    }
                    let shown = vivos.contains(id) || shown(id, tr.moved);
                    let pct = (shown && *total > 0).then(|| (*done as f32 / *total as f32).clamp(0.0, 1.0));
                    let verb = if *update { "Atualizando" } else { "Baixando" };
                    changed |= st.apply(Update {
                        id: id.clone(),
                        title: Some(format!("{verb} {name}")),
                        detail: Some(if shown { detail(*done, *total, tr.speed) } else { format!("{} · progresso na Steam", size(*total)) }),
                        progress: Some(pct),
                        icon: Some("game".into()),
                        ttl: Some(120),
                        ..Default::default()
                    });
                }
                // sumiu da lista: terminou (ou foi pausado/cancelado, aí sem aviso)
                let gone: Vec<String> = seen.keys().filter(|k| !now_jobs.iter().any(|j| &j.0 == *k)).cloned().collect();
                for id in gone {
                    let tr = seen.remove(&id).unwrap();
                    // com a Epic desligada não dá para saber se terminou: sai sem aviso
                    let finished = finished(&id, &cache) && (on || !id.starts_with("epic-"));
                    changed |= st.apply(Update { id, title: Some(format!("{} pronto para jogar", tr.title)), state: Some(if finished { End::Done } else { End::Quiet }), ..Default::default() });
                }
            }
            if changed {
                crate::platform::post(hwnd, crate::api::WM_ACTIVITY, 0, 0);
            }
            // desligada, acorda pouco: só lê de novo quando o toggle voltar
            std::thread::sleep(Duration::from_secs(if !on {
                60
            } else if now_jobs.is_empty() {
                8
            } else {
                3
            }));
        }
    });
}

/// O jogo que saiu da lista terminou de instalar? (Steam: manifesto com
/// FullyInstalled e sem download; Epic: não está mais pendente.)
fn finished(id: &str, cache: &HashMap<PathBuf, (SystemTime, Option<SteamJob>)>) -> bool {
    if let Some(app) = id.strip_prefix("steam-") {
        let name = format!("appmanifest_{app}.acf");
        return cache.iter().find(|(p, _)| p.file_name().is_some_and(|n| n.to_string_lossy() == name)).is_some_and(|(p, _)| {
            std::fs::read_to_string(p).ok().map(|t| vdf_pairs(&t)).is_some_and(|m| m.get("StateFlags").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) & (FULLY_INSTALLED | UPDATE_PAUSED) == FULLY_INSTALLED)
        });
    }
    if let Some(guid) = id.strip_prefix("epic-") {
        return epic_installed(guid);
    }
    false
}

/// Pasta dos manifestos da Epic (`.item`).
fn epic_manifests() -> PathBuf {
    std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData")).join(r"Epic\EpicGamesLauncher\Data\Manifests")
}

/// Instalação Epic concluída: o `.item` fica em Manifests sem `bIsIncompleteInstall`.
/// Cancelada ou pausada não tem esse arquivo, então não vira "pronto para jogar".
fn epic_installed(guid: &str) -> bool {
    let Ok(rd) = std::fs::read_dir(epic_manifests()) else { return false };
    rd.flatten().any(|e| {
        e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("item"))
            && std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).is_some_and(|j| {
                j.get("InstallationGuid").and_then(|v| v.as_str()) == Some(guid) && j.get("bIsIncompleteInstall").and_then(|v| v.as_bool()) != Some(true)
            })
    })
}

#[cfg(target_os = "linux")]
fn steam_root() -> Option<PathBuf> {
    let c = crate::linux::pastas::casa();
    // nativo e Flatpak
    [".steam/steam", ".local/share/Steam", ".var/app/com.valvesoftware.Steam/.local/share/Steam"].iter().map(|p| c.join(p)).find(|p| p.join("steamapps").is_dir())
}

#[cfg(windows)]
fn steam_root() -> Option<PathBuf> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 512];
    let mut n = (buf.len() * 2) as u32;
    let ok = unsafe { RegGetValueW(HKEY_CURRENT_USER, windows::core::w!("Software\\Valve\\Steam"), windows::core::w!("SteamPath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut n)) }.is_ok();
    if !ok {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]);
    Some(PathBuf::from(s.replace('/', "\\")))
}

pub(crate) fn steam_libraries() -> Vec<PathBuf> {
    let Some(root) = steam_root() else { return Vec::new() };
    let mut v = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")).map(|t| library_paths(&t)).unwrap_or_default();
    if !v.iter().any(|p| p.to_string_lossy().eq_ignore_ascii_case(&root.to_string_lossy())) {
        v.insert(0, root);
    }
    v
}

/// Epic: (id, nome, bytes na pasta, tamanho final).
/// `bytes` guarda (instante, bytes) por job: a pasta só é varrida a cada 20 s.
fn epic_jobs(bytes: &mut HashMap<String, (Instant, u64)>) -> Vec<(String, String, u64, u64)> {
    let base = epic_manifests();
    let mut items: Vec<serde_json::Value> = Vec::new();
    for dir in [base.join("Pending"), base.clone()] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("item")) {
                if let Some(j) = std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
                    let pending = dir.ends_with("Pending");
                    if pending || j.get("bIsIncompleteInstall").and_then(|v| v.as_bool()) == Some(true) {
                        items.push(j);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    for j in items {
        let s = |k: &str| j.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let guid = s("InstallationGuid");
        if guid.is_empty() || out.iter().any(|(id, ..): &(String, String, u64, u64)| id == &format!("epic-{guid}")) {
            continue;
        }
        let total = j.get("InstallSize").and_then(|v| v.as_u64()).unwrap_or(0);
        let key = format!("epic-{guid}");
        // o máximo evita a barra andar para trás quando a varredura estoura o limite
        let prev = bytes.get(&key).map_or(0, |(_, b)| *b);
        let done = match bytes.get(&key) {
            Some((t, b)) if t.elapsed() < Duration::from_secs(20) => *b,
            _ => {
                let b = dir_size(Path::new(&s("InstallLocation")), 200_000).max(prev);
                bytes.insert(key.clone(), (Instant::now(), b));
                b
            }
        };
        let name = if s("DisplayName").is_empty() { "Jogo da Epic".to_string() } else { s("DisplayName") };
        out.push((key, name, done.min(total.max(done)), total));
    }
    out
}

/// Tamanho de uma pasta (para no limite de arquivos, para não pesar).
fn dir_size(p: &Path, max_files: usize) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![p.to_path_buf()];
    let mut n = 0;
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            n += 1;
            if n > max_files {
                return total;
            }
            match e.file_type() {
                Ok(t) if t.is_dir() => stack.push(e.path()),
                Ok(_) => total += e.metadata().map(|m| m.len()).unwrap_or(0),
                _ => {}
            }
        }
    }
    total
}

/// `--jogos`: mostra o que está baixando agora.
pub fn debug() {
    let libs = steam_libraries();
    println!("Steam: {}", libs.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "));
    for lib in &libs {
        let Ok(rd) = std::fs::read_dir(lib.join("steamapps")) else { continue };
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with("appmanifest_") {
                let m = std::fs::read_to_string(e.path()).map(|t| vdf_pairs(&t)).unwrap_or_default();
                let mut job = steam_job(&m);
                let app = n.trim_start_matches("appmanifest_").trim_end_matches(".acf");
                if let (Some(j), Some(r)) = (job.as_mut(), steam_root()) {
                    if let Some(v) = live_done(app, lib, &r, &mut HashMap::new()) {
                        j.done = v.min(j.total);
                    }
                }
                println!("  {} · flags {} · {}", m.get("name").cloned().unwrap_or(n), m.get("StateFlags").cloned().unwrap_or_default(), job.map(|j| format!("{} {}", if j.paused { "pausado" } else { "baixando" }, detail(j.done, j.total, 0.0))).unwrap_or_else(|| "instalado".into()));
            }
        }
    }
    let epic = epic_jobs(&mut HashMap::new());
    println!("Epic: {}", if epic.is_empty() { "nada instalando".to_string() } else { epic.iter().map(|(_, n, d, t)| format!("{n} {}", detail(*d, *t, 0.0))).collect::<Vec<_>>().join(", ") });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_sem_numero_vivo_nao_mostra_porcentagem() {
        assert!(!shown("steam-2694490", false));
        assert!(shown("steam-2694490", true));
        assert!(shown("epic-abc", false));
    }

    #[test]
    fn pedacos_do_manifesto_e_do_patch() {
        // pedaço: campo 1 = sha (20 bytes), campo 5 = bytes comprimidos (300 = AC 02)
        let pedaco = |s: u8| [&[0x0A, 20][..], &[s; 20], &[0x28, 0xAC, 0x02]].concat();
        let arquivo = [pedaco(1), pedaco(2)].iter().flat_map(|p| [&[0x32, p.len() as u8][..], p].concat()).collect::<Vec<u8>>();
        let lista = [&[0x0A, arquivo.len() as u8][..], &arquivo].concat();
        let m = [&0x71F6_17D0u32.to_le_bytes()[..], &(lista.len() as u32).to_le_bytes(), &lista].concat();
        let c = depot_chunks(&m);
        assert_eq!((c.len(), c[&[1; 20]]), (2, 300));
        // cabeçalho + o pedaço 2 pronto + um desconhecido + um registro pela metade
        let patch = [&[0u8; 24][..], &[2; 20], &[4, 1, 0, 0], &[9; 20], &[4, 1, 0, 0], &[1; 7]].concat();
        assert_eq!(patch_done(&patch, &c), 300);
        assert!(depot_chunks(&m[..20]).is_empty() && depot_chunks(b"lixo").is_empty());
    }

    #[test]
    fn steam_manifests() {
        let acf = r#""AppState"
{
	"appid"		"730"
	"name"		"Counter-Strike 2"
	"StateFlags"		"1026"
	"SizeOnDisk"		"0"
	"buildid"		"0"
	"BytesToDownload"		"40000000000"
	"BytesDownloaded"		"10000000000"
	"InstalledDepots"
	{
		"731"
		{
			"size"		"123"
		}
	}
}"#;
        let m = vdf_pairs(acf);
        assert_eq!(m["name"], "Counter-Strike 2");
        let j = steam_job(&m).unwrap();
        assert_eq!((j.done, j.total, j.update, j.paused), (10_000_000_000, 40_000_000_000, false, false));
        // instalado e parado: nada
        let idle = acf.replace("1026", "4").replace("\"BytesToDownload\"\t\t\"40000000000\"", "\"BytesToDownload\"\t\t\"0\"");
        assert!(steam_job(&vdf_pairs(&idle)).is_none());
        // atualização pausada
        let paused = acf.replace("1026", "518").replace("\"SizeOnDisk\"\t\t\"0\"", "\"SizeOnDisk\"\t\t\"5\"");
        assert!(steam_job(&vdf_pairs(&paused)).unwrap().paused);
        // aspa escapada no valor e barra dupla no fim do caminho
        assert_eq!(vdf_pairs("\t\"name\"\t\t\"Jogo \\\"Top\\\"\"")["name"], "Jogo \"Top\"");
        assert_eq!(library_paths("\t\t\"path\"\t\t\"D:\\\\\\\\\"")[0], PathBuf::from(r"D:\\"));
        let libs = library_paths("\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Steam\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"E:\\\\SteamLibrary\"\n\t}\n}");
        assert_eq!(libs, vec![PathBuf::from(r"D:\Steam"), PathBuf::from(r"E:\SteamLibrary")]);
        assert_eq!(detail(1_200_000_000, 40_000_000_000, 25_300_000.0), "1,2 GB de 40,0 GB · 25,3 MB/s");
        assert_eq!(size(830_000_000), "830 MB");
    }
}
