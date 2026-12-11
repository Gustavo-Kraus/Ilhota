//! Coleta dos processos e dos totais, numa thread que só vive com a janela aberta.
//! Os processos vêm de um único `NtQuerySystemInformation`: traz todos (até os
//! protegidos) com a mesma "memória particular" do Gerenciador de Tarefas.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub pid: u32,
    /// Nome do arquivo ("firefox.exe").
    pub exe: String,
    /// Nome bonito ("Firefox").
    pub titulo: String,
    pub caminho: String,
    /// 0..1 de todos os núcleos.
    pub cpu: f32,
    pub mem: u64,
    /// Bytes/s lidos + gravados.
    pub disco: f64,
    /// Tem janela aberta: vai em "Aplicativos".
    pub janela: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Totais {
    pub cpu: f32,
    pub cpu_nome: String,
    pub nucleos: usize,
    pub mem_usada: u64,
    pub mem_total: u64,
    pub confirmada: u64,
    pub limite: u64,
    /// 0..1 do tempo em que o disco esteve ocupado.
    pub disco_ativo: f32,
    pub disco_ler: f64,
    pub disco_gravar: f64,
    pub net_baixar: f64,
    pub net_enviar: f64,
    pub gpu: Option<f32>,
    pub gpu_temp: Option<u32>,
    pub vram: Option<(u64, u64)>,
    pub processos: u32,
    pub threads: u32,
    pub identificadores: u32,
    pub ligado_ha: u64,
}

#[derive(Default)]
pub struct Amostra {
    pub procs: Vec<Proc>,
    pub tot: Totais,
    /// Ícones ainda não entregues: (caminho, HICON). Quem recebe destrói.
    pub icones: Vec<(String, isize)>,
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(classe: u32, info: *mut u8, tam: u32, usado: *mut u32) -> i32;
}

#[repr(C)]
struct NtNome {
    len: u16,
    _max: u16,
    buf: *const u16,
}

/// `SYSTEM_PROCESS_INFORMATION` (o que vem depois dos bytes de E/S não é lido).
#[repr(C)]
struct NtProc {
    proximo: u32,
    _threads: u32,
    ws_particular: i64,
    _falhas: [u32; 2],
    _ciclos: u64,
    _criado: i64,
    usuario: i64,
    nucleo: i64,
    nome: NtNome,
    _prioridade: i32,
    pid: usize,
    _pai: usize,
    _handles: u32,
    _sessao: u32,
    _chave: usize,
    _virtual: [usize; 2],
    _faltas: u32,
    _memoria: [usize; 9],
    _operacoes: [i64; 3],
    lidos: i64,
    gravados: i64,
}

/// (pid, exe, tempo de CPU em 100 ns, memória, bytes de E/S)
type Bruto = (u32, String, u64, u64, u64);

fn listar() -> Vec<Bruto> {
    let mut buf: Vec<u64> = vec![0; 64 * 1024];
    let mut usado = 0u32;
    let mut ok = false;
    for _ in 0..5 {
        let st = unsafe { NtQuerySystemInformation(5, buf.as_mut_ptr() as *mut u8, (buf.len() * 8) as u32, &mut usado) };
        if st >= 0 {
            ok = true;
            break;
        }
        // STATUS_INFO_LENGTH_MISMATCH: cresce (a lista muda entre as chamadas)
        if st as u32 != 0xC000_0004 {
            break;
        }
        buf = vec![0; usado as usize / 8 + 16 * 1024];
    }
    let mut out = Vec::new();
    if !ok {
        return out;
    }
    let base = buf.as_ptr() as *const u8;
    let mut desloc = 0usize;
    while desloc + std::mem::size_of::<NtProc>() <= usado as usize {
        // SAFETY: o kernel escreveu `usado` bytes de registros encadeados no buffer
        let p = unsafe { std::ptr::read_unaligned(base.add(desloc) as *const NtProc) };
        // pid 0 é o tempo ocioso: não entra na lista
        if p.pid != 0 {
            // SAFETY: o nome aponta para dentro do mesmo buffer
            let nome = if p.nome.buf.is_null() { String::new() } else { String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(p.nome.buf, p.nome.len as usize / 2) }) };
            out.push((p.pid as u32, nome, (p.usuario + p.nucleo) as u64, p.ws_particular as u64, (p.lidos + p.gravados) as u64));
        }
        if p.proximo == 0 {
            break;
        }
        desloc += p.proximo as usize;
    }
    out
}

