//! Quem virou quem depois de copiar ou mover (para o "Desfazer"). Quando o
//! nome já existia, o Windows renomeia ("foto (2).jpg", "foto - Copia.jpg"):
//! aqui casamos origem e destino pelo nome-base, tamanho e data. Na dúvida,
//! nada de par: melhor não oferecer desfazer do que desfazer a coisa errada.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Pastas maiores que isso não são conferidas por dentro (fica lento demais).
const SIG_CAP: usize = 2000;
/// Pasta de origem é relida no máximo nesse intervalo (a soma dela custa caro na UI).
const RECHECK_PASTA: std::time::Duration = std::time::Duration::from_secs(2);

/// O que dá para comparar de um item sem abrir o arquivo.
#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    pub dir: bool,
    pub len: u64,
    pub mtime: Option<SystemTime>,
    /// Pastas: (arquivos, bytes) somando as subpastas; `None` se grande demais.
    pub sig: Option<(u64, u64)>,
}

impl Meta {
    pub fn of(p: &Path) -> Option<Meta> {
        let m = std::fs::symlink_metadata(p).ok()?;
        let dir = m.is_dir();
        Some(Meta { dir, len: if dir { 0 } else { m.len() }, mtime: m.modified().ok(), sig: if dir { dir_sig(p) } else { None } })
    }
}

/// (arquivos, bytes) da pasta inteira, sem seguir atalhos de pasta.
fn dir_sig(p: &Path) -> Option<(u64, u64)> {
    let mut stack = vec![p.to_path_buf()];
    let (mut n, mut bytes, mut seen) = (0u64, 0u64, 0usize);
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).ok()?.flatten() {
            seen += 1;
            if seen > SIG_CAP {
                return None;
            }
            let m = std::fs::symlink_metadata(e.path()).ok()?;
            if m.is_dir() {
                stack.push(e.path());
            } else {
                n += 1;
                bytes += m.len();
            }
        }
    }
    Some((n, bytes))
}

/// Itens novos na pasta (comparando a lista de antes com a de agora).
pub fn new_items(before: &HashSet<PathBuf>, now: &[PathBuf]) -> Vec<PathBuf> {
    now.iter().filter(|p| !before.contains(*p)).cloned().collect()
}

pub fn listing(dir: &Path) -> Option<Vec<PathBuf>> {
    Some(std::fs::read_dir(dir).ok()?.flatten().map(|d| d.path()).collect())
}

