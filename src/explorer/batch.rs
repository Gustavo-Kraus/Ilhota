//! Ações em lote do explorador (renomear vários, zip, converter imagens),
//! marcadores coloridos e as pastas abertas há pouco.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Cores dos marcadores (nome, cor 0..1).
pub const TAGS: [(&str, [f32; 4]); 6] = [
    ("Vermelho", [0.94, 0.33, 0.31, 1.0]),
    ("Laranja", [0.98, 0.60, 0.22, 1.0]),
    ("Amarelo", [0.98, 0.82, 0.25, 1.0]),
    ("Verde", [0.36, 0.80, 0.42, 1.0]),
    ("Azul", [0.33, 0.60, 0.98, 1.0]),
    ("Roxo", [0.70, 0.45, 0.95, 1.0]),
];

static TAG_CACHE: Mutex<Option<HashMap<String, u8>>> = Mutex::new(None);

fn tags_file() -> PathBuf {
    crate::config::dir().join("marcadores.txt")
}

use super::fs::{chave as key, existe, renomear};

/// "3\tC:\pasta\arquivo.txt" por linha.
pub fn parse_tags(s: &str) -> HashMap<String, u8> {
    s.lines()
        .filter_map(|l| {
            let (c, p) = l.split_once('\t')?;
            let c: u8 = c.trim().parse().ok().filter(|c| (*c as usize) < TAGS.len())?;
            let p = p.trim();
            (!p.is_empty()).then(|| (key(Path::new(p)), c))
        })
        .collect()
}

fn with_tags<R>(f: impl FnOnce(&mut HashMap<String, u8>) -> R) -> R {
    let mut g = TAG_CACHE.lock().unwrap();
    let map = g.get_or_insert_with(|| parse_tags(&std::fs::read_to_string(tags_file()).unwrap_or_default()));
    f(map)
}

/// Marcador do arquivo/pasta.
pub fn tag_of(p: &Path) -> Option<u8> {
    with_tags(|m| m.get(&key(p)).copied())
}

/// Marca (ou desmarca com `None`) e salva.
pub fn set_tag(paths: &[PathBuf], tag: Option<u8>) {
    let text = with_tags(|m| {
        for p in paths {
            match tag {
                Some(c) => {
                    m.insert(key(p), c);
                }
                None => {
                    m.remove(&key(p));
                }
            }
        }
        let mut v: Vec<(&String, &u8)> = m.iter().collect();
        v.sort();
        v.iter().map(|(p, c)| format!("{c}\t{p}\n")).collect::<String>()
    });
    let _ = std::fs::write(tags_file(), text);
}

/// Tudo que tem o marcador `c` e ainda existe.
// ---------- limpeza de Downloads ----------

const INSTALLERS: &[&str] = if cfg!(windows) { &["exe", "msi", "msix", "msixbundle", "appx", "appxbundle", "iso"] } else { &["deb", "rpm", "exe", "msi", "iso"] };
const ARCHIVES: &[&str] = &["zip", "rar", "7z"];
const DAY: u64 = 864_000_000_000; // em unidades de 100 ns

/// Instaladores com mais de 2 semanas e compactados que já têm a pasta
/// extraída do lado (com mais de 2 dias).
pub fn cleanup_candidates(items: &[super::fs::Entry], now: u64) -> Vec<&super::fs::Entry> {
    let dirs: std::collections::HashSet<String> = items.iter().filter(|e| e.is_dir).map(|e| e.name.to_lowercase()).collect();
    items
        .iter()
        .filter(|e| !e.is_dir)
        .filter(|e| {
            let age = now.saturating_sub(e.modified);
            if INSTALLERS.contains(&e.ext.as_str()) {
                return age > 14 * DAY;
            }
            if ARCHIVES.contains(&e.ext.as_str()) && age > 2 * DAY {
                let stem = e.name[..e.name.len() - e.ext.len() - 1].to_lowercase();
                return dirs.contains(&stem);
            }
            false
        })
        .collect()
}

