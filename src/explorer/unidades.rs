//! Unidades do Linux: o que está montado (/proc/self/mountinfo + statvfs) e, pelo
//! UDisks2, o que dá para montar, desmontar e ejetar.

use super::*;
use std::sync::Mutex;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

#[derive(Clone, Debug)]
pub struct Drive {
    /// Pasta onde está montada; se ainda não está, o dispositivo (/dev/sdb1).
    pub root: PathBuf,
    pub label: String,
    /// Espaço livre; se ainda não está montada, o tamanho dela.
    pub free: u64,
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Montagem {
    pub alvo: PathBuf,
    pub fonte: String,
    pub tipo: String,
}

impl Montagem {
    /// Num disco daqui (nem da rede, nem de mentira como /proc).
    pub fn local(&self) -> bool {
        self.fonte.starts_with("/dev/") || matches!(self.tipo.as_str(), "tmpfs" | "zfs" | "overlay" | "ramfs")
    }

    pub fn rede(&self) -> bool {
        matches!(self.tipo.as_str(), "nfs" | "nfs4" | "cifs" | "smb3" | "fuse.sshfs" | "fuse.rclone" | "9p" | "virtiofs")
    }
}

/// Desfaz os `\040` (espaço etc.) do mountinfo.
fn sem_octal(s: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let b = s.as_bytes();
    let (mut v, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let oct = (b[i] == b'\\').then(|| s.get(i + 1..i + 4)).flatten().and_then(|o| u8::from_str_radix(o, 8).ok());
        v.push(oct.unwrap_or(b[i]));
        i += if oct.is_some() { 4 } else { 1 };
    }
    std::ffi::OsString::from_vec(v).into()
}

fn ler_montagens(txt: &str) -> Vec<Montagem> {
    txt.lines()
        .filter_map(|l| {
            let (a, b) = l.split_once(" - ")?;
            let mut b = b.split(' ');
            Some(Montagem { alvo: sem_octal(a.split(' ').nth(4)?), tipo: b.next()?.into(), fonte: sem_octal(b.next()?).to_string_lossy().into_owned() })
        })
        .collect()
}

pub fn montagens() -> Vec<Montagem> {
    ler_montagens(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default())
}

/// A montagem onde `p` está.
pub fn de(p: &Path) -> Option<Montagem> {
    montagens().into_iter().filter(|m| p.starts_with(&m.alvo)).max_by_key(|m| m.alvo.as_os_str().len())
}

/// Montada pelo usuário (dá para desmontar).
pub fn removivel(p: &Path) -> bool {
    p.starts_with("/run/media") || p.starts_with("/media")
}

/// Uma unidade por disco: subvolumes do btrfs e a partição de boot não aparecem.
fn visiveis(todas: Vec<Montagem>) -> Vec<Montagem> {
    let mut v: Vec<Montagem> = Vec::new();
    for m in todas {
        let sistema = ["/boot", "/efi", "/var", "/snap", "/usr", "/nix"].iter().any(|s| m.alvo.starts_with(s));
        let disco = (m.fonte.starts_with("/dev/") || m.tipo == "zfs") && !m.fonte.starts_with("/dev/loop");
        // montada por cima de outra: vale a última
        v.retain(|x| x.alvo != m.alvo);
        if !sistema && (disco || m.rede()) && !v.iter().any(|x| x.fonte == m.fonte) {
            v.push(m);
        }
    }
    v
}

/// (dispositivo, objeto do UDisks2, nome, tamanho) do que está ligado e não montado.
static SOLTAS: Mutex<Vec<(PathBuf, String, String, u64)>> = Mutex::new(Vec::new());

pub fn unidades() -> Vec<Drive> {
    let mut v: Vec<Drive> = visiveis(montagens())
        .into_iter()
        .map(|m| {
            let label = match m.alvo.file_name() {
                Some(n) => n.to_string_lossy().into_owned(),
                None => "Sistema".into(),
            };
            // servidor fora do ar travaria a janela: na rede não pergunta o espaço
            let (total, free) = if m.rede() { (0, 0) } else { espaco(&m.alvo) };
            Drive { root: m.alvo, label, free, total }
        })
        .collect();
    v.extend(SOLTAS.lock().unwrap().iter().map(|(dev, _, nome, tam)| Drive { root: dev.clone(), label: nome.clone(), free: *tam, total: 0 }));
    v
}

pub fn espaco(p: &Path) -> (u64, u64) {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else { return (0, 0) };
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return (0, 0);
    }
    (s.f_blocks * s.f_frsize, s.f_bavail * s.f_frsize)
}

type Objetos = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;
const UDISKS: &str = "org.freedesktop.UDisks2";

fn texto(v: Option<&OwnedValue>) -> String {
    v.and_then(|v| <&str>::try_from(v).ok()).unwrap_or_default().to_string()
}

fn caminho(v: Option<&OwnedValue>) -> PathBuf {
    let b: Vec<u8> = v.and_then(|v| v.try_clone().ok()).and_then(|v| v.try_into().ok()).unwrap_or_default();
    PathBuf::from(String::from_utf8_lossy(&b).trim_end_matches('\0'))
}

fn objetos(conn: &Connection) -> zbus::Result<Objetos> {
    Proxy::new(conn, UDISKS, "/org/freedesktop/UDisks2", "org.freedesktop.DBus.ObjectManager")?.call("GetManagedObjects", &())
}