/// Fecha os processos (pid, exe). O nome é conferido antes (o PID pode ter sido
/// reaproveitado). Devolve o aviso do que não fechou.
pub fn encerrar(alvos: &[(u32, String)]) -> Option<String> {
    let vivos = || -> HashMap<u32, String> { listar().into_iter().map(|p| (p.0, p.1)).collect() };
    let antes = vivos();
    let mut fechados = 0;
    let mut falhas: Vec<(u32, &str)> = Vec::new();
    for (pid, exe) in alvos {
        if antes.get(pid) != Some(exe) {
            continue;
        }
        let ok = unsafe {
            OpenProcess(PROCESS_TERMINATE, false, *pid).is_ok_and(|h| {
                let r = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
                r.is_ok()
            })
        };
        if ok {
            fechados += 1;
        } else {
            falhas.push((*pid, exe));
        }
    }
    if !falhas.is_empty() {
        // num grupo, um filho que já está saindo junto com o pai também recusa
        std::thread::sleep(Duration::from_millis(150));
        let agora = vivos();
        falhas.retain(|(pid, _)| agora.contains_key(pid));
    }
    match falhas.first() {
        Some((_, exe)) => Some(format!("{exe}: precisa de administrador")),
        None if fechados == 0 && !alvos.iter().any(|(pid, e)| antes.get(pid) == Some(e)) => Some("Esse processo já fechou".into()),
        None => None,
    }
}

fn caminho(pid: u32) -> String {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return String::new() };
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(h);
        if ok {
            String::from_utf16_lossy(&buf[..n as usize])
        } else {
            String::new()
        }
    }
}

/// Donos de janelas de verdade (as que aparecem na barra de tarefas).
fn com_janela() -> HashSet<u32> {
    unsafe extern "system" fn cada(h: HWND, lp: LPARAM) -> BOOL {
        let set = &mut *(lp.0 as *mut HashSet<u32>);
        let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        let sem_dono = GetWindow(h, GW_OWNER).map(|o| o.is_invalid()).unwrap_or(true);
        if IsWindowVisible(h).as_bool() && sem_dono && ex & WS_EX_TOOLWINDOW.0 == 0 && GetWindowTextLengthW(h) > 0 {
            let mut oculta = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut oculta as *mut _ as _, 4);
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if oculta == 0 {
                set.insert(pid);
            }
        }
        TRUE
    }
    let mut set = HashSet::new();
    unsafe {
        let _ = EnumWindows(Some(cada), LPARAM(&mut set as *mut _ as isize));
    }
    set
}

/// Um contador do PDH (nome em inglês: o Windows traduz).
struct Contador(isize, isize);

impl Contador {
    fn novo(nome: PCWSTR) -> Option<Contador> {
        unsafe {
            let (mut q, mut c) = (0isize, 0isize);
            if PdhOpenQueryW(None, 0, &mut q) != 0 {
                return None;
            }
            if PdhAddEnglishCounterW(q, nome, 0, &mut c) != 0 {
                let _ = PdhCloseQuery(q);
                return None;
            }
            let _ = PdhCollectQueryData(q);
            Some(Contador(q, c))
        }
    }

    fn ler(&self) -> Option<f64> {
        unsafe {
            if PdhCollectQueryData(self.0) != 0 {
                return None;
            }
            let mut v = PDH_FMT_COUNTERVALUE::default();
            (PdhGetFormattedCounterValue(self.1, PDH_FMT_DOUBLE, None, &mut v) == 0).then(|| v.Anonymous.doubleValue)
        }
    }
}

impl Drop for Contador {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.0);
        }
    }
}

