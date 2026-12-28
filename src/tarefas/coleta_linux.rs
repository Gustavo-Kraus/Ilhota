//! Coleta no Linux: /proc e /sys, numa thread que só vive com a janela aberta. Nenhum
//! programa é chamado; o que se lê toda vez fica com o arquivo aberto e o mesmo buffer.

use super::janela::{CHAVE, WM_AMOSTRA};
use crate::linux::{janelas, programas};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[path = "coleta/aparelhos_linux.rs"]
mod aparelhos;
#[path = "coleta/gpu_linux.rs"]
mod gpu;
#[path = "coleta/processo_linux.rs"]
mod processo;

pub use super::tipos::*;
pub use processo::{agir, atualizar, detalhes, empresa, encerrar, pode_prioridade, Acao, PRIORIDADES, TEMPO_REAL};

/// Arquivo do /proc ou /sys lido toda vez: fica aberto e é relido do começo.
struct Fixo(Option<File>);

impl Fixo {
    fn novo(p: impl AsRef<Path>) -> Fixo {
        Fixo(File::open(p).ok())
    }

    fn ler<'a>(&self, buf: &'a mut Vec<u8>) -> &'a str {
        buf.clear();
        if let Some(f) = &self.0 {
            let mut n = 0;
            loop {
                buf.resize(n + 8192, 0);
                match f.read_at(&mut buf[n..], n as u64) {
                    Ok(k @ 1..) => n += k,
                    _ => break,
                }
            }
            buf.truncate(n);
        }
        std::str::from_utf8(buf).unwrap_or("")
    }

    fn numero(&self, buf: &mut Vec<u8>) -> Option<u64> {
        self.ler(buf).trim().parse().ok()
    }
}

/// Lê um arquivo pequeno do /proc de uma vez só (sem as chamadas a mais do `read_to_end`).
fn ler_curto<'a>(p: &str, buf: &'a mut [u8]) -> Option<&'a [u8]> {
    let n = File::open(p).ok()?.read(buf).ok()?;
    Some(&buf[..n])
}

/// Arquivos de um processo lidos toda vez, que ficam abertos: abrir custa mais que ler. O de
/// um processo que acabou só devolve erro, mesmo com o PID reaproveitado.
#[derive(Default)]
struct Abertos([Option<File>; 3]);

const STAT: usize = 0;
const STATM: usize = 1;
const IO: usize = 2;

impl Abertos {
    fn ler<'a>(&mut self, pid: u32, qual: usize, guardar: bool, buf: &'a mut [u8]) -> Option<&'a [u8]> {
        if let Some(f) = &self.0[qual] {
            if let Ok(n @ 1..) = f.read_at(buf, 0) {
                return Some(&buf[..n]);
            }
        }
        let mut f = File::open(format!("/proc/{pid}/{}", ["stat", "statm", "io"][qual])).ok()?;
        let n = f.read(buf).ok()?;
        self.0[qual] = guardar.then_some(f);
        Some(&buf[..n])
    }
}

fn texto(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Tiques do relógio por segundo (os tempos do /proc/[pid]/stat).
fn tiques() -> u64 {
    (unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).max(1) as u64
}

/// O que interessa do `/proc/[pid]/stat`.
#[derive(Debug, PartialEq)]
struct Stat<'a> {
    comm: &'a [u8],
    estado: u8,
    pai: u32,
    kernel: bool,
    /// Tiques de CPU (usuário + kernel).
    tempo: u64,
    nice: i64,
    threads: u32,
    /// Tiques desde a partida do sistema.
    criado: i64,
}

fn interpretar_stat(b: &[u8]) -> Option<Stat<'_>> {
    // o nome pode ter espaço e parêntese: vale o último ')'
    let (a, z) = (b.iter().position(|c| *c == b'(')?, b.iter().rposition(|c| *c == b')')?);
    let mut it = std::str::from_utf8(b.get(z + 2..)?).ok()?.split_ascii_whitespace();
    let estado = it.next()?.as_bytes()[0];
    let mut n = |pula: usize| it.nth(pula).and_then(|v| v.parse::<i64>().ok());
    let pai = n(0)? as u32;
    // PF_KTHREAD
    let kernel = n(4)? & 0x0020_0000 != 0;
    let tempo = (n(4)? + n(0)?) as u64;
    let nice = n(3)?;
    let threads = n(0)? as u32;
    let criado = n(1)?;
    Some(Stat { comm: b.get(a + 1..z)?, estado, pai, kernel, tempo, nice, threads, criado })
}

