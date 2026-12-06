//! Quedas: todo pânico (e, no Windows, todo erro nativo sem tratamento) vira uma linha
//! em ilhota.log, e a ilha se reabre sozinha.
//!
//! Na versão final `panic = "abort"`: o processo morre logo depois do gancho, então
//! a nova Ilhota precisa ser lançada de dentro dele. Ela espera a velha sumir
//! (`--depois-da-queda <pid>`) e segue o começo normal (o mutex já estará livre).
//! Só a ilha (a instância que ficou com o mutex) reabre; comandos de linha nunca.
//! Várias quedas seguidas (3 em 10 min) param de reabrir, para não virar um laço.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Argumento escondido da Ilhota lançada depois de uma queda.
pub const DEPOIS: &str = "--depois-da-queda";
/// Junto com `DEPOIS`: só espera a velha sair, registra e fecha (teste).
const SO_TESTE: &str = "--so-teste";
/// Cai de propósito numa thread (teste, sem abrir a ilha).
const TESTAR: &str = "--testar-queda";

/// Quedas guardadas em quedas.txt.
const GUARDA: usize = 10;
/// Janela e limite da proteção contra laço de quedas.
const JANELA_S: u64 = 10 * 60;
const LIMITE: usize = 3;

/// Este processo é a ilha (pegou o mutex): pode reabrir se cair.
static ILHA: AtomicBool = AtomicBool::new(false);
/// Fechando de propósito (menu, instalador, fim da sessão): queda agora não reabre.
static SAINDO: AtomicBool = AtomicBool::new(false);
/// Modo de teste: reabre só para registrar e sair.
static TESTE: AtomicBool = AtomicBool::new(false);
/// Já tratou uma queda (pânicos em várias threads de uma vez reabrem uma vez só).
static TRATADA: AtomicBool = AtomicBool::new(false);
/// Esta Ilhota foi aberta depois de uma queda (mostra um aviso).
static REABERTA: AtomicBool = AtomicBool::new(false);

/// Começo dos dois `main`: instala o gancho e trata os argumentos de queda.
/// Devolve `true` quando o processo deve sair já.
pub fn comecar(args: &[String]) -> bool {
    instalar();
    match args.get(1).map(String::as_str) {
        Some(TESTAR) => {
            testar();
            true
        }
        Some(DEPOIS) => {
            let (pid, teste) = ler_args(args);
            if let Some(pid) = pid {
                esperar_sair(pid, Duration::from_secs(10));
            }
            if teste {
                crate::log("QUEDA: reabri depois da queda (teste)");
                return true;
            }
            crate::log("QUEDA: reabrindo a ilha depois da queda");
            REABERTA.store(true, Ordering::Relaxed);
            false
        }
        _ => false,
    }
}

/// A ilha começou (pegou o mutex / a vaga de instância única).
pub fn marcar_ilha() {
    ILHA.store(true, Ordering::Relaxed);
}

/// Fechamento de propósito: daqui em diante uma queda não reabre.
pub fn saindo() {
    SAINDO.store(true, Ordering::Relaxed);
}

/// Aberta depois de uma queda?
pub fn reaberta() -> bool {
    REABERTA.load(Ordering::Relaxed)
}

fn instalar() {
    let anterior = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // nada aqui pode entrar em pânico nem pegar trava do código que caiu
        let payload = info.payload();
        let msg = payload.downcast_ref::<&str>().copied().or_else(|| payload.downcast_ref::<String>().map(String::as_str)).unwrap_or("(sem mensagem)");
        let onde = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_else(|| "?".into());
        let t = std::thread::current();
        let nome = t.name().unwrap_or("sem nome");
        registrar(&format!("QUEDA: pânico na thread '{nome}' em {onde}: {msg}"));
        // com "abort" (versão final) o processo morre já; com "unwind" só a thread morre,
        // então lá só reabre no teste (que sai sozinho depois)
        if cfg!(panic = "abort") || TESTE.load(Ordering::Relaxed) {
            talvez_reabrir();
        }
        anterior(info);
    }));
    #[cfg(windows)]
    unsafe {
        nativo::instalar();
    }
}