/// Estado entre uma amostra e outra.
struct Coletor {
    antes: HashMap<u32, (u64, u64)>,
    quando: Option<Instant>,
    caminhos: HashMap<(u32, String), String>,
    titulos: HashMap<String, String>,
    stats: crate::stats::Sampler,
    net: crate::netspeed::Meter,
    gpu: Option<crate::gputemp::Gpu>,
    disco: [Option<Contador>; 3],
    cpu_nome: String,
}

impl Coletor {
    fn novo() -> Coletor {
        Coletor {
            antes: HashMap::new(),
            quando: None,
            caminhos: HashMap::new(),
            titulos: HashMap::new(),
            stats: Default::default(),
            net: Default::default(),
            gpu: crate::gputemp::Gpu::open(),
            disco: [
                Contador::novo(w!("\\PhysicalDisk(_Total)\\% Idle Time")),
                Contador::novo(w!("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec")),
                Contador::novo(w!("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec")),
            ],
            cpu_nome: nome_da_cpu(),
        }
    }

    fn amostra(&mut self) -> Amostra {
        let nucleos = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
        let dt = self.quando.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
        self.quando = Some(Instant::now());
        let janelas = com_janela();
        let mut agora = HashMap::new();
        let mut a = Amostra::default();
        for (pid, exe, tempo, mem, es) in listar() {
            let (t0, e0) = self.antes.get(&pid).copied().unwrap_or((tempo, es));
            agora.insert(pid, (tempo, es));
            let cam = self.caminhos.entry((pid, exe.clone())).or_insert_with(|| caminho(pid)).clone();
            let titulo = if cam.is_empty() {
                exe.trim_end_matches(".exe").to_string()
            } else if let Some(t) = self.titulos.get(&cam) {
                t.clone()
            } else {
                // uma vez por programa: nome e ícone leem o exe do disco
                let t = crate::dock_win::apps::app_name(&cam);
                if let (Some(h), _) = crate::explorer::shell::icon_and_type(std::path::Path::new(&cam), false, true) {
                    a.icones.push((cam.clone(), h.0 as isize));
                }
                self.titulos.insert(cam.clone(), t.clone());
                t
            };
            a.procs.push(Proc {
                pid,
                janela: janelas.contains(&pid),
                cpu: if dt > 0.0 { (tempo.saturating_sub(t0) as f64 / 1e7 / dt / nucleos as f64).min(1.0) as f32 } else { 0.0 },
                mem,
                disco: if dt > 0.0 { es.saturating_sub(e0) as f64 / dt } else { 0.0 },
                exe,
                titulo,
                caminho: cam,
            });
        }
        // processos que fecharam saem do cache
        self.caminhos.retain(|k, _| agora.contains_key(&k.0));
        self.antes = agora;

        let st = self.stats.sample();
        self.net.sample();
        let [ocioso, ler, gravar] = &self.disco;
        let t = &mut a.tot;
        t.cpu = st.cpu;
        t.cpu_nome = self.cpu_nome.clone();
        t.nucleos = nucleos;
        t.disco_ativo = ocioso.as_ref().and_then(|c| c.ler()).map(|v| (1.0 - v / 100.0).clamp(0.0, 1.0) as f32).unwrap_or(0.0);
        t.disco_ler = ler.as_ref().and_then(|c| c.ler()).unwrap_or(0.0);
        t.disco_gravar = gravar.as_ref().and_then(|c| c.ler()).unwrap_or(0.0);
        (t.net_baixar, t.net_enviar) = self.net.rate.unwrap_or_default();
        t.gpu = self.gpu.as_ref().and_then(|g| g.util()).or(st.gpu);
        t.gpu_temp = self.gpu.as_ref().and_then(|g| g.temp());
        t.vram = self.gpu.as_ref().and_then(|g| g.vram());
        let mut p = PERFORMANCE_INFORMATION::default();
        if unsafe { GetPerformanceInfo(&mut p, std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32) }.is_ok() {
            let pag = p.PageSize as u64;
            t.mem_total = p.PhysicalTotal as u64 * pag;
            t.mem_usada = p.PhysicalTotal.saturating_sub(p.PhysicalAvailable) as u64 * pag;
            t.confirmada = p.CommitTotal as u64 * pag;
            t.limite = p.CommitLimit as u64 * pag;
            (t.processos, t.threads, t.identificadores) = (p.ProcessCount, p.ThreadCount, p.HandleCount);
        }
        t.ligado_ha = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
        a
    }
}