fn snooze_file() -> PathBuf {
    crate::config::dir().join("limpeza-downloads.txt")
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// "Agora não": some por uma semana.
pub fn snooze_cleanup() {
    if !QUIET.load(std::sync::atomic::Ordering::Relaxed) {
        let _ = std::fs::write(snooze_file(), unix_now().to_string());
    }
}

pub fn cleanup_snoozed() -> bool {
    std::fs::read_to_string(snooze_file()).ok().and_then(|t| t.trim().parse::<u64>().ok()).is_some_and(|t| unix_now().saturating_sub(t) < 7 * 86400)
}

pub fn tagged(c: u8) -> Vec<PathBuf> {
    with_tags(|m| m.iter().filter(|(_, v)| **v == c).map(|(p, _)| PathBuf::from(p)).filter(|p| super::fs::is_shell(p) || existe(p)).collect())
}

/// Marcadores que têm alguma coisa.
pub fn tags_in_use() -> Vec<u8> {
    let mut v: Vec<u8> = with_tags(|m| m.values().copied().collect());
    v.sort();
    v.dedup();
    v
}

// ---------- pastas recentes ----------

fn recent_file() -> PathBuf {
    crate::config::dir().join("pastas-recentes.txt")
}

/// Últimas pastas abertas no explorador (a mais nova primeiro).
pub fn recent_folders() -> Vec<PathBuf> {
    std::fs::read_to_string(recent_file()).unwrap_or_default().lines().map(PathBuf::from).filter(|p| p.is_dir()).collect()
}

/// Desenho de teste (`--explorer-snapshot`): não grava nada do usuário.
pub static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn remember_folder(p: &Path) {
    if QUIET.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut v = recent_folders();
    v.retain(|x| key(x) != key(p));
    v.insert(0, p.to_path_buf());
    v.truncate(12);
    let text: String = v.iter().map(|p| format!("{}\n", p.display())).collect();
    let _ = std::fs::write(recent_file(), text);
}

// ---------- pastas fixadas (seção "Fixados" da lateral) ----------

fn pinned_file() -> PathBuf {
    crate::config::dir().join("pastas-fixadas.txt")
}

/// Pastas fixadas pelo usuário, na ordem em que foram fixadas. Inclui as que
/// não existem agora (pen drive fora): quem desenha decide se mostra.
pub fn pinned_folders() -> Vec<PathBuf> {
    parse_pinned(&std::fs::read_to_string(pinned_file()).unwrap_or_default())
}

pub fn is_pinned(p: &Path) -> bool {
    pinned_folders().iter().any(|x| key(x) == key(p))
}

/// Fixa (no fim) ou desafixa uma pasta; grava na hora.
pub fn set_pinned(p: &Path, pin: bool) -> Result<(), String> {
    if QUIET.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(());
    }
    let v = toggle_pinned(pinned_folders(), p, pin);
    let text: String = v.iter().map(|p| format!("{}\n", p.display())).collect();
    std::fs::write(pinned_file(), text).map_err(|e| e.to_string())
}

fn parse_pinned(s: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    for l in s.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let p = PathBuf::from(l);
        if !v.iter().any(|x| key(x) == key(&p)) {
            v.push(p);
        }
    }
    v
}

fn toggle_pinned(mut v: Vec<PathBuf>, p: &Path, pin: bool) -> Vec<PathBuf> {
    let had = v.iter().any(|x| key(x) == key(p));
    if pin && !had {
        v.push(p.to_path_buf());
    } else if !pin {
        v.retain(|x| key(x) != key(p));
    }
    v
}

#[cfg(test)]
mod testes_fixados {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn fixar_e_desafixar() {
        let a = PathBuf::from(r"C:\Projetos");
        let b = PathBuf::from(r"D:\Fotos");
        let v = toggle_pinned(Vec::new(), &a, true);
        let v = toggle_pinned(v, &b, true);
        assert_eq!(v, vec![a.clone(), b.clone()]);
        // de novo não duplica, nem com maiúsculas diferentes
        let v = toggle_pinned(v, Path::new(r"c:\projetos"), true);
        assert_eq!(v.len(), 2);
        let v = toggle_pinned(v, Path::new(r"c:\PROJETOS"), false);
        assert_eq!(v, vec![b.clone()]);
        let txt = [r"C:\A", "", r"  C:\a ", r"D:\B"].join("\n");
        assert_eq!(parse_pinned(&txt), vec![PathBuf::from(r"C:\A"), PathBuf::from(r"D:\B")]);
    }
}

