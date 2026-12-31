//! FPS do jogo pelos eventos de quadro do próprio Windows (ETW), sem injetar nada
//! no jogo. Conta os "Present" do DXGI (DirectX 10/11/12) e do D3D9 por processo.
//!
//! Ler esses eventos exige administrador ou estar no grupo "Usuários de log de
//! desempenho" (S-1-5-32-559). A sessão só existe enquanto há um jogo na frente.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

use windows::core::{GUID, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_SUCCESS};
use windows::Win32::System::Diagnostics::Etw::*;

const SESSION: &str = "IlhotaFPS";
const DXGI: GUID = GUID::from_u128(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9);
const D3D9: GUID = GUID::from_u128(0x783ACA0A_790E_4D7F_8451_AA850511C6B9);
const DXGI_PRESENT_START: u16 = 42;
const D3D9_PRESENT_START: u16 = 1;

/// Quadros recentes por processo: instantes em QPC (contador de alta resolução).
fn presents() -> &'static Mutex<HashMap<u32, VecDeque<i64>>> {
    static P: OnceLock<Mutex<HashMap<u32, VecDeque<i64>>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Diagnóstico (`--fps-debug`): quantos Present por (processo, swapchain, flags, sync).
type DebugKey = (u32, u64, u32, u32);
/// Liga a contagem de diagnóstico só durante `debug()`, para não pegar o lock a cada quadro.
static DEBUG_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn debug_counts() -> &'static Mutex<Option<HashMap<DebugKey, u32>>> {
    static D: OnceLock<Mutex<Option<HashMap<DebugKey, u32>>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(None))
}

/// DXGI_PRESENT_TEST: o jogo só pergunta se dá para mostrar; nada vai para a tela.
const DXGI_PRESENT_TEST: u32 = 0x1;

/// Ticks por segundo dos carimbos dos eventos (o Windows diz no cabeçalho da sessão).
static TS_FREQ: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

fn ts_freq() -> i64 {
    match TS_FREQ.load(std::sync::atomic::Ordering::Relaxed) {
        f if f > 0 => f,
        _ => qpc_freq(),
    }
}

/// Quando chegou o último quadro de cada processo (para saber se parou).
fn last_seen() -> &'static Mutex<HashMap<u32, std::time::Instant>> {
    static L: OnceLock<Mutex<HashMap<u32, std::time::Instant>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}

fn qpc_freq() -> i64 {
    let mut f = 0i64;
    unsafe {
        let _ = windows::Win32::System::Performance::QueryPerformanceFrequency(&mut f);
    }
    f.max(1)
}

