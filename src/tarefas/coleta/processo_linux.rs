//! Um processo por vez: a ficha do painel lateral (só consulta) e as ações. Todo sinal
//! vai pelo pidfd, depois de conferir a hora de criação: um PID reaproveitado não é atingido.

use super::{interpretar_stat, ler_curto, texto, tiques, unidade};
use crate::tarefas::tipos::{Alvo, Detalhes, Proc, KERNEL};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

/// Prioridades, da maior para a menor: `nice` + 20 e o nome.
pub const PRIORIDADES: [(u32, &str); 6] = [(10, "Alta"), (15, "Acima do normal"), (20, "Normal"), (25, "Abaixo do normal"), (30, "Baixa"), (39, "Mínima")];
/// Não existe aqui.
pub const TEMPO_REAL: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acao {
    Suspender,
    Retomar,
    Prioridade(u32),
    /// SIGKILL: fecha sem dar chance de salvar.
    Forcar,
}

/// O maior `nice` livre para quem não é administrador: aumentar a prioridade só até o limite dele.
pub fn pode_prioridade(atual: Option<u32>, nova: u32) -> bool {
    let mut l = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
    let ok = unsafe { libc::geteuid() == 0 || libc::getrlimit(libc::RLIMIT_NICE, &mut l) != 0 };
    // o limite é 20 - nice; em `nice` + 20, 40 - limite
    ok || atual.is_none_or(|a| nova >= a) || nova as u64 >= 40u64.saturating_sub(l.rlim_cur)
}

/// O processo da amostra, preso pelo pidfd. `Err(ESRCH)` = já fechou (ou o PID é de outro).
fn prender(pid: u32, criado: i64) -> Result<OwnedFd, i32> {
    let erro = || std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if fd < 0 {
        return Err(erro());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    // conferido depois de abrir: daqui em diante o pidfd não muda de dono
    if criacao(pid) == Some(criado) { Ok(fd) } else { Err(libc::ESRCH) }
}

fn criacao(pid: u32) -> Option<i64> {
    let mut b = [0u8; 2048];
    interpretar_stat(ler_curto(&format!("/proc/{pid}/stat"), &mut b)?).map(|s| s.criado)
}

fn sinal(fd: &OwnedFd, s: i32) -> Result<(), i32> {
    let r = unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), s, std::ptr::null::<u8>(), 0) };
    if r == 0 { Ok(()) } else { Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)) }
}

fn motivo(exe: &str, erro: i32) -> String {
    match erro {
        libc::ESRCH => format!("{exe}: já fechou"),
        libc::EPERM | libc::EACCES => format!("{exe}: é de outro usuário ou precisa de administrador"),
        e => format!("{exe}: {}", std::io::Error::from_raw_os_error(e)),
    }
}

/// Pede para fecharem (SIGTERM) e espera um pouco. Devolve o aviso do que não fechou.
pub fn encerrar(alvos: &[Alvo]) -> Option<String> {
    let mut falha = None;
    let mut esperando = Vec::new();
    for (pid, exe, criado) in alvos {
        match prender(*pid, *criado).and_then(|fd| {
            sinal(&fd, libc::SIGTERM)?;
            // suspenso só recebe o pedido quando volta a rodar
            let _ = sinal(&fd, libc::SIGCONT);
            Ok(fd)
        }) {
            Ok(fd) => esperando.push((fd, exe)),
            // num grupo, os filhos fecham junto com o pai
            Err(libc::ESRCH) if alvos.len() > 1 => {}
            Err(e) => falha = falha.or_else(|| Some(motivo(exe, e))),
        }
    }
    let fim = std::time::Instant::now() + std::time::Duration::from_secs(3);
    for (fd, exe) in esperando {
        let mut p = libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let falta = fim.saturating_duration_since(std::time::Instant::now()).as_millis() as i32;
        // o pidfd fica legível quando o processo acaba
        if unsafe { libc::poll(&mut p, 1, falta) } == 0 {
            falha = falha.or_else(|| Some(format!("{exe} ainda não fechou: pode estar salvando. Se travou, use Forçar encerramento")));
        }
    }
    falha
}