/// Id do aplicativo numa unidade do systemd: `app-<lançador>-<id>-<número>.scope`,
/// `app-<id>@autostart.service`. Devolve os nomes a tentar.
fn ids_do_app(unidade: &str) -> Vec<String> {
    let Some(r) = unidade.strip_prefix("app-") else { return Vec::new() };
    let r = if let Some(s) = r.strip_suffix(".scope") {
        s.rsplit_once('-').filter(|(_, n)| n.bytes().all(|c| c.is_ascii_alphanumeric())).map_or(s, |(a, _)| a)
    } else if let Some(s) = r.strip_suffix(".service") {
        s.split('@').next().unwrap_or(s)
    } else {
        return Vec::new();
    };
    let limpo = |s: &str| s.replace("\\x2d", "-");
    let mut v = vec![limpo(r)];
    v.extend(r.split_once('-').map(|(_, id)| limpo(id)));
    v
}

/// Unidade do systemd em que o processo está (a de um app ganha das internas dele).
fn unidade(cgroup: &str) -> &str {
    let c = cgroup.lines().find_map(|l| l.strip_prefix("0::")).unwrap_or("");
    let mut partes = c.split('/').filter(|p| p.ends_with(".scope") || p.ends_with(".service"));
    let ultima = partes.clone().next_back().unwrap_or("");
    partes.find(|p| p.starts_with("app-")).unwrap_or(ultima)
}

/// O que se sabe de um processo entre uma amostra e outra.
#[derive(Default)]
struct Visto {
    criado: i64,
    comm: Vec<u8>,
    exe: String,
    titulo: String,
    caminho: String,
    app: String,
    app_nome: String,
    abertos: Abertos,
    /// Aplicativo com lugar no menu do sistema: vai em "Aplicativos".
    visivel: bool,
    /// É o programa que o .desktop abre, não um ajudante dele.
    principal: bool,
    /// Deixa ler a E/S (é do mesmo usuário).
    meu: bool,
    tempo: u64,
    lidos: u64,
    gravados: u64,
    /// Amostras em que apareceu.
    n: u32,
    volta: u64,
}

/// O `Exec` do .desktop roda este programa?
fn abre(exec: &str, exe: &str) -> bool {
    exec.split_whitespace().next().is_some_and(|e| e.trim_matches('"').rsplit('/').next() == Some(exe))
}

const INTERPRETES: [&str; 8] = ["python", "perl", "ruby", "node", "bash", "sh", "java", "electron"];

impl Visto {
    /// Nome, caminho e aplicativo: uma vez por processo (e se ele trocar de programa).
    fn identificar(&mut self, pid: u32, kernel: bool) {
        let comm = String::from_utf8_lossy(&self.comm).into_owned();
        (self.caminho, self.app, self.visivel, self.principal) = Default::default();
        if kernel {
            self.titulo = if pid == 2 { "Kernel do Linux".into() } else { comm.clone() };
            (self.exe, self.app, self.meu) = (comm, KERNEL.into(), false);
            return;
        }
        let linha = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        let mut args = linha.split(|c| *c == 0).map(String::from_utf8_lossy);
        let zero = args.next().unwrap_or_default().into_owned();
        let base = |s: &str| s.rsplit('/').next().unwrap_or(s).to_string();
        match std::fs::read_link(format!("/proc/{pid}/exe")) {
            Ok(c) => {
                let c = c.to_string_lossy();
                self.caminho = c.strip_suffix(" (deleted)").unwrap_or(&c).to_string();
                (self.exe, self.meu) = (base(&self.caminho), true);
            }
            // de outro usuário: sobra o que ele diz de si
            Err(_) => {
                self.exe = if zero.starts_with('/') { base(zero.split(' ').next().unwrap_or(&zero)) } else { comm.clone() };
                self.meu = false;
            }
        }
        self.titulo = self.exe.clone();
        if INTERPRETES.iter().any(|i| self.exe.starts_with(i)) {
            // script: o nome dele diz mais que o do interpretador
            if !self.exe.starts_with(comm.as_str()) {
                self.titulo = comm;
            } else if let Some(s) = args.next().filter(|a| !a.is_empty() && !a.starts_with('-')) {
                self.titulo = base(&s);
            }
        }
        let cg = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default();
        // aberto de dentro de outro (terminal, editor), herda a unidade dele: o nome do programa ganha
        let proprio = Some(&self.exe).filter(|e| self.meu && !INTERPRETES.iter().any(|i| e.starts_with(i))).and_then(|e| programas::da_janela(e)).filter(|p| abre(&p.exec, &self.exe));
        if let Some(p) = proprio.or_else(|| ids_do_app(unidade(&cg)).iter().find_map(|i| programas::da_janela(i))) {
            self.principal = abre(&p.exec, &self.exe);
            (self.app, self.app_nome, self.visivel) = (p.id, p.nome, !p.oculto);
        }
    }
}