unsafe extern "system" fn on_event(rec: *mut EVENT_RECORD) {
    let Some(r) = rec.as_ref() else { return };
    let h = &r.EventHeader;
    let id = h.EventDescriptor.Id;
    let is_present = (h.ProviderId == DXGI && id == DXGI_PRESENT_START) || (h.ProviderId == D3D9 && id == D3D9_PRESENT_START);
    if !is_present {
        return;
    }
    // DXGI Present_Start: (swapchain *, Flags u32, SyncInterval u32)
    let (chain, flags, sync) = if h.ProviderId == DXGI && r.UserDataLength >= 16 && !r.UserData.is_null() {
        let d = std::slice::from_raw_parts(r.UserData as *const u8, r.UserDataLength as usize);
        let ptr = u64::from_le_bytes(d[0..8].try_into().unwrap_or([0; 8]));
        (ptr, u32::from_le_bytes(d[8..12].try_into().unwrap_or([0; 4])), u32::from_le_bytes(d[12..16].try_into().unwrap_or([0; 4])))
    } else {
        (0, 0, 0)
    };
    if DEBUG_ON.load(std::sync::atomic::Ordering::Relaxed) {
        if let Ok(mut g) = debug_counts().lock() {
            if let Some(m) = g.as_mut() {
                *m.entry((h.ProcessId, chain, flags, sync)).or_default() += 1;
            }
        }
    }
    if flags & DXGI_PRESENT_TEST != 0 {
        return;
    }
    let ts = h.TimeStamp;
    let window = ts_freq() * 5; // 5 s: dá para o 1% low
    if let Ok(mut l) = last_seen().lock() {
        l.insert(h.ProcessId, std::time::Instant::now());
    }
    if let Ok(mut map) = presents().lock() {
        let q = map.entry(h.ProcessId).or_default();
        q.push_back(ts);
        while q.front().is_some_and(|t| ts - *t > window) {
            q.pop_front();
        }
        if q.len() > 2000 {
            q.pop_front();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Falta a permissão (grupo "Usuários de log de desempenho").
    AccessDenied,
    Other(u32),
}

impl Error {
    /// O que a faixa mostra por alguns segundos (ela corta em 60 letras).
    pub fn aviso(self) -> Option<String> {
        Some(match self {
            Error::AccessDenied => "Sem permissão de FPS: libere em Configurações › Jogos".into(),
            Error::Other(n) => format!("O Windows não abriu a leitura de FPS (erro {n})"),
        })
    }
}

/// Monta o bloco de propriedades da sessão (estrutura + nome logo depois).
fn props() -> Vec<u8> {
    let name: Vec<u16> = SESSION.encode_utf16().chain(std::iter::once(0)).collect();
    let base = std::mem::size_of::<EVENT_TRACE_PROPERTIES>();
    let total = base + name.len() * 2 + 16;
    let mut buf = vec![0u8; total];
    unsafe {
        let p = &mut *(buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES);
        p.Wnode.BufferSize = total as u32;
        p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        p.Wnode.ClientContext = 1; // relógio QPC
        p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        p.LoggerNameOffset = base as u32;
        p.FlushTimer = 1;
        std::ptr::copy_nonoverlapping(name.as_ptr() as *const u8, buf.as_mut_ptr().add(base), name.len() * 2);
    }
    buf
}

fn stop_session() {
    let mut buf = props();
    unsafe {
        let _ = ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, &HSTRING::from(SESSION), buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES, EVENT_TRACE_CONTROL_STOP);
    }
}

pub struct Fps;

impl Fps {
    /// Abre a sessão de eventos e começa a contar (thread própria).
    pub fn start() -> Result<Fps, Error> {
        unsafe {
            let mut handle = CONTROLTRACE_HANDLE::default();
            let mut buf = props();
            let mut r = StartTraceW(&mut handle, &HSTRING::from(SESSION), buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES);
            if r == ERROR_ALREADY_EXISTS {
                // sobrou de uma execução anterior: fecha e abre de novo
                stop_session();
                let mut buf = props();
                r = StartTraceW(&mut handle, &HSTRING::from(SESSION), buf.as_mut_ptr() as *mut EVENT_TRACE_PROPERTIES);
            }
            if r == ERROR_ACCESS_DENIED {
                return Err(Error::AccessDenied);
            }
            if r != ERROR_SUCCESS {
                return Err(Error::Other(r.0));
            }
            for g in [DXGI, D3D9] {
                // um provedor pode falhar e o outro funcionar: só registra
                let r = EnableTraceEx2(handle, &g, EVENT_CONTROL_CODE_ENABLE_PROVIDER.0, TRACE_LEVEL_INFORMATION as u8, 0, 0, 0, None);
                if r != ERROR_SUCCESS {
                    crate::log(&format!("FPS: provedor {g:?} não ativou: {r:?}"));
                }
            }
            presents().lock().unwrap().clear();
            let _ = std::thread::Builder::new().name("fps-etw".into()).spawn(|| {
                let mut name: Vec<u16> = SESSION.encode_utf16().chain(std::iter::once(0)).collect();
                let mut log = EVENT_TRACE_LOGFILEW { LoggerName: PWSTR(name.as_mut_ptr()), ..Default::default() };
                // RAW_TIMESTAMP: sem isso o Windows converte para hora do sistema e a conta
                // do "último segundo" (em QPC) pegava ~2 s de quadros: FPS em dobro
                log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
                log.Anonymous2.EventRecordCallback = Some(on_event);
                let h = OpenTraceW(&mut log);
                TS_FREQ.store(log.LogfileHeader.PerfFreq, std::sync::atomic::Ordering::Relaxed);
                if h.Value != u64::MAX {
                    // bloqueia até a sessão parar
                    let _ = ProcessTrace(&[h], None, None);
                    let _ = CloseTrace(h);
                }
            });
            Ok(Fps)
        }
    }

    /// Quadros por segundo do processo (None = nenhum quadro recente).
    ///
    /// O Windows entrega os eventos em lotes (até ~1 s atrasados): conta o
    /// segundo que termina no quadro mais novo recebido, não o que termina agora.
    pub fn fps(&self, pid: u32) -> Option<f32> {
        self.stats(pid, 0).map(|s| s.fps)
    }
}

/// FPS do último segundo, 1% low (média dos piores 1% quadros dos últimos 5 s)
/// e o tempo dos últimos quadros (ms), do mais velho para o mais novo.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub fps: f32,
    pub low1: Option<f32>,
    pub frames: Vec<f32>,
}

/// Conta a partir dos instantes dos quadros (em ticks de `freq` por segundo).
pub fn stats_from(q: &[i64], freq: i64, n_frames: usize) -> Option<Stats> {
    let newest = *q.last()?;
    let fps = q.iter().filter(|t| newest - **t < freq).count() as f32;
    if fps <= 0.0 {
        return None;
    }
    let ms: Vec<f32> = q.windows(2).map(|w| (w[1] - w[0]) as f32 * 1000.0 / freq as f32).filter(|v| *v > 0.0).collect();
    let low1 = (ms.len() >= 30).then(|| {
        let mut sorted = ms.clone();
        let k = (sorted.len() / 100).max(1);
        // só os k piores (maiores intervalos) importam: não precisa ordenar tudo
        sorted.select_nth_unstable_by(k - 1, |a, b| b.total_cmp(a));
        let avg = sorted[..k].iter().sum::<f32>() / k as f32;
        (1000.0 / avg).min(fps)
    });
    let frames = ms[ms.len().saturating_sub(n_frames)..].to_vec();
    Some(Stats { fps, low1, frames })
}