// ---------- renomear em lote ----------

/// Nomes novos: "base (1).ext", "base (2).ext"... na ordem dada.
pub fn batch_names(items: &[PathBuf], base: &str) -> Vec<(PathBuf, PathBuf)> {
    let width = items.len().to_string().len();
    items
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            let n = format!("{:0width$}", i + 1);
            let name = format!("{} ({n}){ext}", base.trim());
            (p.clone(), p.with_file_name(name))
        })
        .collect()
}

/// Renomeia todos; devolve quantos deram certo.
pub fn batch_rename(items: &[PathBuf], base: &str) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    let base = base.trim();
    if base.is_empty() || base.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|']) {
        return Err("Nome inválido".into());
    }
    let plan = batch_names(items, base);
    if plan.iter().any(|(from, to)| existe(to) && !items.iter().any(|i| i == to) && from != to) {
        return Err("Já existe um arquivo com um desses nomes".into());
    }
    Ok(rename_pairs(&plan))
}

/// Renomeia cada (de, para) em dois passos (nomes temporários primeiro: troca
/// A↔B não colide). Devolve os que deram certo.
pub fn rename_pairs(plan: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
    let mut temp = Vec::new();
    for (k, (from, _)) in plan.iter().enumerate() {
        let t = from.with_file_name(format!(".ilhota-renomeando-{k}-{}", std::process::id()));
        if renomear(from, &t).is_ok() {
            temp.push((t, k));
        }
    }
    let mut ok = Vec::new();
    for (t, k) in temp {
        if renomear(&t, &plan[k].1).is_ok() {
            ok.push(plan[k].clone());
        } else {
            // o arquivo pode estar seguro por antivírus ou indexador: tenta mais algumas vezes
            let voltou = (0..3).any(|tentativa| {
                if tentativa > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                renomear(&t, &plan[k].0).is_ok()
            });
            if !voltou {
                crate::log(&format!("renomear em lote: {} ficou com o nome temporário", t.display()));
            }
        }
    }
    ok
}

// ---------- zip ----------

pub(super) fn unique(p: PathBuf) -> PathBuf {
    if !existe(&p) {
        return p;
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| p.with_file_name(format!("{stem} ({n}){ext}"))).find(|c| !existe(c)).unwrap_or(p)
}

#[cfg(windows)]
fn tar(args: &[&std::ffi::OsStr], cwd: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let exe = Path::new(&sys).join(r"System32\tar.exe");
    let out = std::process::Command::new(exe).args(args).current_dir(cwd).creation_flags(0x0800_0000).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).lines().next().unwrap_or("falhou").to_string())
    }
}

/// Compacta os itens (todos na mesma pasta) num .zip ao lado deles.
pub fn zip(folder: &Path, items: &[PathBuf]) -> Result<PathBuf, String> {
    let name = if items.len() == 1 {
        items[0].file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Arquivos".into())
    } else {
        folder.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Arquivos".into())
    };
    let out = unique(folder.join(format!("{name}.zip")));
    #[cfg(target_os = "linux")]
    return super::shell::compactar(folder, items, &out).map(|()| out);
    #[cfg(windows)]
    {
    let mut args: Vec<std::ffi::OsString> = vec!["-a".into(), "-c".into(), "-f".into(), out.clone().into_os_string()];
    for i in items {
        if let Some(n) = i.file_name() {
            args.push(n.to_os_string());
        }
    }
    let refs: Vec<&std::ffi::OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    tar(&refs, folder)?;
    Ok(out)
    }
}

