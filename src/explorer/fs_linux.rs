//! Parte do Linux do sistema de arquivos do explorador: listar, pastas XDG e datas.

use super::fs::{Cloud, Entry};
use super::lixeira;
use std::ffi::CString;
use std::io::{Error, ErrorKind};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub use super::unidades::{unidades as drives, Drive};

/// Nome com ponto na frente.
pub const ATTR_HIDDEN: u32 = 0x2;
pub const ATTR_SYSTEM: u32 = 0x4;
/// Pasta com ícone próprio (Downloads, Imagens...).
const ATTR_PROPRIA: u32 = 0x1;
/// Link simbólico (a busca nas subpastas não entra nele).
pub const ATTR_LINK: u32 = 0x400;

/// Pasta do usuário.
pub fn casa() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|p| p.is_absolute())
}

/// Existe mesmo, inclusive um link quebrado.
pub fn existe(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// É uma pasta que existe? A da rede conta como existente: perguntar a um servidor
/// desligado trava a janela (ao abrir, a lista diz se não deu).
pub fn pasta_ou_rede(p: &Path) -> bool {
    de_rede(p) || p.is_dir()
}

/// Fica num servidor? Responde sem ir à rede.
pub fn de_rede(p: &Path) -> bool {
    super::unidades::de(p).is_some_and(|m| m.rede())
}

/// Esta thread abaixo do normal: usa o que estiver livre sem engasgar a ilha nem o jogo.
pub fn prioridade_baixa() {
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 5);
    }
}

/// Para comparar caminhos: aqui maiúscula e minúscula são diferentes.
pub fn chave(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// O erro do sistema em português.
pub fn motivo(e: &Error) -> String {
    let t = match e.raw_os_error() {
        Some(libc::EACCES | libc::EPERM) => "sem permissão",
        Some(libc::ENOENT) => "não existe mais",
        Some(libc::EEXIST | libc::ENOTEMPTY) => "já existe um item com esse nome",
        Some(libc::ENOSPC) => "não há espaço no disco",
        Some(libc::EDQUOT) => "a cota de disco acabou",
        Some(libc::EROFS) => "o disco é só para leitura",
        Some(libc::EBUSY) => "está em uso",
        Some(libc::ENAMETOOLONG) => "o nome é comprido demais",
        Some(libc::EFBIG) => "o arquivo é grande demais para esse disco",
        Some(libc::ENOTDIR) => "não é uma pasta",
        Some(libc::EIO) => "erro ao ler ou gravar no disco",
        Some(libc::ELOOP) => "o link aponta para ele mesmo",
        Some(libc::EXDEV) => "fica em outra unidade",
        _ => return e.to_string(),
    };
    t.into()
}

/// Renomeia sem nunca passar por cima do que já existe (o `rename` comum substitui calado).
pub fn renomear(de: &Path, para: &Path) -> std::io::Result<()> {
    let c = |p: &Path| CString::new(p.as_os_str().as_bytes()).map_err(|_| Error::from(ErrorKind::InvalidInput));
    let (a, b) = (c(de)?, c(para)?);
    if unsafe { libc::renameat2(libc::AT_FDCWD, a.as_ptr(), libc::AT_FDCWD, b.as_ptr(), libc::RENAME_NOREPLACE) } == 0 {
        return Ok(());
    }
    let e = Error::last_os_error();
    match e.raw_os_error() {
        Some(libc::EEXIST) => {
            // só a caixa mudou num disco que não a distingue (FAT): é o mesmo arquivo
            let id = |p: &Path| p.symlink_metadata().map(|m| (m.dev(), m.ino())).ok();
            let nome = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
            if de != para && de.parent() == para.parent() && nome(de) == nome(para) && id(de) == id(para) {
                return std::fs::rename(de, para);
            }
            Err(e)
        }
        // shortcut: disco sem NOREPLACE (alguns FUSE e NFS) confere antes; sobra uma janela mínima
        Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP) if !existe(para) => std::fs::rename(de, para),
        Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP) if !para.starts_with(de) => Err(Error::from_raw_os_error(libc::EEXIST)),
        _ => Err(e),
    }
}

/// Pastas do usuário (user-dirs.dirs): (nome, pasta, ícone, ícone do tema).
fn pastas() -> Vec<(&'static str, PathBuf, char, &'static str)> {
    const L: [(&str, &str, char, &str); 6] = [
        ("DESKTOP", "Área de Trabalho", '\u{E7F4}', "user-desktop"),
        ("DOWNLOAD", "Downloads", '\u{E896}', "folder-download"),
        ("DOCUMENTS", "Documentos", '\u{E8A5}', "folder-documents"),
        ("PICTURES", "Imagens", '\u{EB9F}', "folder-pictures"),
        ("MUSIC", "Músicas", '\u{EC4F}', "folder-music"),
        ("VIDEOS", "Vídeos", '\u{E714}', "folder-videos"),
    ];
    L.iter().filter_map(|(chave, nome, g, ic)| Some((*nome, crate::linux::pastas::de(chave)?, *g, *ic))).collect()
}

pub fn downloads() -> Option<PathBuf> {
    pastas().into_iter().find(|p| p.3 == "folder-download").map(|p| p.1)
}

pub fn quick_access() -> Vec<(String, PathBuf, char)> {
    let mut v: Vec<_> = casa().map(|c| ("Pasta pessoal".to_string(), c, '\u{E80F}')).into_iter().collect();
    v.extend(pastas().into_iter().map(|(n, p, g, _)| (n.to_string(), p, g)));
    v
}