/// CPU: (ocioso, total, kernel) em tiques; a primeira linha é a soma.
fn tempos_cpu(stat: &str) -> Vec<(u64, u64, u64)> {
    stat.lines()
        .take_while(|l| l.starts_with("cpu"))
        .map(|l| {
            let mut v = [0u64; 8];
            for (o, t) in v.iter_mut().zip(l.split_ascii_whitespace().skip(1)) {
                *o = t.parse().unwrap_or(0);
            }
            (v[3] + v[4], v.iter().sum(), v[2] + v[5] + v[6])
        })
        .collect()
}

fn uso(a: &(u64, u64, u64), b: &(u64, u64, u64)) -> f32 {
    let dt = a.1.saturating_sub(b.1);
    if dt == 0 { 0.0 } else { (1.0 - a.0.saturating_sub(b.0) as f32 / dt as f32).clamp(0.0, 1.0) }
}

/// Campos do /proc/meminfo, em bytes.
struct Mem<'a>(&'a str);

impl Mem<'_> {
    fn b(&self, nome: &str) -> u64 {
        self.0.lines().find_map(|l| l.strip_prefix(nome)?.strip_prefix(':')).and_then(|v| v.split_ascii_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) * 1024
    }
}

/// Estado entre uma amostra e outra.
struct Coletor {
    vistos: HashMap<u32, Visto>,
    volta: u64,
    quando: Option<Instant>,
    cpu_antes: Vec<(u64, u64, u64)>,
    stat: Fixo,
    meminfo: Fixo,
    arquivos: Fixo,
    ligado: Fixo,
    buf: Vec<u8>,
    aparelhos: aparelhos::Amostrador,
    gpus: gpu::Amostrador,
    ficha: Arc<Ficha>,
    cpu_nome: String,
    /// Chaves de ícone já entregues (ou que não têm).
    com_icone: HashSet<String>,
    tique: u64,
    pagina: u64,
    /// Até quantos processos ficam com os arquivos abertos.
    guardar: usize,
}

