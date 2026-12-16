//! Um processo por vez: a ficha do painel lateral (só consulta) e as ações
//! (finalizar fica em `coleta::encerrar`). Toda ação confere o nome do exe antes,
//! porque o PID pode ter sido reaproveitado.

use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, BOOL, HANDLE, HWND, LPARAM, TRUE};
use windows::Win32::Security::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[link(name = "ntdll")]
extern "system" {
    fn NtQueryInformationProcess(h: HANDLE, classe: u32, info: *mut core::ffi::c_void, tam: u32, usado: *mut u32) -> i32;
    fn NtSuspendProcess(h: HANDLE) -> i32;
    fn NtResumeProcess(h: HANDLE) -> i32;
}

/// O que o painel lateral mostra além da amostra. `None`/vazio = sem permissão.
#[derive(Clone, Debug, Default)]
pub struct Detalhes {
    /// Do arquivo; quem chama lê uma vez por processo (`empresa`).
    pub empresa: String,
    /// FILETIME da criação: com o PID, diz de quem é a ficha.
    pub criado: i64,
    /// Data e hora locais em que começou.
    pub inicio: String,
    pub rodando_s: u64,
    pub usuario: String,
    pub integridade: Option<&'static str>,
    pub arquitetura: Option<&'static str>,
    /// Classe de prioridade do Windows.
    pub prioridade: Option<u32>,
    pub prio_es: Option<u32>,
    pub prio_memoria: Option<u32>,
    pub eficiencia: bool,
    pub linha: String,
}

/// Classes de prioridade, da maior para a menor, com o nome.
pub const PRIORIDADES: [(u32, &str); 6] = [(0x100, "Tempo real"), (0x80, "Alta"), (0x8000, "Acima do normal"), (0x20, "Normal"), (0x4000, "Abaixo do normal"), (0x40, "Baixa")];
pub const TEMPO_REAL: u32 = 0x100;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acao {
    Suspender,
    Retomar,
    Prioridade(u32),
    Eficiencia(bool),
}

struct Aberto(HANDLE);

impl Drop for Aberto {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn abrir(pid: u32, direito: PROCESS_ACCESS_RIGHTS) -> Option<Aberto> {
    unsafe { OpenProcess(direito, false, pid) }.ok().map(Aberto)
}

fn nome_de(h: &Aberto) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut n = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n) }.ok()?;
    let c = String::from_utf16_lossy(&buf[..n as usize]);
    c.rsplit('\\').next().map(str::to_string)
}

/// Estado de ProcessPowerThrottling: (controlado, ligado) para EXECUTION_SPEED.
fn estrangulado(h: HANDLE) -> bool {
    // PROCESS_POWER_THROTTLING_STATE { Version, ControlMask, StateMask }
    let mut s = [1u32, 0, 0];
    // 77 = ProcessPowerThrottlingState
    let st = unsafe { NtQueryInformationProcess(h, 77, s.as_mut_ptr() as _, 12, std::ptr::null_mut()) };
    st >= 0 && s[1] & s[2] & 1 != 0
}

/// Modo de eficiência, para a coluna de nome (a folhinha).
pub fn em_eficiencia(pid: u32) -> bool {
    abrir(pid, PROCESS_QUERY_LIMITED_INFORMATION).is_some_and(|h| estrangulado(h.0))
}

/// SID → "DOMÍNIO\usuário".
unsafe fn conta(sid: PSID) -> String {
    let mut nome = [0u16; 256];
    let mut dom = [0u16; 256];
    let (mut n, mut d) = (256u32, 256u32);
    let mut uso = SID_NAME_USE::default();
    if LookupAccountSidW(PCWSTR::null(), sid, PWSTR(nome.as_mut_ptr()), &mut n, PWSTR(dom.as_mut_ptr()), &mut d, &mut uso).is_err() {
        return String::new();
    }
    format!("{}\\{}", String::from_utf16_lossy(&dom[..d as usize]), String::from_utf16_lossy(&nome[..n as usize]))
}

unsafe fn do_token(h: HANDLE, d: &mut Detalhes) {
    let mut tok = HANDLE::default();
    if OpenProcessToken(h, TOKEN_QUERY, &mut tok).is_err() {
        return;
    }
    let tok = Aberto(tok);
    let mut buf = [0u64; 64];
    let mut n = 0u32;
    if GetTokenInformation(tok.0, TokenUser, Some(buf.as_mut_ptr() as _), 512, &mut n).is_ok() {
        d.usuario = conta((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid);
    }
    if GetTokenInformation(tok.0, TokenIntegrityLevel, Some(buf.as_mut_ptr() as _), 512, &mut n).is_ok() {
        let sid = (*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL)).Label.Sid;
        let k = *GetSidSubAuthorityCount(sid);
        if k > 0 {
            d.integridade = Some(match *GetSidSubAuthority(sid, k as u32 - 1) {
                0..=0x0FFF => "Não confiável",
                0x1000..=0x1FFF => "Baixa",
                0x2000..=0x2FFF => "Média",
                0x3000..=0x3FFF => "Alta",
                _ => "Sistema",
            });
        }
    }
}