/// Procura, numa thread, partições ligadas e não montadas; avisa se a lista mudou.
pub fn procurar(avisa: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("unidades".into()).spawn(move || {
        // sem UDisks2 ficam só as montadas
        let Ok(objs) = Connection::system().and_then(|c| objetos(&c)) else { return };
        let montadas = montagens();
        let mut novas: Vec<_> = objs
            .iter()
            .filter_map(|(k, ifs)| {
                let (b, f) = (ifs.get("org.freedesktop.UDisks2.Block")?, ifs.get("org.freedesktop.UDisks2.Filesystem")?);
                let pontos: Vec<Vec<u8>> = f.get("MountPoints").and_then(|v| v.try_clone().ok()).and_then(|v| v.try_into().ok()).unwrap_or_default();
                let sim = |k: &str| b.get(k).and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
                let tam = b.get("Size").and_then(|v| u64::try_from(v).ok()).unwrap_or(0);
                // a de boot (pequena, do sistema) e as que o sistema manda esconder ficam fora
                if !pontos.is_empty() || sim("HintIgnore") || (sim("HintSystem") && tam < 2 << 30) {
                    return None;
                }
                let dev = caminho(b.get("PreferredDevice"));
                if montadas.iter().any(|m| Path::new(&m.fonte) == dev) {
                    return None;
                }
                let nome = Some(texto(b.get("IdLabel"))).filter(|n| !n.is_empty()).unwrap_or_else(|| "Disco".into());
                Some((dev, k.to_string(), nome, tam))
            })
            .collect();
        novas.sort();
        let mut g = SOLTAS.lock().unwrap();
        if *g != novas {
            *g = novas;
            drop(g);
            avisa();
        }
    });
}

/// `p` é uma unidade da lista que ainda não foi montada?
pub fn solta(p: &Path) -> Option<String> {
    SOLTAS.lock().unwrap().iter().find(|s| s.0 == p).map(|s| s.1.clone())
}

fn erro(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(n, _, _) if n.contains("NotAuthorized") => "sem autorização".into(),
        zbus::Error::MethodError(n, _, _) if n.contains("DeviceBusy") => "está em uso; feche o que estiver aberto nela".into(),
        zbus::Error::MethodError(_, Some(t), _) => t,
        e => e.to_string(),
    }
}

/// Bloqueia (pode pedir senha): chame numa thread. Devolve a pasta.
pub fn montar(objeto: &str) -> Result<PathBuf, String> {
    let conn = Connection::system().map_err(erro)?;
    let p = Proxy::new(&conn, UDISKS, objeto, "org.freedesktop.UDisks2.Filesystem").map_err(erro)?;
    p.call::<_, _, String>("Mount", &(HashMap::<&str, Value>::new(),)).map(PathBuf::from).map_err(erro)
}

/// Desmonta e, se for removível, ejeta. Bloqueia até tudo estar gravado.
pub fn desmontar(pasta: &Path) -> Result<(), String> {
    let fonte = montagens().into_iter().rfind(|m| m.alvo == pasta).ok_or("não está montada")?.fonte;
    let conn = Connection::system().map_err(erro)?;
    let objs = objetos(&conn).map_err(erro)?;
    let bloco = |ifs: &HashMap<String, HashMap<String, OwnedValue>>| ifs.get("org.freedesktop.UDisks2.Block").map(|b| (caminho(b.get("Device")), caminho(b.get("PreferredDevice")), b.get("Drive").and_then(|v| v.try_clone().ok()).and_then(|v| OwnedObjectPath::try_from(v).ok())));
    let (obj, drive) = objs.iter().find_map(|(k, ifs)| bloco(ifs).filter(|b| b.0 == Path::new(&fonte) || b.1 == Path::new(&fonte)).map(|b| (k.clone(), b.2))).ok_or("o UDisks2 não conhece esta unidade")?;
    let nada = (HashMap::<&str, Value>::new(),);
    Proxy::new(&conn, UDISKS, obj, "org.freedesktop.UDisks2.Filesystem").and_then(|p| p.call::<_, _, ()>("Unmount", &nada)).map_err(erro)?;
    if let Some(d) = drive.filter(|d| objs.get(d).and_then(|i| i.get("org.freedesktop.UDisks2.Drive")).and_then(|i| i.get("Ejectable")).and_then(|v| bool::try_from(v).ok()) == Some(true)) {
        // já está desmontada: não conseguir ejetar não é erro
        let _ = Proxy::new(&conn, UDISKS, d, "org.freedesktop.UDisks2.Drive").and_then(|p| p.call::<_, _, ()>("Eject", &nada));
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_mountinfo_e_esconde_o_que_nao_e_disco() {
        let t = "1 0 0:2 /@ / rw shared:1 - btrfs /dev/mapper/r rw\n2 1 0:2 /@home /home rw - btrfs /dev/mapper/r rw\n3 1 0:5 / /proc rw - proc proc rw\n4 1 8:1 / /boot rw - vfat /dev/sda1 rw\n5 1 8:17 / /run/media/x/Pen\\040Drive rw master:3 - exfat /dev/sdb1 rw\n6 1 0:9 / /nas rw - nfs4 srv:/a rw\n";
        let v = visiveis(ler_montagens(t));
        assert_eq!(v.iter().map(|m| m.alvo.to_str().unwrap()).collect::<Vec<_>>(), ["/", "/run/media/x/Pen Drive", "/nas"]);
        assert!(v[1].local() && !v[2].local() && removivel(&v[1].alvo));
        assert!(!de(Path::new("/proc/self")).unwrap().local() && de(Path::new("/")).is_some());
        assert!(espaco(Path::new("/")).0 > 0);
    }
}