impl Coletor {
    fn novo() -> Coletor {
        let (ficha, cpu_nome) = aparelhos::ficha();
        Coletor {
            vistos: HashMap::new(),
            volta: 0,
            quando: None,
            cpu_antes: Vec::new(),
            stat: Fixo::novo("/proc/stat"),
            meminfo: Fixo::novo("/proc/meminfo"),
            arquivos: Fixo::novo("/proc/sys/fs/file-nr"),
            ligado: Fixo::novo("/proc/uptime"),
            buf: Vec::new(),
            aparelhos: aparelhos::Amostrador::novo(),
            gpus: gpu::Amostrador::novo(),
            ficha: Arc::new(ficha),
            cpu_nome,
            com_icone: HashSet::new(),
            tique: tiques(),
            guardar: {
                let mut l = libc::rlimit { rlim_cur: 256, rlim_max: 0 };
                unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut l) };
                (l.rlim_cur / 12) as usize
            },
            pagina: (unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).max(1) as u64,
        }
    }

    fn icone(&mut self, a: &mut Amostra, chave: &str, id: &str) {
        if chave.is_empty() || self.com_icone.contains(chave) {
            return;
        }
        self.com_icone.insert(chave.into());
        if let Some(i) = programas::da_janela(id).and_then(|p| programas::icone(&p.icone, 48)) {
            a.icones.push((chave.into(), i));
        }
    }

    fn processos(&mut self, a: &mut Amostra, dt: f64, nucleos: usize) {
        let mut curto = [0u8; 2048];
        self.volta += 1;
        // aplicativo → processo que dá o nome: o que o .desktop abre ou, sem ele, o mais velho
        let mut donos: HashMap<String, ((bool, i64), usize, String)> = HashMap::new();
        let taxa = |agora: u64, antes: u64| if dt > 0.0 { agora.saturating_sub(antes) as f64 / dt } else { 0.0 };
        for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            let guardar = self.vistos.len() < self.guardar;
            let v = self.vistos.entry(pid).or_default();
            // o processo pode acabar no meio da leitura
            let Some(st) = v.abertos.ler(pid, STAT, guardar, &mut curto).and_then(interpretar_stat) else { continue };
            let novo = v.n == 0 || v.criado != st.criado;
            if novo {
                *v = Visto { criado: st.criado, tempo: st.tempo, abertos: Abertos([v.abertos.0[STAT].take(), None, None]), ..Default::default() };
            }
            // o lançador só põe o processo na unidade do app depois de ele nascer: confere de novo
            let trocou = v.comm != st.comm;
            if trocou {
                v.comm = st.comm.to_vec();
            }
            if novo || trocou || v.n == 3 {
                v.identificar(pid, st.kernel);
            }
            let (estado, pai, threads, tempo) = (st.estado, st.pai, st.threads, st.tempo);
            let mut mem = 0;
            if !st.kernel {
                if let Some(b) = v.abertos.ler(pid, STATM, guardar, &mut curto) {
                    let mut it = b.split(|c| *c == b' ').skip(1).map(|v| std::str::from_utf8(v).ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0));
                    // residente menos a parte compartilhada: a memória que fechar o processo devolve
                    mem = it.next().unwrap_or(0).saturating_sub(it.next().unwrap_or(0)) * self.pagina;
                }
            }
            let (mut ler, mut gravar) = (0.0, 0.0);
            if v.meu {
                match v.abertos.ler(pid, IO, guardar, &mut curto) {
                    Some(b) => {
                        let s = std::str::from_utf8(b).unwrap_or("");
                        let c = |nome: &str| s.lines().find_map(|l| l.strip_prefix(nome)).and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(0);
                        let (l, g) = (c("read_bytes:"), c("write_bytes:"));
                        if v.n > 0 {
                            (ler, gravar) = (taxa(l, v.lidos), taxa(g, v.gravados));
                        }
                        (v.lidos, v.gravados) = (l, g);
                    }
                    None => v.meu = false,
                }
            }
            let cpu = if dt > 0.0 { (tempo.saturating_sub(v.tempo) as f64 / self.tique as f64 / dt / nucleos as f64).min(1.0) as f32 } else { 0.0 };
            v.tempo = tempo;
            v.n = v.n.saturating_add(1);
            v.volta = self.volta;
            if v.visivel {
                let ordem = (!v.principal, v.criado);
                let d = donos.entry(v.app.clone()).or_insert_with(|| (ordem, a.procs.len(), v.app_nome.clone()));
                if ordem < d.0 {
                    (d.0, d.1) = (ordem, a.procs.len());
                }
            }
            a.tot.threads += threads;
            a.procs.push(Proc {
                pid,
                exe: v.exe.clone(),
                titulo: if estado == b'Z' { format!("{} (zumbi)", v.titulo) } else { v.titulo.clone() },
                caminho: v.caminho.clone(),
                cpu,
                mem,
                janela: false,
                pai,
                criado: v.criado,
                tempo_cpu: tempo * (10_000_000 / self.tique),
                ler,
                gravar,
                gpu: 0.0,
                suspenso: estado == b'T',
                eficiencia: false,
                threads,
                app: v.app.clone(),
            });
            self.gpus.vigiar(pid, v.meu, v.n, self.volta);
        }
        let volta = self.volta;
        self.vistos.retain(|_, v| v.volta == volta);
        a.tot.processos = a.procs.len() as u32;

        // quem é do mesmo programa que o processo principal leva o nome do aplicativo
        let nomes: HashMap<&str, (String, String, usize)> = donos.iter().map(|(app, (_, i, nome))| (app.as_str(), (nome.clone(), a.procs[*i].exe.clone(), *i))).collect();
        for (i, p) in a.procs.iter_mut().enumerate() {
            if let Some((nome, exe, dono)) = nomes.get(p.app.as_str()) {
                p.janela = i == *dono;
                if p.exe == *exe {
                    p.titulo = nome.clone();
                }
            }
        }
        let faltam: Vec<(String, String)> = a.procs.iter().filter(|p| p.app != KERNEL && !p.chave_icone().is_empty() && !self.com_icone.contains(p.chave_icone())).map(|p| (p.chave_icone().to_string(), if p.app.is_empty() { p.exe.clone() } else { p.app.clone() })).collect();
        for (chave, id) in faltam {
            self.icone(a, &chave, &id);
        }
    }

    fn amostra(&mut self) -> Amostra {
        let agora = Instant::now();
        let dt = self.quando.map_or(0.0, |t| (agora - t).as_secs_f64());
        self.quando = Some(agora);
        let mut a = Amostra::default();

        let cpu = tempos_cpu(self.stat.ler(&mut self.buf));
        let nucleos = cpu.len().saturating_sub(1).max(1);
        if self.cpu_antes.len() == cpu.len() && !cpu.is_empty() {
            let mut v = cpu.iter().zip(&self.cpu_antes).map(|(a, b)| uso(a, b));
            a.tot.cpu = v.next().unwrap_or(0.0);
            a.tot.por_nucleo = v.collect();
            let (n, o) = (cpu[0], self.cpu_antes[0]);
            a.tot.kernel = n.2.saturating_sub(o.2) as f32 / n.1.saturating_sub(o.1).max(1) as f32;
        }
        self.cpu_antes = cpu;

        self.processos(&mut a, dt, nucleos);

        let t = &mut a.tot;
        t.cpu_nome = self.cpu_nome.clone();
        t.nucleos = nucleos;
        memoria(t, &Mem(self.meminfo.ler(&mut self.buf)));
        t.identificadores = self.arquivos.ler(&mut self.buf).split_ascii_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(0);
        t.ligado_ha = self.ligado.ler(&mut self.buf).split('.').next().and_then(|v| v.parse().ok()).unwrap_or(0);
        t.ficha = self.ficha.clone();
        self.aparelhos.amostra(t, dt, &mut self.buf);
        let por_pid = self.gpus.amostra(t, dt, &mut self.buf);
        for p in &mut a.procs {
            p.gpu = por_pid.get(&p.pid).copied().unwrap_or(0.0);
        }
        a
    }
}