fn nome_da_cpu() -> String {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = [0u16; 128];
    let mut n = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"), w!("ProcessorNameString"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)) };
    if r.is_err() {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..(n as usize / 2).saturating_sub(1)]).trim().to_string()
}

/// A thread de coleta. Soltar o `Coleta` a encerra.
pub struct Coleta {
    pub ultima: Arc<Mutex<Option<Amostra>>>,
    _parar: Sender<()>,
}

impl Coleta {
    /// Coleta a cada segundo e avisa `hwnd` com `msg`.
    pub fn iniciar(hwnd: isize, msg: u32) -> Coleta {
        let (tx, rx) = channel::<()>();
        let ultima = Arc::new(Mutex::new(None::<Amostra>));
        let saida = ultima.clone();
        let _ = std::thread::Builder::new().name("tarefas".into()).spawn(move || {
            let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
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
                unsafe {
                    let _ = PostMessageW(HWND(hwnd as _), msg, WPARAM(0), LPARAM(0));
                }
                match rx.recv_timeout(espera) {
                    Err(RecvTimeoutError::Timeout) => espera = Duration::from_secs(1),
                    _ => return,
                }
            }
        });
        Coleta { ultima, _parar: tx }
    }
}

#[cfg(test)]
mod tests {
    /// `cargo test --release tarefas_ao_vivo -- --ignored --nocapture`: compare com o Gerenciador de Tarefas.
    #[test]
    #[ignore]
    fn tarefas_ao_vivo() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let mut c = super::Coletor::novo();
        let t0 = std::time::Instant::now();
        let a = c.amostra();
        println!("1ª amostra: {:?}, {} ícones", t0.elapsed(), a.icones.len());
        std::thread::sleep(std::time::Duration::from_secs(1));
        let t0 = std::time::Instant::now();
        let mut a = c.amostra();
        println!("2ª amostra: {:?}", t0.elapsed());
        let t = &a.tot;
        println!("{:#?}", t);
        println!("{} processos, {} com janela, {} sem caminho", a.procs.len(), a.procs.iter().filter(|p| p.janela).count(), a.procs.iter().filter(|p| p.caminho.is_empty()).count());
        a.procs.sort_by(|a, b| b.mem.cmp(&a.mem));
        for p in a.procs.iter().take(6) {
            println!("{:>6} {:<28} cpu {:>5.1}% mem {:>5} MB janela {}", p.pid, p.titulo, p.cpu * 100.0, p.mem / 1_048_576, p.janela);
        }
    }

    /// Fecha um processo que o próprio teste abriu.
    #[test]
    fn encerra_um_processo_de_verdade() {
        let mut filho = std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let pid = filho.id();
        let exe = super::listar().into_iter().find(|p| p.0 == pid).expect("o ping está na lista").1;
        // nome diferente (PID reaproveitado): não fecha e avisa
        assert!(super::encerrar(&[(pid, "outro.exe".into())]).is_some());
        assert!(filho.try_wait().unwrap().is_none());
        assert_eq!(super::encerrar(&[(pid, exe)]), None);
        assert!(!filho.wait().unwrap().success());
    }

    #[test]
    fn lista_os_processos_de_verdade() {
        let eu = std::process::id();
        let l = super::listar();
        let p = l.iter().find(|p| p.0 == eu).expect("o próprio teste está na lista");
        assert!(p.1.to_lowercase().ends_with(".exe"), "{}", p.1);
        // memória e CPU plausíveis: pega estrutura desalinhada
        assert!(p.3 > 100_000 && p.3 < 8_000_000_000, "{}", p.3);
        assert!(p.2 < 36_000_000_000, "{}", p.2);
    }
}
