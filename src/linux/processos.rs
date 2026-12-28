//! Parte do lançador que depende do Linux: programas, recentes, processos e portas.
//! Filho de `launcher_sys.rs`.

use super::{PortUse, Proc};
use crate::launcher::{Entry, Item, Kind};
use crate::linux::programas;
use std::collections::HashMap;

/// O alvo de um programa no lançador: `app:org.kde.dolphin`.
pub const APP: &str = "app:";

pub fn apps() -> Vec<Entry> {
    programas::todos().iter().filter(|p| !p.oculto).map(|p| Entry::new(p.nome.clone(), format!("{APP}{}", p.id), false)).collect()
}

pub fn programa(target: &str) -> Option<programas::Programa> {
    let id = target.strip_prefix(APP)?;
    programas::todos().iter().find(|p| p.id == id).cloned()
}

pub fn open(target: &str) {
    if let Some(p) = programa(target) {
        if let Err(e) = programas::abrir(&p, &[]) {
            crate::log(&format!("abrir {}: {e}", p.nome));
        }
        return;
    }
    crate::platform::open(target);
}

/// Põe no desenho o ícone do tema para um programa, arquivo ou pasta (imagens: a própria foto).
pub fn poe_icone(r: &mut crate::render::Renderer, key: &str, target: &str, px: u32) {
    let p = std::path::Path::new(target);
    let foto = |e: &str| ["png", "jpg", "jpeg", "webp", "gif", "bmp"].iter().any(|x| e.eq_ignore_ascii_case(x));
    if p.extension().is_some_and(|e| foto(&e.to_string_lossy())) && r.add_arquivo(key, p).is_some() {
        return;
    }
    let arq = match programa(target) {
        Some(p) => programas::icone(&p.icone, px).or_else(|| programas::icone("application-x-executable", px)),
        None => programas::icone_de_arquivo(p, p.is_dir(), px),
    };
    if !arq.is_some_and(|a| r.add_icone(key, &a, px)) {
        r.add_marker(key); // não procura de novo a cada quadro
    }
}

/// Mostra o arquivo selecionado no gerenciador de arquivos; sem um, abre a pasta.
pub fn reveal(path: &str) {
    let p = std::path::PathBuf::from(path);
    let _ = std::thread::Builder::new().name("mostrar".into()).spawn(move || {
        let r = zbus::blocking::Connection::session().and_then(|c| {
            c.call_method(Some("org.freedesktop.FileManager1"), "/org/freedesktop/FileManager1", Some("org.freedesktop.FileManager1"), "ShowItems", &(vec![crate::linux::janelas::uri(&p)], ""))
        });
        if r.is_err() {
            if let Some(d) = p.parent() {
                crate::platform::open(&d.to_string_lossy());
            }
        }
    });
}

/// Arquivos abertos há pouco em qualquer programa (`recently-used.xbel`), mais novo primeiro.
pub fn recent_files(n: usize) -> Vec<Item> {
    let dados = std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| crate::linux::pastas::casa().join(".local/share"));
    recentes(&std::fs::read_to_string(dados.join("recently-used.xbel")).unwrap_or_default())
        .into_iter()
        .filter(|p| p.file_name().is_some() && p.exists())
        .take(n)
        .map(|p| Item { kind: if p.is_dir() { Kind::Folder } else { Kind::File }, title: p.file_name().unwrap_or_default().to_string_lossy().into(), sub: "Recente".into(), target: p.display().to_string() })
        .collect()
}

fn recentes(xml: &str) -> Vec<std::path::PathBuf> {
    let campo = |l: &str, k: &str| -> Option<String> {
        let i = l.find(&format!("{k}=\""))? + k.len() + 2;
        Some(l[i..i + l[i..].find('"')?].replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\""))
    };
    let mut v: Vec<(String, std::path::PathBuf)> = xml
        .split("<bookmark ")
        .skip(1)
        .filter_map(|b| {
            let l = &b[..b.find('>')?];
            // as datas são ISO 8601 em UTC: a ordem do texto é a ordem do tempo
            Some((campo(l, "visited").or_else(|| campo(l, "modified"))?, crate::linux::janelas::caminho_de(&campo(l, "href")?)?))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|(_, p)| p).collect()
}

/// (nome, dono) de um processo.
fn dono_e_nome(pid: u32) -> Option<(String, u32)> {
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata(format!("/proc/{pid}")).ok()?.uid();
    let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?.trim().to_string();
    Some((comm, uid))
}

/// Derrubar um destes acaba com a sessão.
fn da_sessao(nome: &str) -> bool {
    const S: &[&str] = &["systemd", "(sd-pam)", "kwin_wayland", "kwin_wayland_wr", "plasmashell", "startplasma-way", "ksmserver", "kded6", "kglobalacceld", "dbus-daemon", "dbus-broker", "dbus-broker-lau", "Xwayland", "pipewire", "pipewire-pulse", "wireplumber", "polkit-kde-auth", "sddm-helper", "login", "xdg-desktop-por"];
    S.contains(&nome)
}

/// Processos do usuário, sem os da sessão e sem a Ilhota.
pub fn processes() -> Vec<Proc> {
    let eu = unsafe { libc::getuid() };
    let pagina = unsafe { libc::sysconf(libc::_SC_PAGESIZE) } as u64;
    let mut out = Vec::new();
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
        let Some((name, uid)) = dono_e_nome(pid) else { continue };
        if uid != eu || pid == std::process::id() || da_sessao(&name) {
            continue;
        }
        let res = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok().and_then(|s| s.split(' ').nth(1)?.parse::<u64>().ok()).unwrap_or(0);
        out.push(Proc { pid, name, ram_mb: res * pagina / 1_048_576 });
    }
    out
}