fn memoria(t: &mut Totais, m: &Mem) {
    let (total, livre) = (m.b("MemTotal"), m.b("MemFree"));
    t.mem_total = total;
    t.mem_usada = total.saturating_sub(m.b("MemAvailable"));
    t.confirmada = m.b("Committed_AS");
    t.limite = m.b("CommitLimit");
    // o que o kernel devolve se faltar memória (a memória compartilhada não)
    t.em_cache = (m.b("Buffers") + m.b("Cached") + m.b("SReclaimable")).saturating_sub(m.b("Shmem"));
    t.pool_paginado = m.b("SUnreclaim") + m.b("KernelStack") + m.b("PageTables");
    let modificada = m.b("Dirty") + m.b("Writeback");
    t.composicao = Composicao { modificada, reserva: t.em_cache.saturating_sub(modificada), livre, comprimida: m.b("Zswap") };
    let troca = m.b("SwapTotal");
    t.troca = (troca > 0).then(|| (troca - m.b("SwapFree").min(troca), troca));
}

/// O mínimo para o monitor da área de trabalho.
pub struct Leve {
    stat: Fixo,
    meminfo: Fixo,
    antes: Option<(u64, u64, u64)>,
    rede: crate::netspeed::Meter,
    gpus: gpu::Amostrador,
    buf: Vec<u8>,
}

impl Leve {
    pub fn novo() -> Leve {
        Leve { stat: Fixo::novo("/proc/stat"), meminfo: Fixo::novo("/proc/meminfo"), antes: None, rede: Default::default(), gpus: gpu::Amostrador::novo(), buf: Vec::new() }
    }

    pub fn amostra(&mut self) -> super::leitura::Amostra {
        let agora = tempos_cpu(self.stat.ler(&mut self.buf).lines().next().unwrap_or("")).first().copied();
        let cpu = agora.zip(self.antes).map_or(0.0, |(a, b)| uso(&a, &b));
        self.antes = agora;
        let mut t = Totais::default();
        memoria(&mut t, &Mem(self.meminfo.ler(&mut self.buf)));
        self.gpus.amostra(&mut t, 0.0, &mut self.buf);
        self.rede.sample();
        let (baixar, enviar) = self.rede.rate.unwrap_or_default();
        super::leitura::Amostra { cpu, mem_usada: t.mem_usada as f32, mem_total: t.mem_total as f32, gpu: t.gpu, baixar, enviar }
    }
}

/// A thread de coleta. Soltar o `Coleta` a encerra.
pub struct Coleta {
    pub ultima: Arc<Mutex<Option<Amostra>>>,
    /// Quanto esperar entre amostras (vale a partir da próxima).
    pub intervalo_ms: Arc<AtomicU64>,
    _parar: Sender<()>,
}