/// Aplica a ação a todos; devolve o aviso do primeiro que recusou.
pub fn agir(alvos: &[Alvo], acao: Acao) -> Option<String> {
    let mut falha = None;
    for (pid, exe, criado) in alvos {
        let r = prender(*pid, *criado).and_then(|fd| match acao {
            Acao::Suspender => sinal(&fd, libc::SIGSTOP),
            Acao::Retomar => sinal(&fd, libc::SIGCONT),
            Acao::Forcar => sinal(&fd, libc::SIGKILL),
            Acao::Prioridade(p) => priorizar(*pid, p as i32 - 20),
        });
        match r {
            Err(libc::ESRCH) if alvos.len() > 1 => {}
            Err(e) => falha = falha.or_else(|| Some(motivo(exe, e))),
            Ok(()) => {}
        }
    }
    falha
}

/// No Linux o `nice` é de cada thread: muda todas.
fn priorizar(pid: u32, nice: i32) -> Result<(), i32> {
    let mut r = Err(libc::ESRCH);
    for t in std::fs::read_dir(format!("/proc/{pid}/task")).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok()) {
        if unsafe { libc::setpriority(libc::PRIO_PROCESS, t, nice) } == 0 {
            r = r.or(Ok(()));
        } else {
            match std::io::Error::last_os_error().raw_os_error().unwrap_or(0) {
                libc::ESRCH => {} // a thread acabou no meio
                e => return Err(e),
            }
        }
    }
    r
}

/// O que o aplicativo diz de si (`GenericName` ou `Comment` do .desktop).
pub fn empresa(p: &Proc) -> String {
    if p.app.is_empty() || p.app == KERNEL {
        return String::new();
    }
    crate::linux::programas::da_janela(&p.app).map(|p| p.descricao).unwrap_or_default()
}

/// Tiques desde a partida → ("dd/mm/aaaa hh:mm:ss" local, segundos até agora).
fn inicio(criado: i64) -> (String, u64) {
    let ligado = texto("/proc/uptime").and_then(|t| t.split(' ').next()?.parse::<f64>().ok()).unwrap_or(0.0);
    let ha = (ligado - criado as f64 / tiques() as f64).max(0.0);
    let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let t = (agora - ha).round() as libc::time_t;
    let mut l: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut l) };
    (format!("{:02}/{:02}/{} {:02}:{:02}:{:02}", l.tm_mday, l.tm_mon + 1, l.tm_year + 1900, l.tm_hour, l.tm_min, l.tm_sec), ha as u64)
}

/// O que muda enquanto o processo roda: tempo, prioridades e a memória proporcional.
pub fn atualizar(d: &mut Detalhes, pid: u32) {
    let antes = d.rodando_s / 10;
    let (quando, ha) = inicio(d.criado);
    if d.inicio.is_empty() {
        d.inicio = quando;
    }
    d.rodando_s = ha;
    let mut b = [0u8; 2048];
    d.prioridade = ler_curto(&format!("/proc/{pid}/stat"), &mut b).and_then(interpretar_stat).map(|s| {
        // a mais próxima das que têm nome
        let v = (s.nice + 20) as u32;
        PRIORIDADES.iter().min_by_key(|p| p.0.abs_diff(v)).map_or(20, |p| p.0)
    });
    // IOPRIO_WHO_PROCESS = 1; classe nos 3 bits de cima: 1 tempo real, 2 normal (0..7), 3 ocioso
    let io = unsafe { libc::syscall(libc::SYS_ioprio_get, 1, pid as libc::pid_t) };
    d.prio_es = (io >= 0).then(|| match (io >> 13, io & 7) {
        (1, _) => 4,
        (3, _) => 0,
        (2, 0..=3) => 3,
        (2, 5..=7) => 1,
        _ => 2,
    });
    // percorre a memória toda do processo: em thread e só de 10 em 10 s
    if d.pss.load(Ordering::Relaxed) == 0 || antes != ha / 10 {
        let pss: Arc<AtomicU64> = d.pss.clone();
        let _ = std::thread::Builder::new().name("pss".into()).spawn(move || {
            let kb = texto(format!("/proc/{pid}/smaps_rollup")).and_then(|t| t.lines().find_map(|l| l.strip_prefix("Pss:")).and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok()));
            // u64::MAX = sem permissão: não tenta a cada amostra
            pss.store(kb.map_or(u64::MAX, |k| k * 1024), Ordering::Relaxed);
        });
    }
}