/// Linha no ilhota.log sem nunca entrar em pânico (o `crate::log` usa `eprintln!`).
fn registrar(msg: &str) {
    let _ = std::fs::create_dir_all(crate::config::dir());
    crate::log_arquivo(msg);
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{msg}");
}

fn talvez_reabrir() {
    if !ILHA.load(Ordering::Relaxed) || SAINDO.load(Ordering::Relaxed) || TRATADA.swap(true, Ordering::SeqCst) {
        return;
    }
    let path = crate::config::dir().join("quedas.txt");
    let antes = ler_quedas(&std::fs::read_to_string(&path).unwrap_or_default());
    let (lista, ok) = decidir(&antes, agora_unix());
    let _ = std::fs::write(&path, lista.iter().map(|t| format!("{t}\n")).collect::<String>());
    if !ok {
        registrar("QUEDA: muitas quedas seguidas; não vou reabrir sozinha");
        return;
    }
    match relancar() {
        Ok(pid) => registrar(&format!("QUEDA: abri uma Ilhota nova (pid {pid}) para continuar")),
        Err(e) => registrar(&format!("QUEDA: não consegui reabrir: {e}")),
    }
}

fn relancar() -> std::io::Result<u32> {
    let exe = std::env::current_exe()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg(DEPOIS).arg(std::process::id().to_string());
    if TESTE.load(Ordering::Relaxed) {
        cmd.arg(SO_TESTE);
    }
    // nada herdado: a nova não pode prender o console/pipe de quem abriu a velha
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
    }
    cmd.spawn().map(|c| c.id())
}

/// `--testar-queda`: finge ser a ilha (sem abrir nada) e cai numa thread "teste".
fn testar() {
    TESTE.store(true, Ordering::Relaxed);
    marcar_ilha();
    registrar("QUEDA: teste: vou cair de propósito");
    if let Ok(h) = std::thread::Builder::new().name("teste".into()).spawn(|| panic!("queda de teste")) {
        let _ = h.join();
    }
}

fn agora_unix() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// quedas.txt: um horário unix por linha; o que não for número é ignorado.
fn ler_quedas(txt: &str) -> Vec<u64> {
    txt.lines().filter_map(|l| l.trim().parse().ok()).collect()
}

/// Soma a queda de agora, guarda só as últimas e diz se ainda pode reabrir
/// (menos de `LIMITE` quedas, contando esta, nos últimos `JANELA_S`).
fn decidir(antes: &[u64], agora: u64) -> (Vec<u64>, bool) {
    let mut lista = antes.to_vec();
    lista.push(agora);
    let corte = lista.len().saturating_sub(GUARDA);
    lista.drain(..corte);
    let recentes = lista.iter().filter(|&&t| t <= agora && agora - t < JANELA_S).count();
    (lista, recentes < LIMITE)
}

/// `--depois-da-queda <pid> [--so-teste]`.
fn ler_args(args: &[String]) -> (Option<u32>, bool) {
    let pid = args.get(2).and_then(|s| s.parse().ok());
    (pid, args.iter().skip(2).any(|a| a == SO_TESTE))
}

/// Espera o processo velho sumir (até `limite`).
#[cfg(windows)]
fn esperar_sair(pid: u32, limite: Duration) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
    unsafe {
        // não abre: já saiu
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            let _ = WaitForSingleObject(h, limite.as_millis() as u32);
            let _ = CloseHandle(h);
        }
    }
}