/// CompanyName da versão do arquivo.
pub fn empresa(caminho: &str) -> String {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    if caminho.is_empty() {
        return String::new();
    }
    unsafe {
        let p = HSTRING::from(caminho);
        let n = GetFileVersionInfoSizeW(&p, None);
        let mut buf = vec![0u8; n as usize];
        if n == 0 || GetFileVersionInfoW(&p, 0, n, buf.as_mut_ptr() as _).is_err() {
            return String::new();
        }
        let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        let mut len = 0u32;
        let mut linguas = Vec::new();
        if VerQueryValueW(buf.as_ptr() as _, windows::core::w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() && len >= 4 {
            let t = std::slice::from_raw_parts(ptr as *const u16, 2);
            linguas.push(format!("{:04x}{:04x}", t[0], t[1]));
        }
        linguas.push("040904b0".into());
        for l in linguas {
            let q = HSTRING::from(format!("\\StringFileInfo\\{l}\\CompanyName"));
            if VerQueryValueW(buf.as_ptr() as _, &q, &mut ptr, &mut len).as_bool() && len > 1 {
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize));
                return s.split('\0').next().unwrap_or("").trim().to_string();
            }
        }
    }
    String::new()
}

/// FILETIME (UTC) → ("dd/mm/aaaa hh:mm:ss" local, segundos até agora).
fn inicio(criado: i64) -> (String, u64) {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
    if criado <= 0 {
        return Default::default();
    }
    let ft = FILETIME { dwLowDateTime: criado as u32, dwHighDateTime: (criado >> 32) as u32 };
    let (mut utc, mut l) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    if unsafe { FileTimeToSystemTime(&ft, &mut utc).is_err() || SystemTimeToTzSpecificLocalTime(None, &utc, &mut l).is_err() } {
        return Default::default();
    }
    // 1970 em FILETIME = 116444736000000000
    let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let ha = agora.saturating_sub((criado.saturating_sub(116_444_736_000_000_000) / 10_000_000) as u64);
    (format!("{:02}/{:02}/{} {:02}:{:02}:{:02}", l.wDay, l.wMonth, l.wYear, l.wHour, l.wMinute, l.wSecond), ha)
}

/// O que muda enquanto o processo roda: tempo, prioridades e eficiência.
pub fn atualizar(d: &mut Detalhes, pid: u32) {
    (d.inicio, d.rodando_s) = inicio(d.criado);
    let Some(h) = abrir(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return };
    unsafe {
        let classe = GetPriorityClass(h.0);
        d.prioridade = (classe != 0).then_some(classe);
        let mut es = 0u32;
        // 33 = ProcessIoPriority
        d.prio_es = (NtQueryInformationProcess(h.0, 33, &mut es as *mut u32 as _, 4, std::ptr::null_mut()) >= 0).then_some(es);
        let mut mem = 0u32;
        d.prio_memoria = GetProcessInformation(h.0, ProcessMemoryPriority, &mut mem as *mut u32 as _, 4).is_ok().then_some(mem);
        d.eficiencia = estrangulado(h.0);
    }
}

/// Só consulta; `criado` vem da amostra.
pub fn detalhes(pid: u32, criado: i64) -> Detalhes {
    let mut d = Detalhes { criado, ..Default::default() };
    atualizar(&mut d, pid);
    let Some(h) = abrir(pid, PROCESS_QUERY_LIMITED_INFORMATION) else { return d };
    unsafe {
        do_token(h.0, &mut d);
        let (mut maquina, mut nativa) = (Default::default(), Default::default());
        if IsWow64Process2(h.0, &mut maquina, Some(&mut nativa)).is_ok() {
            // máquina 0 = o processo roda na arquitetura do próprio computador
            let m = if maquina.0 == 0 { nativa.0 } else { maquina.0 };
            d.arquitetura = match m {
                0x8664 => Some("64 bits (x64)"),
                0xAA64 => Some("64 bits (ARM64)"),
                0x014C => Some("32 bits (x86)"),
                _ => None,
            };
        }
        // 60 = ProcessCommandLineInformation: UNICODE_STRING seguida do texto
        let mut buf = vec![0u64; 8192];
        if NtQueryInformationProcess(h.0, 60, buf.as_mut_ptr() as _, 65536, std::ptr::null_mut()) >= 0 {
            let len = (buf[0] & 0xffff) as usize / 2;
            let p = buf[1] as *const u16;
            if !p.is_null() && len < 32 * 1024 {
                d.linha = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            }
        }
    }
    d
}

