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

fn qpc_freq() -> i64 {
    let mut f = 0i64;
    unsafe {
        let _ = windows::Win32::System::Performance::QueryPerformanceFrequency(&mut f);
    }
    f.max(1)
}

fn qpc_now() -> i64 {
    let mut t = 0i64;
    unsafe {
        let _ = windows::Win32::System::Performance::QueryPerformanceCounter(&mut t);
    }
    t
}

unsafe extern "system" fn on_event(rec: *mut EVENT_RECORD) {
    let Some(r) = rec.as_ref() else { return };
    let h = &r.EventHeader;
    let id = h.EventDescriptor.Id;
    let is_present = (h.ProviderId == DXGI && id == DXGI_PRESENT_START) || (h.ProviderId == D3D9 && id == D3D9_PRESENT_START);
    if !is_present {
        return;
    }
    let ts = h.TimeStamp;
    let window = qpc_freq() * 2;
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

pub struct Fps {
    session: CONTROLTRACE_HANDLE,
}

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
                let _ = EnableTraceEx2(handle, &g, EVENT_CONTROL_CODE_ENABLE_PROVIDER.0, TRACE_LEVEL_INFORMATION as u8, 0, 0, 0, None);
            }
            presents().lock().unwrap().clear();
            let _ = std::thread::Builder::new().name("fps-etw".into()).spawn(|| {
                let mut name: Vec<u16> = SESSION.encode_utf16().chain(std::iter::once(0)).collect();
                let mut log = EVENT_TRACE_LOGFILEW { LoggerName: PWSTR(name.as_mut_ptr()), ..Default::default() };
                log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
                log.Anonymous2.EventRecordCallback = Some(on_event);
                let h = OpenTraceW(&mut log);
                if h.Value != u64::MAX {
                    // bloqueia até a sessão parar
                    let _ = ProcessTrace(&[h], None, None);
                    let _ = CloseTrace(h);
                }
            });
            Ok(Fps { session: handle })
        }
    }

    /// Quadros por segundo do processo, no último segundo (None = nenhum quadro).
    pub fn fps(&self, pid: u32) -> Option<f32> {
        let freq = qpc_freq();
        let now = qpc_now();
        let map = presents().lock().ok()?;
        let q = map.get(&pid)?;
        let n = q.iter().filter(|t| now - **t <= freq).count();
        (n > 0).then_some(n as f32)
    }
}

impl Drop for Fps {
    fn drop(&mut self) {
        let _ = self.session;
        stop_session();
        if let Ok(mut m) = presents().lock() {
            m.clear();
        }
    }
}

/// Pede a permissão uma vez (abre o pedido de administrador do Windows): coloca o
/// usuário no grupo "Usuários de log de desempenho". Vale depois de sair e entrar.
pub fn request_permission() {
    let user = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
    let cmd = format!("-NoProfile -WindowStyle Hidden -Command \"Add-LocalGroupMember -SID 'S-1-5-32-559' -Member '{user}' -ErrorAction SilentlyContinue\"");
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, windows::core::w!("runas"), windows::core::w!("powershell.exe"), &HSTRING::from(cmd), PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_HIDE);
    }
}
