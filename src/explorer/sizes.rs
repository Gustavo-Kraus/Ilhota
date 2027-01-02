//! Tamanho das pastas (o Explorer do Windows não mostra): uma thread soma o
//! que tem dentro de cada pasta da lista, sem abrir arquivo nenhum (nada do
//! OneDrive é baixado), e avisa a janela conforme vai terminando.

use std::collections::HashMap;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
#[cfg(windows)]
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Pastas muito grandes: para de contar aqui e mostra "mais de".
pub const MAX_ENTRIES: usize = 400_000;
/// Depois disso a conta é refeita quando a pasta aparece de novo.
const FRESH: Duration = Duration::from_secs(120);
#[cfg(windows)]
const ATTR_REPARSE: u32 = 0x400;
/// Só na nuvem: OFFLINE, RECALL_ON_OPEN e RECALL_ON_DATA_ACCESS.
#[cfg(windows)]
const ATTR_NUVEM: u32 = 0x1000 | 0x40000 | 0x400000;

#[derive(Clone, Copy)]
pub struct Size {
    pub bytes: u64,
    /// O que ocupa neste disco: sem o que só está na nuvem, e zero se a pasta é um atalho.
    pub disco: u64,
    /// `false`: parou no limite ou ainda está contando (a pasta tem pelo menos isso).
    pub complete: bool,
}

#[derive(Clone, Copy)]
struct Conta {
    s: Size,
    /// `None`: o que tem dentro mudou, conta de novo.
    quando: Option<Instant>,
    /// Até quantos itens contou (0: ainda contando).
    max: usize,
}

static CACHE: Mutex<Option<HashMap<PathBuf, Conta>>> = Mutex::new(None);

pub fn get(p: &Path) -> Option<Size> {
    CACHE.lock().ok()?.as_ref()?.get(p).map(|c| c.s)
}

fn recente(c: &Conta) -> bool {
    c.quando.is_some_and(|t| t.elapsed() < FRESH)
}

fn fresh(p: &Path, max: usize) -> bool {
    let c = CACHE.lock().ok().and_then(|c| c.as_ref()?.get(p).copied());
    c.is_some_and(|c| recente(&c) && (c.s.complete || c.max >= max))
}

fn put(p: PathBuf, s: Size, max: usize) {
    if let Ok(mut c) = CACHE.lock() {
        let m = c.get_or_insert_with(HashMap::new);
        if m.len() > 5000 {
            m.retain(|_, c| recente(c));
        }
        // a conta pela metade não toma o lugar de uma que já foi mais longe
        if max == 0 && m.get(&p).is_some_and(|c| c.s.complete || c.s.bytes > s.bytes) {
            return;
        }
        m.insert(p, Conta { s, quando: Some(Instant::now()), max });
    }
}

/// Algo mudou em `dir`: refaz a conta das pastas que a contêm e, com `dentro`, das que
/// estão nela. Até lá vale o número antigo.
pub fn venceu(dir: &Path, dentro: bool) {
    if let Ok(mut c) = CACHE.lock() {
        for (p, c) in c.iter_mut().flatten() {
            if dir.starts_with(p) || dentro && p.starts_with(dir) {
                c.quando = None;
            }
        }
    }
}

/// Soma as pastas em `dirs`, `linhas` de cada vez e até `max` itens em cada; `notify`
/// conforme os números mudam. Devolve a bandeira para cancelar (trocou de pasta).
pub fn start(dirs: Vec<PathBuf>, max: usize, linhas: usize, notify: impl Fn() + Send + 'static) -> Arc<AtomicBool> {
    let cancel = Arc::new(AtomicBool::new(false));
    let todo: Vec<PathBuf> = dirs.into_iter().filter(|d| !fresh(d, max)).collect();
    if todo.is_empty() {
        return cancel;
    }
    let fila = Arc::new((todo, AtomicUsize::new(0), Mutex::new((notify, Instant::now()))));
    for _ in 0..linhas.min(fila.0.len()) {
        let (c, fila) = (cancel.clone(), fila.clone());
        let _ = std::thread::Builder::new().name("tamanho-pastas".into()).spawn(move || {
            super::fs::prioridade_baixa();
            let avisa = |ja: bool| {
                let mut n = fila.2.lock().unwrap();
                if ja || n.1.elapsed() > Duration::from_millis(150) {
                    (n.0)();
                    n.1 = Instant::now();
                }
            };
            while let Some(d) = fila.0.get(fila.1.fetch_add(1, Ordering::Relaxed)) {
                let s = medir(d, max, &c, &mut |s| {
                    put(d.clone(), s, 0);
                    avisa(false);
                });
                if c.load(Ordering::Relaxed) {
                    return;
                }
                put(d.clone(), s, max);
                avisa(false);
            }
            drop(c); // antes do aviso: quem olha a bandeira já vê que esta acabou
            avisa(true);
        });
    }
    cancel
}

/// Soma tudo dentro de `dir` (sem seguir atalhos de pasta/junções).
#[cfg(any(test, target_os = "linux"))]
pub fn measure(dir: &Path, cancel: &AtomicBool) -> Size {
    medir(dir, MAX_ENTRIES, cancel, &mut |_| {})
}

/// `parcial` recebe o que já somou, de meio em meio segundo.
fn medir(dir: &Path, max: usize, cancel: &AtomicBool, parcial: &mut dyn FnMut(Size)) -> Size {
    // não sai do sistema de arquivos da pasta, e /proc e pastas da rede não são somados
    #[cfg(target_os = "linux")]
    let dev = match dir.metadata() {
        Ok(m) if super::unidades::de(dir).is_none_or(|m| m.local()) => m.dev(),
        _ => return Size { bytes: 0, disco: 0, complete: true },
    };
    let mut stack = vec![dir.to_path_buf()];
    let (mut bytes, mut disco, mut seen) = (0u64, 0u64, 0usize);
    // o que está do outro lado de um atalho ocupa espaço lá, não aqui
    let aqui = std::fs::read_link(dir).is_err();
    let mut ultimo = Instant::now();
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for de in rd.flatten() {
            seen += 1;
            if seen >= max || (seen % 2048 == 0 && cancel.load(Ordering::Relaxed)) {
                return Size { bytes, disco, complete: false };
            }
            if seen % 2048 == 0 && ultimo.elapsed() > Duration::from_millis(500) {
                parcial(Size { bytes, disco, complete: false });
                ultimo = Instant::now();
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
                let (n, local) = (md.len(), true);
                #[cfg(windows)]
                let (n, local) = (md.file_size(), md.file_attributes() & ATTR_NUVEM == 0);
                bytes += n;
                if local && aqui {
                    disco += n;
                }
            }
        }
    }
    Size { bytes, disco, complete: true }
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
        assert!(s.complete && s.disco == 1234);
        // o limite da lista não serve para o mapa, e o que mudou dentro vence a conta
        let a = root.join("a");
        put(a.clone(), Size { bytes: 9, disco: 9, complete: false }, 10);
        assert!(fresh(&a, 10) && !fresh(&a, 11));
        put(a.clone(), Size { bytes: 5, disco: 5, complete: false }, 0);
        assert_eq!(get(&a).unwrap().bytes, 9, "a conta pela metade não encolhe");
        let (tx, rx) = std::sync::mpsc::channel();
        start(vec![a.clone()], usize::MAX, 3, move || {
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(fresh(&a, usize::MAX) && get(&a).unwrap().disco == 234);
        venceu(&root.join("outra"), true);
        assert!(fresh(&a, 1));
        venceu(&root.join("a/b"), false);
        assert!(!fresh(&a, 1) && get(&a).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }
}