/// Ícone do tema para pastas conhecidas.
pub fn icone_de_pasta(p: &Path) -> &'static str {
    if casa().as_deref() == Some(p) {
        return "user-home";
    }
    if lixeira::e_raiz(p) {
        return "user-trash";
    }
    pastas().into_iter().find(|x| x.1 == p).map_or("folder", |x| x.3)
}

// ---------- o que só existe no Windows ----------

pub fn onedrive_roots() -> Vec<(String, PathBuf)> {
    Vec::new()
}

pub fn is_shell(_: &Path) -> bool {
    false
}

pub fn shell_name(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn shell_parent(p: &Path) -> Option<PathBuf> {
    p.parent().map(Path::to_path_buf)
}

// ---------- listar ----------

pub fn list(dir: &Path, _: &[PathBuf]) -> Result<Vec<Entry>, String> {
    if lixeira::e_raiz(dir) {
        // a Lixeira junta as de todas as unidades, com o nome que cada item tinha
        return Ok(lixeira::itens()
            .into_iter()
            .filter_map(|p| {
                let nome = lixeira::origem(&p).ok().and_then(|o| Some(o.file_name()?.to_string_lossy().into_owned()));
                let mut e = item(p)?;
                if let Some(n) = nome {
                    e.ext = extensao(&n, e.is_dir);
                    e.name = n;
                }
                Some(e)
            })
            .collect());
    }
    let rd = std::fs::read_dir(dir).map_err(|e| format!("Não foi possível abrir: {}", motivo(&e)))?;
    let mut v: Vec<Entry> = rd.flatten().filter_map(|d| item(d.path())).collect();
    if casa().as_deref() == Some(dir) {
        let proprias = pastas();
        for e in v.iter_mut().filter(|e| proprias.iter().any(|p| p.1 == e.path)) {
            e.attrs |= ATTR_PROPRIA;
        }
    }
    Ok(v)
}

fn extensao(nome: &str, dir: bool) -> String {
    if dir { String::new() } else { Path::new(nome).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() }
}

fn item(path: PathBuf) -> Option<Entry> {
    let l = path.symlink_metadata().ok()?;
    let link = l.is_symlink();
    // link: mostra o tamanho e o tipo do alvo; quebrado, os dele mesmo
    let m = if link { path.metadata().unwrap_or_else(|_| l.clone()) } else { l };
    let name = path.file_name()?.to_string_lossy().into_owned();
    let attrs = if name.starts_with('.') { ATTR_HIDDEN } else { 0 } | if link { ATTR_LINK } else { 0 };
    let modified = (m.mtime().saturating_mul(10_000_000) + m.mtime_nsec() / 100).saturating_add(116_444_736_000_000_000).max(0) as u64;
    Some(Entry { ext: extensao(&name, m.is_dir()), name, is_dir: m.is_dir(), size: if m.is_dir() { 0 } else { m.len() }, modified, attrs, cloud: Cloud::None, path })
}

// ---------- datas ----------

fn local(ft: u64) -> Option<libc::tm> {
    if ft == 0 {
        return None;
    }
    let secs = (ft / 10_000_000) as libc::time_t - 11_644_473_600;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    (!unsafe { libc::localtime_r(&secs, &mut tm) }.is_null()).then_some(tm)
}

pub fn local_ymd(ft: u64) -> Option<(i32, u32, u32)> {
    local(ft).map(|t| (t.tm_year + 1900, t.tm_mon as u32 + 1, t.tm_mday as u32))
}

pub fn date_text(ft: u64) -> String {
    local(ft).map(|t| format!("{:02}/{:02}/{:04} {:02}:{:02}", t.tm_mday, t.tm_mon + 1, t.tm_year + 1900, t.tm_hour, t.tm_min)).unwrap_or_default()
}

#[cfg(test)]
mod testes {
    use super::super::operacoes::testes::{ler, Temp};
    use super::*;

    #[test]
    fn lista_e_renomeia_sem_sobrescrever() {
        let t = Temp::nova("fs", false);
        let (a, b) = (t.com("a.TXT", "a"), t.com(".b", "b"));
        std::os::unix::fs::symlink("nada", t.0.join("quebrado")).unwrap();
        std::os::unix::fs::symlink("/", t.0.join("raiz")).unwrap();
        let mut v = list(&t.0, &[]).unwrap();
        v.sort_by(|x, y| x.name.cmp(&y.name));
        let r: Vec<_> = v.iter().map(|e| (e.name.as_str(), e.ext.as_str(), e.is_dir, e.hidden(), e.attrs & ATTR_LINK != 0)).collect();
        assert_eq!(r, [(".b", "", false, true, false), ("a.TXT", "txt", false, false, false), ("quebrado", "", false, false, true), ("raiz", "", true, false, true)]);
        assert!(renomear(&a, &b).is_err());
        // nem por cima de um link quebrado
        assert!(renomear(&a, &t.0.join("quebrado")).is_err());
        assert_eq!((ler(&a), ler(&b)), ("a".into(), "b".into()));
        renomear(&a, &t.0.join("c")).unwrap();
        assert_eq!(ler(t.0.join("c")), "a");
        // renomear em lote trocando os nomes entre si
        let (x, y) = (t.com("x", "1"), t.com("y", "2"));
        assert_eq!(super::super::batch::rename_pairs(&[(x.clone(), y.clone()), (y.clone(), x.clone())]).len(), 2);
        assert_eq!((ler(&x), ler(&y)), ("2".into(), "1".into()));
    }
}