fn split(name: &str, dir: bool) -> (&str, &str) {
    if dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// `new` é `orig` ou o mesmo nome com o sufixo que o Windows põe numa colisão:
/// " (2)", " - Copia", " - Cópia (3)", " - Copy"...
pub fn same_name(orig: &str, new: &str, dir: bool) -> bool {
    let (o, n) = (orig.to_lowercase(), new.to_lowercase());
    if o == n {
        return true;
    }
    let (os, oe) = split(&o, dir);
    let (ns, ne) = split(&n, dir);
    if oe != ne || !ns.starts_with(os) {
        return false;
    }
    let mut rest = &ns[os.len()..];
    // " (N)" no fim
    if let Some(r) = rest.strip_suffix(')') {
        if let Some(i) = r.rfind(" (") {
            let num = &r[i + 2..];
            if !num.is_empty() && num.len() <= 4 && num.chars().all(|c| c.is_ascii_digit()) {
                rest = &rest[..i];
            }
        }
    }
    if rest.is_empty() {
        return ns.len() > os.len(); // tinha o " (N)"
    }
    // " - Copia" (uma palavra só, em qualquer idioma)
    match rest.strip_prefix(" - ") {
        Some(w) => !w.is_empty() && w.chars().count() <= 12 && w.chars().all(char::is_alphabetic),
        None => false,
    }
}

fn close_time(a: Option<SystemTime>, b: Option<SystemTime>) -> bool {
    match (a, b) {
        // FAT/exFAT guardam a hora de 2 em 2 s
        (Some(a), Some(b)) => a.duration_since(b).or_else(|_| b.duration_since(a)).map(|d| d.as_secs_f32() <= 2.0).unwrap_or(false),
        _ => false,
    }
}

/// O conteúdo bate? Pastas grandes demais para conferir só passam se a
/// origem já sumiu (movida: não existe mais nada com que confundir).
fn same_content(src: &Meta, new: &Meta, src_gone: bool) -> bool {
    if src.dir != new.dir {
        return false;
    }
    if src.dir {
        return match (src.sig, new.sig) {
            (Some(a), Some(b)) => a == b,
            _ => src_gone,
        };
    }
    src.len == new.len && close_time(src.mtime, new.mtime)
}

/// Uma origem: caminho, como era antes, e se ainda existe igualzinha agora
/// (`Some(true)`), sumiu (`Some(false)`) ou mudou/está no meio (`None`).
#[derive(Clone, Debug)]
pub struct Src {
    pub path: PathBuf,
    pub meta: Meta,
    pub still: Option<bool>,
    /// Quando a origem foi conferida pela última vez (para limitar as pastas).
    ultima: Option<std::time::Instant>,
}

impl Src {
    pub fn new(path: PathBuf) -> Option<Src> {
        let meta = Meta::of(&path)?;
        Some(Src { path, meta, still: Some(true), ultima: None })
    }

    /// Confere de novo se a origem continua lá, igual.
    pub fn recheck(&mut self) {
        if self.meta.dir && self.ultima.is_some_and(|t| t.elapsed() < RECHECK_PASTA) {
            return; // ainda vale a conferência de agora pouco: 'complete' e 'wait' seguem como estão
        }
        self.ultima = Some(std::time::Instant::now());
        self.still = match Meta::of(&self.path) {
            None if !self.path.exists() => Some(false),
            None => None,
            Some(m) if m.dir == self.meta.dir && m.len == self.meta.len && m.sig == self.meta.sig && (m.dir || close_time(m.mtime, self.meta.mtime)) => Some(true),
            Some(_) => None,
        };
    }
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// Chave do índice das origens: (pasta?, extensão, nome-base), tudo minúsculo.
type Key = (bool, String, String);

fn index(srcs: &[Src]) -> HashMap<Key, Vec<usize>> {
    let mut by: HashMap<Key, Vec<usize>> = HashMap::new();
    for (i, s) in srcs.iter().enumerate() {
        let n = file_name(&s.path).to_lowercase();
        let (stem, ext) = split(&n, s.meta.dir);
        by.entry((s.meta.dir, ext.to_string(), stem.to_string())).or_default().push(i);
    }
    by
}

/// Nomes-base de onde `stem` pode ter vindo: ele mesmo, sem " (N)", sem
/// " - Cópia" ou sem os dois. Pode sobrar candidato a mais (o `same_name` confere).
fn base_stems(stem: &str) -> Vec<&str> {
    let paren = |s: &str| -> Option<usize> { s.strip_suffix(')')?.rfind(" (") };
    let dash = |s: &str| s.rfind(" - ");
    let mut out = vec![stem];
    if let Some(i) = paren(stem) {
        out.push(&stem[..i]);
        if let Some(j) = dash(&stem[..i]) {
            out.push(&stem[..j]);
        }
    }
    if let Some(j) = dash(stem) {
        out.push(&stem[..j]);
    }
    out
}

/// Origens cujo nome serve para este item novo (o mesmo ou com sufixo de
/// colisão). Procura no índice em vez de comparar com todas.
fn by_name(srcs: &[Src], by: &HashMap<Key, Vec<usize>>, p: &Path, dir: bool) -> Vec<usize> {
    let n = file_name(p);
    let low = n.to_lowercase();
    let (stem, ext) = split(&low, dir);
    let mut out: Vec<usize> = base_stems(stem)
        .into_iter()
        .filter_map(|b| by.get(&(dir, ext.to_string(), b.to_string())))
        .flatten()
        .copied()
        .filter(|&i| same_name(&file_name(&srcs[i].path), &n, dir))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Casa itens novos com as origens: (novo, origem). Só fica o par em que
/// cada lado tem um único candidato possível.
pub fn pair(srcs: &[Src], new: &[(PathBuf, Meta)]) -> Vec<(PathBuf, usize)> {
    pair_wait(srcs, new).0
}

/// Como `pair`, e também se algum item novo sem par ainda pode casar quando
/// terminar de chegar (tem o nome de uma origem, mas o conteúdo ainda não bate:
/// cópia no meio, a data só vem no fim).
pub fn pair_wait(srcs: &[Src], new: &[(PathBuf, Meta)]) -> (Vec<(PathBuf, usize)>, bool) {
    let by = index(srcs);
    let mut wait = false;
    let cands: Vec<Vec<usize>> = new
        .iter()
        .map(|(p, m)| {
            let named: Vec<usize> = by_name(srcs, &by, p, m.dir).into_iter().filter(|&i| srcs[i].still.is_some()).collect();
            let c: Vec<usize> = named.iter().copied().filter(|&i| same_content(&srcs[i].meta, m, srcs[i].still == Some(false))).collect();
            // pasta grande demais com a origem ainda lá nunca vai casar: não espera por ela
            if c.is_empty() && named.iter().any(|&i| !(srcs[i].meta.dir && srcs[i].meta.sig.is_none() && srcs[i].still == Some(true))) {
                wait = true;
            }
            c
        })
        .collect();
    // e a origem não serve para nenhum outro novo
    let mut uses = vec![0usize; srcs.len()];
    for &i in cands.iter().flatten() {
        uses[i] += 1;
    }
    let out = new.iter().zip(&cands).filter_map(|((p, _), c)| match c[..] {
        [i] if uses[i] == 1 => Some((p.clone(), i)),
        _ => None,
    });
    (out.collect(), wait)
}

/// O que aconteceu com os pares.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// (onde está agora, onde estava)
    Moved(Vec<(PathBuf, PathBuf)>),
    /// Cópias novas.
    Copied(Vec<PathBuf>),
}

/// Mover se todas as origens sumiram, copiar se todas continuam iguais;
/// misturado (ou no meio do caminho) não decide.
pub fn decide(srcs: &[Src], pairs: &[(PathBuf, usize)]) -> Option<Outcome> {
    if pairs.is_empty() {
        return None;
    }
    let still: Vec<Option<bool>> = pairs.iter().map(|(_, i)| srcs[*i].still).collect();
    if still.iter().all(|s| *s == Some(false)) {
        Some(Outcome::Moved(pairs.iter().map(|(n, i)| (n.clone(), srcs[*i].path.clone())).collect()))
    } else if still.iter().all(|s| *s == Some(true)) {
        Some(Outcome::Copied(pairs.iter().map(|(n, _)| n.clone()).collect()))
    } else {
        None
    }
}

fn norm(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

/// Do que o shell contou (origem, destino), fica só o que foi pedido, caiu
/// direto na pasta pedida para aquele item e não existia antes (nada de
/// assumir uma pasta mesclada). `asked`: (item, pasta de destino). Uma passada
/// só, com tudo normalizado uma vez (colar milhares de itens não trava).
pub fn keep_top_level(asked: &[(PathBuf, PathBuf)], before: &HashSet<PathBuf>, got: Vec<(PathBuf, PathBuf)>) -> Vec<(PathBuf, PathBuf)> {
    let asked: HashSet<(String, String)> = asked.iter().map(|(p, d)| (norm(p), norm(d))).collect();
    let before: HashSet<String> = before.iter().map(|p| norm(p)).collect();
    let mut seen = HashSet::new();
    got.into_iter()
        .filter(|(s, d)| {
            let nd = norm(d);
            d.parent().is_some_and(|dp| asked.contains(&(norm(s), norm(dp)))) && !before.contains(&nd) && seen.insert(nd)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn file(len: u64, t: u64) -> Meta {
        Meta { dir: false, len, mtime: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(t)), sig: None }
    }

    fn src(p: &str, m: Meta, still: Option<bool>) -> Src {
        Src { path: PathBuf::from(p), meta: m, still, ultima: None }
    }

    #[test]
    fn nomes_de_colisao() {
        assert!(same_name("foto.jpg", "foto.jpg", false));
        assert!(same_name("foto.jpg", "Foto (2).JPG", false));
        assert!(same_name("foto.jpg", "foto - Copia.jpg", false));
        assert!(same_name("foto.jpg", "foto - Cópia (3).jpg", false));
        assert!(same_name("foto.jpg", "foto - Copy.jpg", false));
        assert!(same_name("Pasta", "Pasta (2)", true));
        assert!(same_name("a.tar.gz", "a.tar (2).gz", false));
        assert!(!same_name("foto.jpg", "foto.png", false));
        assert!(!same_name("foto.jpg", "foto2.jpg", false));
        assert!(!same_name("foto.jpg", "foto - Atalho.lnk", false));
        assert!(!same_name("foto.jpg", "foto (x).jpg", false));
        assert!(!same_name("foto.jpg", "foto - duas palavras.jpg", false));
        assert!(!same_name("foto.jpg", "fotografia.jpg", false));
    }

    #[test]
    fn casa_renomeados_por_tamanho_e_data() {
        let srcs = vec![src(r"C:\a\foto.jpg", file(10, 100), Some(false)), src(r"C:\a\nota.txt", file(3, 50), Some(false))];
        let new = vec![(PathBuf::from(r"C:\b\foto (2).jpg"), file(10, 100)), (PathBuf::from(r"C:\b\nota.txt"), file(3, 51))];
        let p = pair(&srcs, &new);
        assert_eq!(p, vec![(PathBuf::from(r"C:\b\foto (2).jpg"), 0), (PathBuf::from(r"C:\b\nota.txt"), 1)]);
        assert_eq!(decide(&srcs, &p), Some(Outcome::Moved(vec![(PathBuf::from(r"C:\b\foto (2).jpg"), PathBuf::from(r"C:\a\foto.jpg")), (PathBuf::from(r"C:\b\nota.txt"), PathBuf::from(r"C:\a\nota.txt"))])));
    }

    #[test]
    fn tamanho_ou_data_diferente_nao_casa() {
        let srcs = vec![src(r"C:\a\foto.jpg", file(10, 100), Some(true))];
        assert!(pair(&srcs, &[(PathBuf::from(r"C:\b\foto.jpg"), file(11, 100))]).is_empty());
        // ainda copiando: a data só vem no fim
        assert!(pair(&srcs, &[(PathBuf::from(r"C:\b\foto.jpg"), file(10, 900))]).is_empty());
        // origem mudou no meio: não decide
        let mid = vec![src(r"C:\a\foto.jpg", file(10, 100), None)];
        assert!(pair(&mid, &[(PathBuf::from(r"C:\b\foto.jpg"), file(10, 100))]).is_empty());
    }

    #[test]
    fn ambiguo_fica_sem_par() {
        // duas origens iguais de pastas diferentes
        let srcs = vec![src(r"C:\a\foto.jpg", file(10, 100), Some(true)), src(r"C:\x\foto.jpg", file(10, 100), Some(true))];
        let new = vec![(PathBuf::from(r"C:\b\foto.jpg"), file(10, 100)), (PathBuf::from(r"C:\b\foto (2).jpg"), file(10, 100))];
        assert!(pair(&srcs, &new).is_empty());
        // uma origem, dois novos que servem
        let one = vec![src(r"C:\a\foto.jpg", file(10, 100), Some(true))];
        assert!(pair(&one, &new).is_empty());
    }

    #[test]
    fn pastas_conferem_por_dentro() {
        let d = |sig| Meta { dir: true, len: 0, mtime: None, sig };
        let s = vec![src(r"C:\a\Fotos", d(Some((3, 30))), Some(true))];
        assert_eq!(pair(&s, &[(PathBuf::from(r"C:\b\Fotos (2)"), d(Some((3, 30))))]).len(), 1);
        assert!(pair(&s, &[(PathBuf::from(r"C:\b\Fotos"), d(Some((2, 20))))]).is_empty());
        // grande demais: só se já saiu da origem (movida)
        let big = vec![src(r"C:\a\Fotos", d(None), Some(true))];
        assert!(pair(&big, &[(PathBuf::from(r"C:\b\Fotos"), d(None))]).is_empty());
        let gone = vec![src(r"C:\a\Fotos", d(None), Some(false))];
        assert_eq!(pair(&gone, &[(PathBuf::from(r"C:\b\Fotos"), d(None))]).len(), 1);
    }

    #[test]
    fn mover_ou_copiar() {
        let new = vec![(PathBuf::from(r"C:\b\a.txt"), file(1, 1)), (PathBuf::from(r"C:\b\b.txt"), file(2, 2))];
        let copied = vec![src(r"C:\a\a.txt", file(1, 1), Some(true)), src(r"C:\a\b.txt", file(2, 2), Some(true))];
        assert_eq!(decide(&copied, &pair(&copied, &new)), Some(Outcome::Copied(vec![PathBuf::from(r"C:\b\a.txt"), PathBuf::from(r"C:\b\b.txt")])));
        // meio movido, meio não: não oferece nada
        let mixed = vec![src(r"C:\a\a.txt", file(1, 1), Some(true)), src(r"C:\a\b.txt", file(2, 2), Some(false))];
        assert_eq!(decide(&mixed, &pair(&mixed, &new)), None);
        assert_eq!(decide(&copied, &[]), None);
    }

    #[test]
    fn indice_acha_nomes_de_colisao() {
        assert_eq!(base_stems("foto - cópia (3)"), vec!["foto - cópia (3)", "foto - cópia", "foto", "foto"]);
        let srcs = vec![src(r"C:\a\Foto.JPG", file(10, 100), Some(true)), src(r"C:\a\a.tar.gz", file(5, 5), Some(true)), src(r"C:\a\x (2).txt", file(1, 1), Some(true))];
        let by = index(&srcs);
        assert_eq!(by_name(&srcs, &by, Path::new(r"C:\b\foto - Cópia (3).jpg"), false), vec![0]);
        assert_eq!(by_name(&srcs, &by, Path::new(r"C:\b\a.tar (2).gz"), false), vec![1]);
        assert_eq!(by_name(&srcs, &by, Path::new(r"C:\b\x (2) (2).txt"), false), vec![2]);
        assert!(by_name(&srcs, &by, Path::new(r"C:\b\foto.png"), false).is_empty());
        assert!(by_name(&srcs, &by, Path::new(r"C:\b\foto (x).jpg"), false).is_empty());
    }

    #[test]
    fn muitos_itens_casam_rapido() {
        // índice em vez de comparar todos com todos
        let srcs: Vec<Src> = (0..5000).map(|i| src(&format!(r"C:\a\f{i}.txt"), file(i, i), Some(true))).collect();
        let new: Vec<(PathBuf, Meta)> = (0..5000).map(|i| (PathBuf::from(format!(r"C:\b\f{i} (2).txt")), file(i, i))).collect();
        let t = std::time::Instant::now();
        let (p, wait) = pair_wait(&srcs, &new);
        assert_eq!(p.len(), 5000);
        assert!(!wait);
        assert!(t.elapsed().as_secs() < 10);
    }

    #[test]
    fn espera_quem_ainda_esta_chegando() {
        let srcs = vec![src(r"C:\a\a.txt", file(1, 1), Some(true)), src(r"C:\a\grande.iso", file(9, 9), Some(true))];
        // grande.iso já tem o tamanho, mas a data ainda não veio
        let new = vec![(PathBuf::from(r"C:\b\a.txt"), file(1, 1)), (PathBuf::from(r"C:\b\grande.iso"), file(9, 500))];
        let (p, wait) = pair_wait(&srcs, &new);
        assert_eq!(p.len(), 1);
        assert!(wait);
        // chegou inteira
        let new = vec![(PathBuf::from(r"C:\b\a.txt"), file(1, 1)), (PathBuf::from(r"C:\b\grande.iso"), file(9, 9))];
        assert_eq!(pair_wait(&srcs, &new), (vec![(PathBuf::from(r"C:\b\a.txt"), 0), (PathBuf::from(r"C:\b\grande.iso"), 1)], false));
        // ambíguo já com o conteúdo certo não faz esperar
        let two = vec![src(r"C:\a\foto.jpg", file(10, 100), Some(true)), src(r"C:\x\foto.jpg", file(10, 100), Some(true))];
        assert_eq!(pair_wait(&two, &[(PathBuf::from(r"C:\b\foto.jpg"), file(10, 100))]), (vec![], false));
        // nome sem nada a ver também não
        assert!(!pair_wait(&srcs, &[(PathBuf::from(r"C:\b\outro.txt"), file(1, 1))]).1);
        // pasta grande demais com a origem ainda lá nunca casa: não espera
        let d = Meta { dir: true, len: 0, mtime: None, sig: None };
        let big = vec![src(r"C:\a\Fotos", d.clone(), Some(true))];
        assert!(!pair_wait(&big, &[(PathBuf::from(r"C:\b\Fotos"), d)]).1);
    }

    #[test]
    fn lista_de_antes_e_depois() {
        let before: HashSet<PathBuf> = [PathBuf::from(r"C:\b\x.txt")].into_iter().collect();
        let now = vec![PathBuf::from(r"C:\b\x.txt"), PathBuf::from(r"C:\b\x (2).txt")];
        assert_eq!(new_items(&before, &now), vec![PathBuf::from(r"C:\b\x (2).txt")]);
    }

    #[test]
    fn so_o_que_foi_pedido_e_caiu_no_destino() {
        let asked = vec![PathBuf::from(r"C:\a\foto.jpg"), PathBuf::from(r"C:\a\Pasta")];
        let before: HashSet<PathBuf> = [PathBuf::from(r"C:\b\Velha")].into_iter().collect();
        let got = vec![
            (PathBuf::from(r"C:\A\FOTO.jpg"), PathBuf::from(r"C:\b\foto (2).jpg")),
            // filho de pasta copiada: não entra
            (PathBuf::from(r"C:\a\Pasta\x.txt"), PathBuf::from(r"C:\b\Pasta\x.txt")),
            (PathBuf::from(r"C:\a\Pasta"), PathBuf::from(r"C:\b\Pasta")),
            // já existia (mesclou): não entra
            (PathBuf::from(r"C:\a\foto.jpg"), PathBuf::from(r"C:\b\Velha")),
            // pedido para outra pasta (C:\c): não entra
            (PathBuf::from(r"C:\a\outro.txt"), PathBuf::from(r"C:\b\outro.txt")),
        ];
        let asked: Vec<(PathBuf, PathBuf)> = asked.into_iter().map(|p| (p, PathBuf::from(r"C:\b\"))).chain([(PathBuf::from(r"C:\a\outro.txt"), PathBuf::from(r"C:\c"))]).collect();
        assert_eq!(keep_top_level(&asked, &before, got), vec![(PathBuf::from(r"C:\A\FOTO.jpg"), PathBuf::from(r"C:\b\foto (2).jpg")), (PathBuf::from(r"C:\a\Pasta"), PathBuf::from(r"C:\b\Pasta"))]);
    }
}