impl Fps {
    /// Tudo da faixa de uma vez (None = parou de desenhar).
    pub fn stats(&self, pid: u32, n_frames: usize) -> Option<Stats> {
        if last_seen().lock().ok()?.get(&pid).map_or(true, |t| t.elapsed().as_secs() >= 3) {
            return None;
        }
        let map = presents().lock().ok()?;
        let q: Vec<i64> = map.get(&pid)?.iter().copied().collect();
        drop(map);
        stats_from(&q, ts_freq(), n_frames)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn aviso_cabe_na_faixa() {
        for e in [super::Error::AccessDenied, super::Error::Other(u32::MAX)] {
            assert!(e.aviso().unwrap().chars().count() <= 60);
        }
    }

    #[test]
    fn stats_low_and_frames() {
        // 1000 ticks/s; 5 s a 100 FPS (10 ms) com um engasgo de 50 ms a cada segundo
        let mut q = Vec::new();
        let mut t = 0i64;
        for i in 0..500 {
            t += if i % 100 == 50 { 50 } else { 10 };
            q.push(t);
        }
        let s = super::stats_from(&q, 1000, 40).unwrap();
        assert!((95.0..=100.0).contains(&s.fps), "{}", s.fps);
        // piores 1% = os 4-5 engasgos de 50 ms → 20 FPS
        assert_eq!(s.low1.map(|v| v.round()), Some(20.0));
        assert_eq!(s.frames.len(), 40);
        assert!(s.frames.iter().all(|v| *v == 10.0 || *v == 50.0));
        assert_eq!(super::stats_from(&q[..10], 1000, 40).unwrap().low1, None);
        assert_eq!(super::stats_from(&[], 1000, 40), None);
    }
}

impl Drop for Fps {
    fn drop(&mut self) {
        stop_session();
        if let Ok(mut m) = presents().lock() {
            m.clear();
        }
    }
}

/// Pede a permissão uma vez (abre o pedido de administrador do Windows): coloca o
/// usuário no grupo "Usuários de log de desempenho". Vale depois de sair e entrar.
/// `ilhota --fps-debug [segundos]`: mostra quem está chamando Present e com o quê.
pub fn debug(secs: u64) {
    *debug_counts().lock().unwrap() = Some(HashMap::new());
    DEBUG_ON.store(true, std::sync::atomic::Ordering::Relaxed);
    let f = match Fps::start() {
        Ok(f) => f,
        Err(e) => {
            println!("não deu para ler o FPS: {e:?}");
            return;
        }
    };
    std::thread::sleep(std::time::Duration::from_secs(secs.max(1)));
    let counts = debug_counts().lock().unwrap().take().unwrap_or_default();
    let mut rows: Vec<_> = counts.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1));
    println!("relógio dos eventos: {} ticks/s (QPC: {})", ts_freq(), qpc_freq());
    println!("Present por segundo ({secs} s), por processo / swapchain / flags / sync:");
    for ((pid, chain, flags, sync), n) in rows.iter().take(15) {
        println!("  pid {pid:>6}  swapchain {chain:#014x}  flags {flags:#x}  sync {sync}  → {:.1}/s", *n as f32 / secs as f32);
    }
    let mut pids: Vec<u32> = rows.iter().map(|r| r.0 .0).collect();
    pids.sort();
    pids.dedup();
    for pid in pids {
        if let Some(v) = f.fps(pid) {
            println!("  FPS que a ilha mostraria para o pid {pid}: {v:.0}");
            if v >= 20.0 {
                // intervalos entre quadros (ms): mostra se vêm em pares
                let map = presents().lock().unwrap();
                let q: Vec<i64> = map.get(&pid).map(|q| q.iter().copied().collect()).unwrap_or_default();
                let fr = ts_freq() as f64 / 1000.0;
                let iv: Vec<String> = q.windows(2).rev().take(40).map(|w| format!("{:.1}", (w[1] - w[0]) as f64 / fr)).collect();
                println!("    últimos intervalos (ms): {}", iv.join(" "));
            }
        }
    }
}

pub fn request_permission() {
    // aspa no nome de usuário fecharia o texto entre aspas do comando PowerShell
    let user = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default()).replace('\'', "''");
    let cmd = format!("-NoProfile -WindowStyle Hidden -Command \"Add-LocalGroupMember -SID 'S-1-5-32-559' -Member '{user}' -ErrorAction SilentlyContinue\"");
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, windows::core::w!("runas"), windows::core::w!("powershell.exe"), &HSTRING::from(cmd), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
    }
}