fn usuario(pid: u32) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata(format!("/proc/{pid}")).ok()?.uid().to_string();
    let contas = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let nome = contas.lines().find_map(|l| {
        let mut c = l.split(':');
        let nome = c.next()?;
        (c.nth(1)? == uid).then(|| nome.to_string())
    });
    Some(nome.unwrap_or(uid))
}

/// Pelo cabeçalho ELF do programa.
fn arquitetura(pid: u32) -> Option<&'static str> {
    let mut b = [0u8; 20];
    let b = ler_curto(&format!("/proc/{pid}/exe"), &mut b).filter(|b| b.len() == 20 && b.starts_with(b"\x7fELF"))?;
    match u16::from_le_bytes([b[18], b[19]]) {
        0x3E => Some("64 bits (x64)"),
        0xB7 => Some("64 bits (ARM64)"),
        0x03 => Some("32 bits (x86)"),
        _ => None,
    }
}

/// Só consulta; `criado` vem da amostra.
pub fn detalhes(pid: u32, criado: i64) -> Detalhes {
    let mut d = Detalhes { criado, ..Default::default() };
    atualizar(&mut d, pid);
    d.usuario = usuario(pid).unwrap_or_default();
    d.arquitetura = arquitetura(pid);
    d.unidade = unidade(&std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default()).replace("\\x2d", "-");
    let b = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    d.linha = String::from_utf8_lossy(&b).trim_end_matches('\0').replace('\0', " ");
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command};

    fn dormir() -> (Child, Alvo) {
        let f = Command::new("sleep").arg("60").spawn().unwrap();
        // o exec pode demorar um instante; a hora de criação não muda
        let pid = f.id();
        (f, (pid, "sleep".into(), criacao(pid).unwrap()))
    }

    fn estado(pid: u32) -> u8 {
        let mut b = [0u8; 2048];
        interpretar_stat(ler_curto(&format!("/proc/{pid}/stat"), &mut b).unwrap()).unwrap().estado
    }

    /// O sinal é entregue logo, mas não na hora.
    fn vira(pid: u32, e: u8) -> bool {
        (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            estado(pid) == e
        })
    }

    /// Tudo contra um `sleep` que o próprio teste abriu.
    #[test]
    fn sinais_e_prioridade_num_processo_do_teste() {
        let (mut f, alvo) = dormir();
        let pid = alvo.0;
        // outra hora de criação (PID reaproveitado): nada acontece
        let outro = (pid, alvo.1.clone(), alvo.2 + 1);
        assert!(encerrar(std::slice::from_ref(&outro)).is_some_and(|e| e.contains("já fechou")));
        assert!(agir(&[outro], Acao::Forcar).is_some());
        assert!(f.try_wait().unwrap().is_none());

        let um = [alvo];
        assert_eq!(agir(&um, Acao::Suspender), None);
        assert!(vira(pid, b'T'));
        assert_eq!(agir(&um, Acao::Retomar), None);
        assert!(vira(pid, b'S'));
        assert_eq!(agir(&um, Acao::Prioridade(30)), None);
        let d = detalhes(pid, um[0].2);
        assert_eq!(d.prioridade, Some(30));
        assert!(d.linha.ends_with("60") && !d.usuario.is_empty() && d.arquitetura.is_some() && d.rodando_s < 60, "{d:?}");

        // suspenso também fecha com o pedido normal
        assert_eq!(agir(&um, Acao::Suspender), None);
        assert_eq!(encerrar(&um), None);
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(f.wait().unwrap().signal(), Some(libc::SIGTERM));

        let (mut f, alvo) = dormir();
        assert_eq!(agir(&[alvo], Acao::Forcar), None);
        assert_eq!(f.wait().unwrap().signal(), Some(libc::SIGKILL));
    }
}