/// Pede para o processo fechar; se em 2 s não fechou, encerra à força.
pub fn kill(pid: u32, name: &str) -> Result<(), String> {
    if !processes().iter().any(|p| p.pid == pid && p.name == name) {
        return Err("Esse processo já fechou".into());
    }
    // pidfd: mesmo que o número seja reaproveitado, o sinal só vai para este processo
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
    if fd < 0 {
        return Err("Esse processo já fechou".into());
    }
    let sinal = move |s: i32| unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd, s, 0, 0) } == 0;
    let ok = dono_e_nome(pid).is_some_and(|(n, _)| n == name) && sinal(libc::SIGTERM);
    if !ok {
        unsafe { libc::close(fd) };
        return Err("O sistema não deixou".into());
    }
    std::thread::spawn(move || {
        let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut p, 1, 2000) } == 0 {
            sinal(libc::SIGKILL);
        }
        unsafe { libc::close(fd) };
    });
    Ok(())
}

/// Uma linha de /proc/net/tcp: (local, porta, remoto, porta, estado, inode).
type Linha = (std::net::IpAddr, u16, std::net::IpAddr, u16, u8, u64);

fn tcp(txt: &str) -> Vec<Linha> {
    fn ponta(s: &str) -> Option<(std::net::IpAddr, u16)> {
        let (ip, porta) = s.split_once(':')?;
        // cada grupo de 4 bytes vem na ordem da máquina
        let g: Option<Vec<u8>> = (0..ip.len() / 8).map(|i| u32::from_str_radix(ip.get(i * 8..i * 8 + 8)?, 16).ok().map(u32::to_ne_bytes)).collect::<Option<Vec<_>>>().map(|v| v.concat());
        let g = g?;
        let ip = match <[u8; 4]>::try_from(&g[..]) {
            Ok(v4) => std::net::IpAddr::from(v4),
            _ => std::net::IpAddr::from(<[u8; 16]>::try_from(&g[..]).ok()?),
        };
        Some((ip.to_canonical(), u16::from_str_radix(porta, 16).ok()?))
    }
    txt.lines()
        .skip(1)
        .filter_map(|l| {
            let c: Vec<&str> = l.split_whitespace().collect();
            let ((a, b), (x, y)) = (ponta(c.get(1)?)?, ponta(c.get(2)?)?);
            Some((a, b, x, y, u8::from_str_radix(c.get(3)?, 16).ok()?, c.get(9)?.parse().ok()?))
        })
        .collect()
}

fn conexoes() -> Vec<Linha> {
    ["/proc/net/tcp", "/proc/net/tcp6"].iter().flat_map(|f| tcp(&std::fs::read_to_string(f).unwrap_or_default())).collect()
}

/// inode do socket → pid, só dos processos que dá para ler (os do usuário).
fn sockets(so: Option<u32>) -> HashMap<u64, u32> {
    let mut m = HashMap::new();
    let pids: Vec<u32> = match so {
        Some(p) => vec![p],
        None => std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_string_lossy().parse().ok()).collect(),
    };
    for pid in pids {
        for f in std::fs::read_dir(format!("/proc/{pid}/fd")).into_iter().flatten().flatten() {
            let Ok(l) = std::fs::read_link(f.path()) else { continue };
            if let Some(i) = l.to_string_lossy().strip_prefix("socket:[").and_then(|s| s.trim_end_matches(']').parse().ok()) {
                m.insert(i, pid);
            }
        }
    }
    m
}

/// Quem escuta ou está conectado na porta TCP.
pub fn port_users(port: u16) -> Vec<PortUse> {
    let l: Vec<Linha> = conexoes().into_iter().filter(|c| c.1 == port && (c.4 == 1 || c.4 == 10)).collect();
    if l.is_empty() {
        return Vec::new();
    }
    let donos = sockets(None);
    l.into_iter()
        .filter_map(|(ip, p, rip, rp, e, ino)| {
            let local = std::net::SocketAddr::new(ip, p);
            Some(PortUse { pid: *donos.get(&ino)?, listen: e == 10, addr: if e == 10 { local.to_string() } else { format!("{local} → {}", std::net::SocketAddr::new(rip, rp)) } })
        })
        .collect()
}

/// IPs (v4) a que o processo está conectado agora (o ping do jogo).
pub fn conectado_a(pid: u32) -> Vec<std::net::Ipv4Addr> {
    let donos = sockets(Some(pid));
    conexoes().into_iter().filter(|c| c.4 == 1 && donos.contains_key(&c.5)).filter_map(|c| match c.2 { std::net::IpAddr::V4(v) => Some(v), _ => None }).collect()
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_a_tabela_tcp_e_os_recentes() {
        let t = "cab\n   0: 0100007F:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1 0\n";
        let l = tcp(t);
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].0.to_string(), l[0].1, l[0].4, l[0].5), ("127.0.0.1".into(), 3000, 10, 4242));
        let x = r#"<xbel><bookmark href="file:///a%20b.txt" added="1" modified="2026-01-01T00:00:00Z" visited="2026-01-01T00:00:00Z"><x/></bookmark><bookmark href="file:///c&amp;d" visited="2026-02-01T00:00:00Z"></bookmark></xbel>"#;
        assert_eq!(recentes(x), [std::path::PathBuf::from("/c&d"), "/a b.txt".into()]);
    }

    #[test]
    fn mata_so_o_processo_certo() {
        let mut f = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        assert!(kill(f.id(), "outro").is_err());
        assert!(kill(f.id(), "sleep").is_ok());
        assert!(!f.wait().unwrap().success());
    }
}