#[cfg(not(windows))]
fn esperar_sair(pid: u32, limite: Duration) {
    let fim = std::time::Instant::now() + limite;
    while vivo(pid) && std::time::Instant::now() < fim {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Linux: o processo existe e não é zumbi. A instância única usa o mesmo critério,
/// senão a reaberta veria a velha (zumbi) como "já aberta" e sairia.
#[cfg(not(windows))]
pub fn vivo(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| estado_stat(&s)).is_some_and(|c| c != 'Z' && c != 'X')
}

/// Letra do estado em /proc/<pid>/stat (vem depois do nome entre parênteses).
#[cfg_attr(windows, allow(dead_code))]
fn estado_stat(stat: &str) -> Option<char> {
    stat.rfind(')').and_then(|i| stat[i + 1..].trim_start().chars().next())
}

/// Windows: erros nativos (acesso inválido em código `unsafe`/FFI) que ninguém tratou.
/// O "abort" do Rust usa `__fastfail`, que pula este filtro; os pânicos o gancho já pega.
#[cfg(windows)]
mod nativo {
    use std::ffi::c_void;

    // declarado aqui para não precisar da feature Win32_System_Kernel (só por causa do CONTEXT)
    #[repr(C)]
    struct ExceptionRecord {
        code: u32,
        flags: u32,
        record: *mut ExceptionRecord,
        address: *mut c_void,
        nparams: u32,
        info: [usize; 15],
    }

    #[repr(C)]
    struct ExceptionPointers {
        record: *const ExceptionRecord,
        context: *const c_void,
    }

    type Filtro = Option<unsafe extern "system" fn(*const ExceptionPointers) -> i32>;

    #[link(name = "kernel32")]
    extern "system" {
        fn SetUnhandledExceptionFilter(filtro: Filtro) -> Filtro;
    }

    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

    pub unsafe fn instalar() {
        let _ = SetUnhandledExceptionFilter(Some(filtro));
    }

    unsafe extern "system" fn filtro(p: *const ExceptionPointers) -> i32 {
        let rec = if p.is_null() { std::ptr::null() } else { (*p).record };
        let (code, addr) = if rec.is_null() { (0, 0) } else { ((*rec).code, (*rec).address as usize) };
        super::registrar(&format!("QUEDA: erro nativo 0x{code:08X} em 0x{addr:X}{}", modulo(addr)));
        super::talvez_reabrir();
        EXCEPTION_CONTINUE_SEARCH
    }

    /// " (ilhota.exe+0x1234)" do módulo que tem o endereço, se der.
    unsafe fn modulo(addr: usize) -> String {
        use windows::core::PCWSTR;
        use windows::Win32::Foundation::HMODULE;
        use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};
        if addr == 0 {
            return String::new();
        }
        let mut m = HMODULE::default();
        if GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR(addr as *const u16), &mut m).is_err() {
            return String::new();
        }
        let mut buf = [0u16; 260];
        let n = GetModuleFileNameW(m, &mut buf) as usize;
        let caminho = String::from_utf16_lossy(&buf[..n.min(buf.len())]);
        let nome = caminho.rsplit(['\\', '/']).next().unwrap_or("?");
        format!(" ({nome}+0x{:X})", addr.wrapping_sub(m.0 as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laco_de_quedas() {
        let agora = 1_000_000;
        // primeira e segunda reabrem; a terceira em 10 min não
        let (l, ok) = decidir(&[], agora);
        assert_eq!((l, ok), (vec![agora], true));
        assert!(decidir(&[agora - 60], agora).1);
        assert!(!decidir(&[agora - 120, agora - 60], agora).1);
        // quedas antigas não contam
        assert!(decidir(&[agora - 3600, agora - 700, agora - 60], agora).1);
        // horário do futuro (relógio mudou) não conta
        assert!(decidir(&[agora + 5000, agora + 6000], agora).1);
        // guarda só as últimas 10
        let muitas: Vec<u64> = (0..15).map(|i| i * 10).collect();
        let (l, _) = decidir(&muitas, 5_000_000);
        assert_eq!(l.len(), GUARDA);
        assert_eq!(*l.last().unwrap(), 5_000_000);
        assert_eq!(l[0], 60);
    }

    #[test]
    fn arquivo_de_quedas() {
        assert_eq!(ler_quedas("10\n 20 \nlixo\n\n30"), vec![10, 20, 30]);
        assert!(ler_quedas("").is_empty());
    }

    #[test]
    fn argumentos() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(ler_args(&a(&["ilhota", DEPOIS, "123"])), (Some(123), false));
        assert_eq!(ler_args(&a(&["ilhota", DEPOIS, "123", SO_TESTE])), (Some(123), true));
        assert_eq!(ler_args(&a(&["ilhota", DEPOIS])), (None, false));
        assert_eq!(ler_args(&a(&["ilhota", DEPOIS, "x"])), (None, false));
    }

    #[test]
    fn estado_do_proc() {
        assert_eq!(estado_stat("1234 (ilhota) S 1 2 3"), Some('S'));
        assert_eq!(estado_stat("1234 (nome (com) parênteses) Z 1"), Some('Z'));
        assert_eq!(estado_stat("lixo"), None);
    }
}
