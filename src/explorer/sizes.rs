//! Tamanho das pastas (o Explorer do Windows não mostra): uma thread soma o
//! que tem dentro de cada pasta da lista, sem abrir arquivo nenhum (nada do
//! OneDrive é baixado), e avisa a janela conforme vai terminando.

use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Pastas muito grandes: para de contar aqui e mostra "mais de".
const MAX_ENTRIES: usize = 400_000;
/// Depois disso a conta é refeita quando a pasta aparece de novo.
const FRESH: Duration = Duration::from_secs(120);
#[cfg(windows)]
const ATTR_REPARSE: u32 = 0x400;

#[derive(Clone, Copy)]
pub struct Size {
    pub bytes: u64,
    /// `false`: parou no limite (a pasta tem pelo menos isso).
    pub complete: bool,
}

static CACHE: Mutex<Option<HashMap<PathBuf, (Size, Instant)>>> = Mutex::new(None);

pub fn get(p: &Path) -> Option<Size> {
    CACHE.lock().ok()?.as_ref()?.get(p).map(|(s, _)| *s)
}

fn fresh(p: &Path) -> bool {
    CACHE.lock().ok().and_then(|c| c.as_ref().and_then(|m| m.get(p).map(|(_, t)| t.elapsed() < FRESH))).unwrap_or(false)
}

fn put(p: PathBuf, s: Size) {
    if let Ok(mut c) = CACHE.lock() {
        let m = c.get_or_insert_with(HashMap::new);
        if m.len() > 5000 {
            m.retain(|_, (_, t)| t.elapsed() < FRESH);
        }
        m.insert(p, (s, Instant::now()));
    }
}

/// Soma as pastas em `dirs` (na ordem); `notify` a cada pasta pronta.
/// Devolve a bandeira para cancelar (trocou de pasta).
pub fn start(dirs: Vec<PathBuf>, notify: impl Fn() + Send + 'static) -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    let todo: Vec<PathBuf> = dirs.into_iter().filter(|d| !fresh(d)).collect();
    if todo.is_empty() {
        return cancel;
    }
    let c = cancel.clone();
    let _ = std::thread::Builder::new().name("tamanho-pastas".into()).spawn(move || {
        super::fs::prioridade_baixa();
        let mut last = Instant::now();
        for (i, d) in todo.iter().enumerate() {
            if c.load(Ordering::Relaxed) {
                return;
            }
            let s = measure(d, &c);
            if c.load(Ordering::Relaxed) {
                return;
            }
            put(d.clone(), s);
            if last.elapsed() > Duration::from_millis(150) || i + 1 == todo.len() {
                notify();
                last = Instant::now();
            }
        }
    });
    cancel
}

/// Soma tudo dentro de `dir` (sem seguir atalhos de pasta/junções).
pub fn measure(dir: &Path, cancel: &AtomicBool) -> Size {
    // não sai do sistema de arquivos da pasta, e /proc e pastas da rede não são somados
    #[cfg(target_os = "linux")]
    let dev = match dir.metadata() {
        Ok(m) if super::unidades::de(dir).is_none_or(|m| m.local()) => m.dev(),
        _ => return Size { bytes: 0, complete: true },
    };
    let mut stack = vec![dir.to_path_buf()];
    let (mut bytes, mut seen) = (0u64, 0usize);
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for de in rd.flatten() {
            seen += 1;
            if seen >= MAX_ENTRIES || (seen % 2048 == 0 && cancel.load(Ordering::Relaxed)) {
                return Size { bytes, complete: false };
            }
            let Ok(md) = de.metadata() else { continue };
            // arquivo com o atributo (placeholder "somente online" do OneDrive) conta pelo tamanho;
            // pasta só não desce se for junção/atalho (senão laço), não placeholder
            if md.is_dir() {
                #[cfg(target_os = "linux")]
                if md.dev() == dev {
                    stack.push(de.path());
                }
                #[cfg(windows)]
                if md.file_attributes() & ATTR_REPARSE == 0 || std::fs::read_link(de.path()).is_err() {
                    stack.push(de.path());
                }
            } else {
                #[cfg(target_os = "linux")]
                let n = md.len();
                #[cfg(windows)]
                let n = md.file_size();
                bytes += n;
            }
        }
    }
    Size { bytes, complete: true }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_nested() {
        let root = std::env::temp_dir().join(format!("ilhota-tam-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::write(root.join("x.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(root.join("a/b/y.bin"), vec![0u8; 234]).unwrap();
        let s = measure(&root, &AtomicBool::new(false));
        assert_eq!(s.bytes, 1234);
        assert!(s.complete);
        let _ = std::fs::remove_dir_all(&root);
    }
}