/// Extrai o .zip numa pasta com o nome dele.
pub fn unzip(file: &Path) -> Result<PathBuf, String> {
    let folder = file.parent().ok_or("sem pasta")?;
    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Extraído".into());
    #[cfg(target_os = "linux")]
    let stem = stem.strip_suffix(".tar").map(str::to_string).unwrap_or(stem);
    let dest = unique(folder.join(stem));
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    let r = super::shell::extrair(file, &dest);
    #[cfg(windows)]
    let r = tar(&["-x".as_ref(), "-f".as_ref(), file.as_os_str(), "-C".as_ref(), dest.as_os_str()], folder);
    if r.is_err() {
        let _ = std::fs::remove_dir(&dest);
    }
    r.map(|_| dest)
}

pub fn is_zip(p: &Path) -> bool {
    #[cfg(target_os = "linux")]
    if super::shell::compactado(p) {
        return true;
    }
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

// ---------- converter imagens ----------

pub fn is_image(p: &Path) -> bool {
    let e = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    matches!(e.as_str(), "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff" | "webp" | "heic" | "jfif" | "ico")
}

/// Converte para PNG (`png`) ou JPG; o original fica. Devolve o arquivo novo.
/// Pixels BGRA (sem pré-multiplicar) viram BGR sobre fundo branco: o transparente
/// sai branco no JPG, e não com a cor escondida (quase sempre preta).
#[cfg(windows)]
fn sobre_branco(bgra: &[u8]) -> Vec<u8> {
    bgra.chunks_exact(4)
        .flat_map(|p| {
            let a = p[3] as u32;
            [0, 1, 2].map(|c| ((p[c] as u32 * a + 255 * (255 - a) + 127) / 255) as u8)
        })
        .collect()
}

#[cfg(target_os = "linux")]
pub use super::miniaturas::converter as convert_image;

#[cfg(windows)]
pub fn convert_image(src: &Path, png: bool) -> Result<PathBuf, String> {
    use windows::core::HSTRING;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    let out = unique(src.with_extension(if png { "png" } else { "jpg" }));
    let r = (|| -> windows::core::Result<()> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let dec = wic.CreateDecoderFromFilename(&HSTRING::from(src.as_os_str()), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let frame = dec.GetFrame(0)?;
            // sempre com alfa: o JPG compõe sobre branco (não dá para descartar o alfa sem isso)
            let conv = wic.CreateFormatConverter()?;
            conv.Initialize(&frame, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
            let (mut w, mut h) = (0, 0);
            conv.GetSize(&mut w, &mut h)?;
            let stream = wic.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(out.as_os_str()), 0x4000_0000)?;
            let enc = wic.CreateEncoder(if png { &GUID_ContainerFormatPng } else { &GUID_ContainerFormatJpeg }, std::ptr::null())?;
            enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut fr = None;
            enc.CreateNewFrame(&mut fr, std::ptr::null_mut())?;
            let fr = fr.ok_or_else(windows::core::Error::empty)?;
            fr.Initialize(None)?;
            fr.SetSize(w, h)?;
            let mut fmt = if png { GUID_WICPixelFormat32bppBGRA } else { GUID_WICPixelFormat24bppBGR };
            fr.SetPixelFormat(&mut fmt)?;
            if png {
                fr.WriteSource(&conv, std::ptr::null())?;
            } else {
                let mut px = vec![0u8; w as usize * h as usize * 4];
                conv.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
                let rgb = sobre_branco(&px);
                let bmp = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat24bppBGR, w * 3, &rgb)?;
                fr.WriteSource(&bmp, std::ptr::null())?;
            }
            fr.Commit()?;
            enc.Commit()?;
        }
        Ok(())
    })();
    match r {
        Ok(()) => Ok(out),
        Err(e) => {
            let _ = std::fs::remove_file(&out);
            Err(format!("Não deu para converter {}: {}", src.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(), e.message()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn transparente_vira_branco_no_jpg() {
        assert_eq!(sobre_branco(&[0, 0, 0, 0]), vec![255, 255, 255]); // totalmente transparente
        assert_eq!(sobre_branco(&[10, 20, 30, 255]), vec![10, 20, 30]); // opaco: cor intacta
        assert_eq!(sobre_branco(&[0, 0, 0, 128]), vec![127, 127, 127]); // meio-termo
    }

    #[test]
    fn cleanup() {
        use super::super::fs::{Cloud, Entry};
        let now = 400 * DAY;
        let e = |name: &str, is_dir: bool, days_old: u64| Entry {
            name: name.into(),
            path: name.into(),
            is_dir,
            size: 10,
            modified: now - days_old * DAY,
            attrs: 0,
            ext: if is_dir { String::new() } else { name.rsplit('.').next().unwrap().to_lowercase() },
            cloud: Cloud::None,
        };
        let items = vec![e("Setup.exe", false, 30), e("Novo.exe", false, 3), e("Jogo.zip", false, 10), e("Jogo", true, 10), e("Fotos.zip", false, 10), e("nota.txt", false, 99)];
        let got: Vec<&str> = cleanup_candidates(&items, now).iter().map(|e| e.name.as_str()).collect();
        assert_eq!(got, ["Setup.exe", "Jogo.zip"]);
    }

    #[cfg(windows)]
    #[test]
    fn names() {
        let items: Vec<PathBuf> = (0..12).map(|i| PathBuf::from(format!(r"C:\f\img{i}.JPG"))).collect();
        let plan = batch_names(&items, " Férias ");
        assert_eq!(plan[0].1, PathBuf::from(r"C:\f\Férias (01).JPG"));
        assert_eq!(plan[11].1, PathBuf::from(r"C:\f\Férias (12).JPG"));
        let one = batch_names(&[PathBuf::from(r"C:\f\pasta")], "X");
        assert_eq!(one[0].1, PathBuf::from(r"C:\f\X (1)"));
    }

    #[cfg(windows)]
    #[test]
    fn tag_file() {
        let m = parse_tags("0\tC:\\A\\b.txt\n9\tC:\\x\nlixo\n4\tC:\\Fotos\n");
        assert_eq!(m.len(), 2);
        assert_eq!(m.get(r"c:\a\b.txt"), Some(&0));
        assert_eq!(m.get(r"c:\fotos"), Some(&4));
    }

    /// Numa pasta temporária: renomear em lote, zip/unzip (tar do Windows) e BMP → PNG/JPG.
    #[test]
    fn real_files() {
        let dir = std::env::temp_dir().join(format!("ilhota-lote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = ["b.txt", "a.txt", "c.txt"].iter().map(|n| dir.join(n)).collect();
        for f in &files {
            std::fs::write(f, f.file_name().unwrap().to_string_lossy().as_bytes()).unwrap();
        }
        assert_eq!(batch_rename(&files, "Nota").unwrap().len(), 3);
        assert_eq!(std::fs::read_to_string(dir.join("Nota (1).txt")).unwrap(), "b.txt");
        assert!(batch_rename(&[dir.join("Nota (1).txt")], "a/b").is_err());
        let renamed: Vec<PathBuf> = (1..=3).map(|i| dir.join(format!("Nota ({i}).txt"))).collect();
        let z = zip(&dir, &renamed).unwrap();
        assert!(z.exists() && std::fs::metadata(&z).unwrap().len() > 0);
        let out = unzip(&z).unwrap();
        assert_eq!(std::fs::read_to_string(out.join("Nota (2).txt")).unwrap(), "a.txt");
        // BMP 1×1 vermelho
        let mut bmp = vec![b'B', b'M'];
        bmp.extend_from_slice(&58u32.to_le_bytes());
        bmp.extend_from_slice(&[0, 0, 0, 0]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&1i32.to_le_bytes());
        bmp.extend_from_slice(&1i32.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&24u16.to_le_bytes());
        bmp.extend_from_slice(&[0; 24]);
        bmp.extend_from_slice(&[0, 0, 255, 0]);
        let src = dir.join("ponto.bmp");
        std::fs::write(&src, bmp).unwrap();
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let png = convert_image(&src, true).unwrap();
        assert_eq!(&std::fs::read(&png).unwrap()[1..4], b"PNG");
        let jpg = convert_image(&src, false).unwrap();
        assert_eq!(&std::fs::read(&jpg).unwrap()[..2], &[0xFF, 0xD8]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn kinds() {
        assert!(is_image(Path::new("a.JPEG")));
        assert!(!is_image(Path::new("a.txt")));
        assert!(is_zip(Path::new(r"C:\a.ZIP")));
    }
}