impl Coleta {
    /// Coleta a cada `intervalo_ms` (começa em 1 s) e avisa a janela.
    pub fn iniciar() -> Coleta {
        let (tx, rx) = channel::<()>();
        let ultima = Arc::new(Mutex::new(None::<Amostra>));
        let saida = ultima.clone();
        let intervalo_ms = Arc::new(AtomicU64::new(1000));
        let intervalo = intervalo_ms.clone();
        let _ = std::thread::Builder::new().name("tarefas".into()).spawn(move || {
            let mut c = Coletor::novo();
            let mut espera = Duration::from_millis(300); // a 1ª só serve de base: a 2ª vem logo
            loop {
                let mut a = c.amostra();
                if let Ok(mut s) = saida.lock() {
                    // ícones de uma amostra que a janela não chegou a ler seguem na próxima
                    if let Some(velha) = s.take() {
                        a.icones.extend(velha.icones);
                    }
                    *s = Some(a);
                }
                janelas::avisar(CHAVE, WM_AMOSTRA, 0, 0);
                match rx.recv_timeout(espera) {
                    Err(RecvTimeoutError::Timeout) => espera = Duration::from_millis(intervalo.load(Ordering::Relaxed)),
                    _ => return,
                }
            }
        });
        Coleta { ultima, intervalo_ms, _parar: tx }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_com_nome_estranho() {
        let l = b"42 (a) b (c) T 7 42 42 0 -1 4194560 1 2 3 4 150 50 6 7 25 5 3 0 98765 1000 200 18446744073709551615 1 1";
        let s = interpretar_stat(l).unwrap();
        assert_eq!(s, Stat { comm: b"a) b (c", estado: b'T', pai: 7, kernel: false, tempo: 200, nice: 5, threads: 3, criado: 98765 });
        assert!(interpretar_stat(b"42 (x").is_none() && interpretar_stat(b"").is_none());
    }

    #[test]
    fn app_pela_unidade() {
        let ids = |u: &str| ids_do_app(u).join(" ");
        assert_eq!(ids("app-com.anthropic.Claude-10784.scope"), "com.anthropic.Claude");
        assert_eq!(ids("app-flatpak-org.mozilla.firefox-123.scope"), "flatpak-org.mozilla.firefox org.mozilla.firefox");
        assert_eq!(ids(r"app-remmina\x2dapplet@autostart.service"), "remmina-applet");
        assert_eq!(ids("dbus-broker.service"), "");
        let cg = "0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-org.kde.konsole-9.scope/tab(9).scope\n";
        assert_eq!(unidade(cg), "app-org.kde.konsole-9.scope");
        assert_eq!(unidade("0::/system.slice/sddm.service"), "sddm.service");
    }

    #[test]
    fn ve_o_proprio_processo() {
        let mut c = Coletor::novo();
        c.amostra();
        let a = c.amostra();
        let eu = a.procs.iter().find(|p| p.pid == std::process::id()).expect("o próprio teste está na lista");
        assert!(eu.mem > 100_000 && eu.mem < 8_000_000_000 && !eu.caminho.is_empty() && eu.criado > 0, "{eu:?}");
        assert!(a.tot.mem_total > 0 && a.tot.processos > 0 && a.tot.nucleos == a.tot.por_nucleo.len());
    }

    /// `cargo test --release coleta_ao_vivo -- --ignored --nocapture`: custo e números desta máquina.
    #[test]
    #[ignore]
    fn coleta_ao_vivo() {
        let t0 = Instant::now();
        let mut c = Coletor::novo();
        println!("abrir: {:?}", t0.elapsed());
        let t0 = Instant::now();
        let a = c.amostra();
        println!("1ª amostra: {:?}, {} ícones", t0.elapsed(), a.icones.len());
        let cpu = || {
            let mut t: libc::timespec = unsafe { std::mem::zeroed() };
            unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
            t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6
        };
        let mut a = a;
        let ini = cpu();
        for _ in 0..10 {
            std::thread::sleep(Duration::from_secs(1));
            a = c.amostra();
        }
        println!("CPU por amostra: {:.2} ms", (cpu() - ini) / 10.0);
        println!("{:#?}", a.tot);
        a.procs.sort_by_key(|p| std::cmp::Reverse(p.mem));
        for p in a.procs.iter().filter(|p| p.app != KERNEL).take(25) {
            println!("{:>7} {:<30} {:<22} cpu {:>5.1}% gpu {:>5.1}% mem {:>5} MB janela {} app {}", p.pid, p.titulo, p.exe, p.cpu * 100.0, p.gpu * 100.0, p.mem >> 20, p.janela, p.app);
        }
    }
}
