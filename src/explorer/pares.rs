//! Quem virou quem depois de copiar ou mover (para o "Desfazer"). Quando o
//! nome já existia, o Windows renomeia ("foto (2).jpg", "foto - Copia.jpg"):
//! aqui casamos origem e destino pelo nome-base, tamanho e data. Na dúvida,
//! nada de par: melhor não oferecer desfazer do que desfazer a coisa errada.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Pastas maiores que isso não são conferidas por dentro (fica lento demais).
const SIG_CAP: usize = 2000;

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
}

impl Src {
    pub fn new(path: PathBuf) -> Option<Src> {
        let meta = Meta::of(&path)?;
        Some(Src { path, meta, still: Some(true) })
    }

    /// Confere de novo se a origem continua lá, igual.
    pub fn recheck(&mut self) {
        self.still = match Meta::of(&self.path) {
            None if !self.path.exists() => Some(false),
            None => None,
            Some(m) if m.dir == self.meta.dir && m.len == self.meta.len && m.sig == self.meta.sig && (m.dir || close_time(m.mtime, self.meta.mtime)) => Some(true),
            Some(_) => None,
        };
    }
}

/// Casa itens novos com as origens: (novo, origem). Só fica o par em que
/// cada lado tem um único candidato possível.
pub fn pair(srcs: &[Src], new: &[(PathBuf, Meta)]) -> Vec<(PathBuf, usize)> {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let ok = |s: &Src, (p, m): &(PathBuf, Meta)| s.still.is_some() && same_name(&name(&s.path), &name(p), s.meta.dir) && same_content(&s.meta, m, s.still == Some(false));
    let mut out = Vec::new();
    for n in new {
        let cands: Vec<usize> = (0..srcs.len()).filter(|&i| ok(&srcs[i], n)).collect();
        if let [i] = cands[..] {
            // e a origem não serve para nenhum outro novo
            if new.iter().filter(|o| ok(&srcs[i], o)).count() == 1 {
                out.push((n.0.clone(), i));
            }
        }
    }
    out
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
/// direto em `dest` e não existia antes (nada de assumir uma pasta mesclada).
pub fn keep_top_level(asked: &[PathBuf], dest: &Path, before: &HashSet<PathBuf>, got: Vec<(PathBuf, PathBuf)>) -> Vec<(PathBuf, PathBuf)> {
    let asked: HashSet<String> = asked.iter().map(|p| norm(p)).collect();
    let before: HashSet<String> = before.iter().map(|p| norm(p)).collect();
    let dest = norm(dest);
    let mut seen = HashSet::new();
    got.into_iter()
        .filter(|(s, d)| asked.contains(&norm(s)) && d.parent().map(norm).as_deref() == Some(dest.as_str()) && !before.contains(&norm(d)) && seen.insert(norm(d)))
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
        Src { path: PathBuf::from(p), meta: m, still }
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
        ];
        assert_eq!(keep_top_level(&asked, Path::new(r"C:\b\"), &before, got), vec![(PathBuf::from(r"C:\A\FOTO.jpg"), PathBuf::from(r"C:\b\foto (2).jpg")), (PathBuf::from(r"C:\a\Pasta"), PathBuf::from(r"C:\b\Pasta"))]);
    }
}