fn uma(pid: u32, exe: &str, acao: Acao) -> bool {
    let direito = match acao {
        Acao::Suspender | Acao::Retomar => PROCESS_SUSPEND_RESUME,
        Acao::Prioridade(_) | Acao::Eficiencia(_) => PROCESS_SET_INFORMATION,
    };
    let Some(h) = abrir(pid, direito | PROCESS_QUERY_LIMITED_INFORMATION) else { return false };
    if !nome_de(&h).is_some_and(|n| n.eq_ignore_ascii_case(exe)) {
        return false;
    }
    unsafe {
        match acao {
            Acao::Suspender => NtSuspendProcess(h.0) >= 0,
            Acao::Retomar => NtResumeProcess(h.0) >= 0,
            Acao::Prioridade(c) => SetPriorityClass(h.0, PROCESS_CREATION_FLAGS(c)).is_ok(),
            Acao::Eficiencia(liga) => {
                let s = PROCESS_POWER_THROTTLING_STATE {
                    Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                    ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                    StateMask: if liga { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
                };
                let ok = SetProcessInformation(h.0, ProcessPowerThrottling, &s as *const _ as _, std::mem::size_of_val(&s) as u32).is_ok();
                // como o Gerenciador de Tarefas: eficiência também baixa a prioridade
                ok && SetPriorityClass(h.0, if liga { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }).is_ok()
            }
        }
    }
}

/// Aplica a ação a todos; devolve o aviso do primeiro que recusou.
pub fn agir(alvos: &[(u32, String)], acao: Acao) -> Option<String> {
    let mut falha = None;
    for (pid, exe) in alvos {
        if !uma(*pid, exe, acao) && falha.is_none() {
            falha = Some(format!("{exe}: não deu (precisa de administrador ou já fechou)"));
        }
    }
    falha
}

/// Restaura e traz à frente a janela principal do processo.
pub fn trazer_a_frente(pid: u32) -> Option<String> {
    struct Busca(u32, HWND);
    unsafe extern "system" fn cada(h: HWND, lp: LPARAM) -> BOOL {
        let b = &mut *(lp.0 as *mut Busca);
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let sem_dono = GetWindow(h, GW_OWNER).map(|o| o.is_invalid()).unwrap_or(true);
        if pid == b.0 && sem_dono && IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 {
            b.1 = h;
            return BOOL(0);
        }
        TRUE
    }
    let mut b = Busca(pid, HWND::default());
    unsafe {
        let _ = EnumWindows(Some(cada), LPARAM(&mut b as *mut _ as isize));
        if b.1.is_invalid() {
            return Some("Esse processo não tem janela".into());
        }
        if IsIconic(b.1).as_bool() {
            let _ = ShowWindow(b.1, SW_RESTORE);
        }
        let _ = SetForegroundWindow(b.1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tudo contra um `ping` que o próprio teste abriu.
    #[test]
    fn suspende_e_muda_prioridade_de_um_processo_do_teste() {
        let mut filho = std::process::Command::new("ping").args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let pid = filho.id();
        let alvo = vec![(pid, "ping.exe".to_string())];
        // nome diferente: nada acontece
        assert!(agir(&[(pid, "outro.exe".into())], Acao::Suspender).is_some());
        let suspendeu = agir(&alvo, Acao::Suspender);
        let suspenso = super::super::suspenso(pid);
        let retomado = agir(&alvo, Acao::Retomar);
        let baixou = agir(&alvo, Acao::Prioridade(0x4000));
        let d = detalhes(pid, 0);
        let eficiente = agir(&alvo, Acao::Eficiencia(true));
        let economico = em_eficiencia(pid);
        let _ = filho.kill();
        let _ = filho.wait();
        assert_eq!((suspendeu, retomado, baixou, eficiente), (None, None, None, None));
        assert_eq!(suspenso, Some(true));
        assert_eq!(d.prioridade, Some(0x4000));
        assert!(d.linha.contains("127.0.0.1"), "{}", d.linha);
        assert!(d.usuario.contains('\\') && d.integridade.is_some() && d.arquitetura.is_some(), "{d:?}");
        assert!(economico);
    }
}
