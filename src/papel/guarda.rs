//! O lado da ilha: guarda o `Estado` na memória, grava, abre e vigia o processo `--papel`.

use std::collections::BTreeMap;
use std::os::windows::io::{AsHandle, AsRawHandle};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE};
use windows::Win32::System::Threading::{SetPriorityClass, WaitForSingleObject, BELOW_NORMAL_PRIORITY_CLASS, INFINITE, NORMAL_PRIORITY_CLASS};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetSystemMetrics, GetWindowThreadProcessId, PostMessageW, SM_SHUTTINGDOWN, WM_CLOSE};

use super::camada;
use super::modelo::{self, Estado};
use super::motor::{WM_PAPEL, WM_RELER};

/// `WM_PAPEL` que a própria guarda manda à ilha: parei depois de duas quedas.
const PAREI: usize = 4;
const TITULO: &str = "Papel de parede";

#[derive(Clone, PartialEq, Debug)]
pub enum SituacaoMotor {
    Desligado,
    Rodando,
    Ocupado,
    ComProblema(String),
}

struct Guarda {
    estado: Estado,
    situacao: SituacaoMotor,
    quedas: Vec<u64>,
    filho: Option<Child>,
    ilha: isize,
    /// Pedido de abrir o motor, gasto na próxima sincronização.
    abrir: bool,
    /// Fechar o motor vivo antes (o `WM_RELER` não repete um arquivo que falhou igual).
    reabrir: bool,
    sujo: bool,
    gravando: bool,
    gravado_em: Option<Instant>,
    saindo: bool,
    /// Não deu para ler o `estado.json`: copiar para o lado antes de gravar por cima.
    guardar_antes: bool,
    falhas_de_gravacao: u8,
}

static GUARDA: OnceLock<Mutex<Guarda>> = OnceLock::new();
/// Uma gravação por vez, sem segurar a `GUARDA` durante o disco.
static DISCO: Mutex<()> = Mutex::new(());

fn guarda() -> MutexGuard<'static, Guarda> {
    GUARDA.get_or_init(|| Mutex::new(Guarda::ler(&modelo::pasta()))).lock().unwrap_or_else(|e| e.into_inner())
}

/// Instantes em segundos. Devolve as quedas do último minuto (com esta) e se vale reabrir.
pub fn depois_da_queda(antes: &[u64], agora: u64) -> (Vec<u64>, bool) {
    let mut q: Vec<u64> = antes.iter().copied().filter(|&t| agora.saturating_sub(t) < 60).collect();
    q.push(agora);
    let reabrir = q.len() < 2;
    (q, reabrir)
}

impl Guarda {
    /// Um arquivo preso por instantes (antivírus, backup) não pode virar o padrão e ser gravado por cima.
    fn ler(dir: &Path) -> Self {
        for _ in 0..4 {
            match modelo::tentar_ler_estado(dir) {
                Ok(e) => return Guarda::novo(e),
                Err(e) => crate::log(&format!("papel: não consegui ler estado.json ({e})")),
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Guarda { guardar_antes: true, ..Guarda::novo(Estado::default()) }
    }

    fn limpar_problemas_em_uso(&mut self) {
        for p in self.estado.monitores.values() {
            self.estado.problemas.remove(p);
        }
    }

    fn novo(estado: Estado) -> Self {
        Guarda { estado, situacao: SituacaoMotor::Desligado, quedas: Vec::new(), filho: None, ilha: 0, abrir: false, reabrir: false, sujo: false, gravando: false, gravado_em: None, saindo: false, guardar_antes: false, falhas_de_gravacao: 0 }
    }

    fn mudar(&mut self, f: impl FnOnce(&mut Estado)) {
        let antes = (self.estado.ligado, self.estado.monitores.clone());
        f(&mut self.estado);
        let ligado = self.estado.ligado;
        if ligado && !antes.0 {
            self.quedas.clear();
            self.limpar_problemas_em_uso();
        }
        let escolheu = (ligado, &self.estado.monitores) != (antes.0, &antes.1);
        // parado por ocupação ou defeito: mexer num controle deslizante não fica reabrindo
        self.abrir = ligado && (self.abrir || escolheu || matches!(self.situacao, SituacaoMotor::Desligado | SituacaoMotor::Rodando));
        // desligado e sem nenhum papel marcado em uso: o aviso de defeito não tem mais do que falar
        let resolvido = !ligado && matches!(self.situacao, SituacaoMotor::ComProblema(_)) && !self.estado.monitores.values().any(|p| self.estado.problemas.contains(p));
        if antes.0 && !ligado || resolvido {
            self.situacao = SituacaoMotor::Desligado;
        }
    }

    fn tentar_de_novo(&mut self) {
        self.limpar_problemas_em_uso();
        self.estado.ligado = true;
        self.quedas.clear();
        self.situacao = SituacaoMotor::Desligado;
        (self.abrir, self.reabrir) = (true, true);
    }

    /// O motor terminou sozinho. `true` = duas quedas: desliguei e marquei o papel.
    fn saiu(&mut self, codigo: Option<i32>, agora: u64, do_motor: &[String], monitores: &[String], desligando: bool) -> bool {
        // desligar ou sair do Windows mata o motor: não é defeito do papel
        if desligando {
            return false;
        }
        match codigo {
            Some(0) => self.situacao = SituacaoMotor::Desligado,
            Some(3) => self.situacao = SituacaoMotor::Ocupado,
            _ => {
                let (quedas, reabrir) = depois_da_queda(&self.quedas, agora);
                self.quedas = quedas;
                if reabrir {
                    self.abrir = self.estado.geral.reabrir;
                    self.situacao = SituacaoMotor::ComProblema("o papel de parede fechou sozinho".into());
                    return false;
                }
                let e = &mut self.estado;
                let papel = |m: &String| e.monitores.get(m).cloned();
                let mut culpados: Vec<String> = do_motor.iter().filter_map(papel).collect();
                if culpados.is_empty() {
                    culpados.extend(monitores.iter().filter_map(papel).find(|p| !e.problemas.contains(p)));
                }
                e.problemas.extend(culpados);
                e.ligado = false;
                self.situacao = SituacaoMotor::ComProblema("o papel de parede caiu duas vezes em um minuto".into());
                return true;
            }
        }
        false
    }

    /// Mensagem `WM_PAPEL`; devolve o aviso (título, detalhe) a mostrar na ilha.
    fn aviso(&mut self, o_que: usize, erro: Option<String>) -> Option<(String, String)> {
        let (situacao, texto) = match o_que {
            1 => {
                let e = erro.unwrap_or_else(|| "não consegui mostrar o papel".into());
                (SituacaoMotor::ComProblema(e.clone()), e)
            }
            2 => (SituacaoMotor::Ocupado, "Outro programa já está desenhando atrás dos ícones".into()),
            3 => {
                // o que ainda consta no motor.json é de outro monitor
                self.situacao = erro.map_or(SituacaoMotor::Rodando, SituacaoMotor::ComProblema);
                return None;
            }
            PAREI => return Some((TITULO.into(), "Caiu duas vezes em um minuto e foi desligado".into())),
            _ => return None,
        };
        self.situacao = situacao;
        Some((TITULO.into(), texto))
    }
}

/// No arranque da ilha: abre o motor se o papel está ligado e é para vir junto.
pub fn iniciar(hwnd_ilha: isize) {
    let mut g = guarda();
    (g.ilha, g.saindo) = (hwnd_ilha, false);
    // download interrompido da última vez (a pasta pode ter muitos itens: fora da interface)
    std::thread::spawn(|| super::catalogo::limpar_sobras(&modelo::pasta()));
    if g.estado.ligado && g.estado.geral.com_a_ilha {
        g.abrir = true;
        agendar(g);
    } else {
        // não veio junto: o rótulo, o botão e os controles tratam como desligado
        g.estado.ligado = false;
    }
}

/// Muda o estado; a gravação (no máximo a cada 100 ms) e o aviso ao motor saem por outra thread.
/// `f` não pode chamar nada da guarda.
pub fn mudar(f: impl FnOnce(&mut Estado)) {
    let mut g = guarda();
    g.mudar(f);
    agendar(g);
}

/// "Tentar de novo": limpa o problema dos papéis em uso e abre um motor novo, mesmo sem nada ter mudado.
pub fn tentar_de_novo() {
    let mut g = guarda();
    g.tentar_de_novo();
    agendar(g);
}

pub fn estado() -> Estado {
    guarda().estado.clone()
}

pub fn situacao() -> SituacaoMotor {
    guarda().situacao.clone()
}

/// Para a ilha ao receber `WM_PAPEL`.
pub fn aviso(o_que: usize, monitor: usize) -> Option<(String, String)> {
    let erro = match o_que {
        1 => camada::monitores().get(monitor).and_then(|(id, _)| problemas_do_motor().remove(id)),
        3 => problemas_do_motor().into_values().next(),
        _ => None,
    };
    guarda().aviso(o_que, erro)
}

/// Ao sair da ilha (e antes de trocar o exe): fecha o nosso motor, em no máximo ~2 s, e grava o que falta.
pub fn encerrar() {
    let filho = {
        let mut g = guarda();
        g.saindo = true;
        g.filho.take()
    };
    if let Some(f) = filho {
        fechar(f);
    }
    gravar();
}

fn problemas_do_motor() -> BTreeMap<String, String> {
    std::fs::read(modelo::pasta().join("motor.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn agendar(mut g: MutexGuard<'static, Guarda>) {
    g.sujo = true;
    if g.gravando {
        return;
    }
    g.gravando = true;
    drop(g);
    let _ = std::thread::Builder::new().name("papel-guarda".into()).spawn(|| loop {
        let espera = guarda().gravado_em.map(|t| Duration::from_millis(100).saturating_sub(t.elapsed()));
        std::thread::sleep(espera.unwrap_or_default());
        if !gravar() {
            break;
        }
        sincronizar();
    });
}

/// Grava o que estiver pendente; `false` (e o escritor termina) se não havia nada.
fn gravar() -> bool {
    let _disco = DISCO.lock().unwrap_or_else(|e| e.into_inner());
    let (estado, guardar_antes) = {
        let mut g = guarda();
        if !g.sujo {
            g.gravando = false;
            return false;
        }
        (g.sujo, g.gravado_em) = (false, Some(Instant::now()));
        (g.estado.clone(), g.guardar_antes)
    };
    let dir = modelo::pasta();
    // sem a cópia não grava: o que está no disco é a única versão das escolhas
    let r = if guardar_antes { std::fs::copy(dir.join("estado.json"), dir.join("estado.json.antes")).map(|_| guarda().guardar_antes = false) } else { Ok(()) };
    if let Err(e) = r.and_then(|()| modelo::gravar_estado(&dir, &estado)) {
        crate::log(&format!("papel: não gravei estado.json ({e})"));
        let mut g = guarda();
        g.falhas_de_gravacao += 1;
        // poucas novas tentativas; a próxima mudança tenta outra vez de qualquer jeito
        g.sujo |= g.falhas_de_gravacao < 5;
    } else {
        guarda().falhas_de_gravacao = 0;
    }
    true
}

/// Deixa o processo de acordo com o estado já gravado.
fn sincronizar() {
    let mut g = guarda();
    let abrir = std::mem::take(&mut g.abrir);
    if std::mem::take(&mut g.reabrir) {
        // fechado por nós: a vigia não conta como queda, porque o filho já saiu da `GUARDA`
        if let Some(f) = g.filho.take() {
            drop(g);
            fechar(f);
            g = guarda();
        }
    }
    if g.saindo {
        return;
    }
    let prioridade = if g.estado.geral.prioridade_baixa { BELOW_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS };
    if !g.estado.ligado {
        if let Some(f) = g.filho.take() {
            drop(g);
            fechar(f);
        }
    } else if let Some(f) = &g.filho {
        unsafe {
            let _ = SetPriorityClass(HANDLE(f.as_raw_handle() as _), prioridade);
            if let Some(h) = janela_do_motor(f.id()) {
                let _ = PostMessageW(h, WM_RELER, WPARAM(0), LPARAM(0));
            }
        }
    } else if abrir {
        // criar processo demora (antivírus): fora do lock, que a thread da ilha também usa
        let ilha = g.ilha;
        drop(g);
        let novo = lancar(ilha, prioridade.0);
        let r = novo.and_then(|mut f| {
            let mut g = guarda();
            if g.saindo || !g.estado.ligado {
                drop(g);
                fechar(f);
                return Ok(());
            }
            // com o lock: a vigia só procura o filho depois que ele está guardado
            match vigiar(&f) {
                Ok(()) => {
                    (g.filho, g.situacao) = (Some(f), SituacaoMotor::Rodando);
                    Ok(())
                }
                Err(e) => {
                    matar(&mut f);
                    Err(e)
                }
            }
        });
        if let Err(e) = r {
            crate::log(&format!("papel: não abri o motor ({e})"));
            guarda().situacao = SituacaoMotor::ComProblema("não consegui abrir o motor".into());
        }
    }
}

fn lancar(ilha: isize, prioridade: u32) -> std::io::Result<Child> {
    let exe = std::env::current_exe()?;
    // no teste o exe atual é o dos testes, e a pasta de configuração não vem do ambiente
    #[cfg(test)]
    let exe = std::env::var_os("ILHOTA_MOTOR_EXE").map_or(exe, Into::into);
    let mut c = Command::new(exe);
    c.args(["--papel", &std::process::id().to_string(), &ilha.to_string()]).creation_flags(prioridade);
    #[cfg(test)]
    c.env("ILHOTA_DIR", crate::platform::config_dir());
    c.spawn().inspect(no_job)
}

fn vigiar(filho: &Child) -> std::io::Result<()> {
    let (alca, pid) = (filho.as_handle().try_clone_to_owned()?, filho.id());
    std::thread::Builder::new().name("papel-vigia".into()).spawn(move || {
        unsafe { WaitForSingleObject(HANDLE(alca.as_raw_handle() as _), INFINITE) };
        terminou(pid);
    })?;
    Ok(())
}

fn terminou(pid: u32) {
    let do_motor: Vec<String> = problemas_do_motor().into_keys().collect();
    let monitores: Vec<String> = camada::monitores().into_iter().map(|(id, _)| id).collect();
    let mut g = guarda();
    // fechado por nós (ou já trocado): não é com esta vigia
    if g.filho.as_ref().map(Child::id) != Some(pid) {
        return;
    }
    let codigo = g.filho.take().and_then(|mut f| f.wait().ok()).and_then(|s| s.code());
    let desligando = unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0;
    crate::log(&format!("papel: o motor saiu (código {codigo:?})"));
    let agora = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
    if g.saiu(codigo, agora, &do_motor, &monitores, desligando) {
        unsafe {
            let _ = PostMessageW(HWND(g.ilha as _), WM_PAPEL, WPARAM(PAREI), LPARAM(0));
        }
    }
    agendar(g);
}

/// A janela de controle do NOSSO motor (pode haver outros na máquina).
fn janela_do_motor(pid: u32) -> Option<HWND> {
    let mut h = HWND::default();
    loop {
        h = unsafe { FindWindowExW(None, h, w!("IlhotaPapelControle"), None) }.ok().filter(|h| !h.is_invalid())?;
        let mut dono = 0;
        unsafe { GetWindowThreadProcessId(h, Some(&mut dono)) };
        if dono == pid {
            return Some(h);
        }
    }
}

/// Mata e espera ~1 s: um processo preso no driver não pode prender quem chamou.
pub fn matar(f: &mut Child) {
    let _ = f.kill();
    for _ in 0..20 {
        if !matches!(f.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Põe um filho nosso (motor, prévia, foto) num job: se este processo morrer, ele morre junto
/// e não fica segurando o exe na atualização.
pub fn no_job(f: &Child) {
    static JOB: OnceLock<Option<isize>> = OnceLock::new();
    let job = JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(None, None).ok()?;
        let mut i = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &i as *const _ as _, std::mem::size_of_val(&i) as u32).ok()?;
        Some(job.0 as isize)
    });
    let ok = job.is_some_and(|j| unsafe { AssignProcessToJobObject(HANDLE(j as _), HANDLE(f.as_raw_handle() as _)) }.is_ok());
    if !ok {
        crate::log("papel: não pus o processo no job");
    }
}

fn fechar(mut f: Child) {
    for _ in 0..20 {
        if let Some(h) = janela_do_motor(f.id()) {
            unsafe {
                let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        if !matches!(f.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    matar(&mut f);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ligada() -> Guarda {
        let monitores = BTreeMap::from([("a".to_string(), "chuva".to_string()), ("b".to_string(), "neve".to_string())]);
        Guarda::novo(Estado { ligado: true, monitores, ..Default::default() })
    }

    fn mons() -> Vec<String> {
        vec!["a".into(), "b".into()]
    }

    #[test]
    fn uma_queda_reabre() {
        assert_eq!(depois_da_queda(&[], 100), (vec![100], true));
        let mut g = ligada();
        assert!(!g.saiu(Some(1), 100, &[], &mons(), false));
        assert!(g.abrir && g.estado.ligado && g.estado.problemas.is_empty());
    }

    #[test]
    fn duas_em_um_minuto_param() {
        assert_eq!(depois_da_queda(&[100], 159), (vec![100, 159], false));
        let mut g = ligada();
        g.saiu(Some(4), 100, &[], &mons(), false);
        g.abrir = false;
        assert!(g.saiu(Some(5), 130, &[], &mons(), false));
        assert!(!g.estado.ligado && !g.abrir);
        assert_eq!(g.estado.problemas.iter().collect::<Vec<_>>(), ["chuva"]); // o do primeiro monitor
        assert!(matches!(g.situacao, SituacaoMotor::ComProblema(_)));
        // com o motor.json apontando um monitor, a culpa é dele
        let mut g = ligada();
        g.quedas = vec![100];
        g.saiu(None, 101, &["b".into()], &mons(), false);
        assert_eq!(g.estado.problemas.iter().collect::<Vec<_>>(), ["neve"]);
    }

    #[test]
    fn duas_em_dois_minutos_reabrem() {
        assert_eq!(depois_da_queda(&[100], 220), (vec![220], true));
        let mut g = ligada();
        g.saiu(Some(1), 100, &[], &mons(), false);
        assert!(!g.saiu(Some(1), 220, &[], &mons(), false));
        assert!(g.abrir && g.estado.ligado);
    }

    #[test]
    fn tentar_de_novo_limpa_so_os_em_uso() {
        let mut g = ligada();
        g.saiu(Some(1), 100, &[], &mons(), false);
        g.saiu(Some(1), 101, &[], &mons(), false);
        g.estado.problemas.insert("outro".into());
        g.tentar_de_novo();
        assert!(g.estado.ligado && g.abrir && g.reabrir && g.quedas.is_empty());
        assert_eq!(g.estado.problemas.iter().collect::<Vec<_>>(), ["outro"]);
    }

    #[test]
    fn politicas_de_queda_e_de_religar() {
        // desligando o Windows, nada conta
        let mut g = ligada();
        for t in [100, 101] {
            assert!(!g.saiu(Some(1), t, &[], &mons(), true));
        }
        assert!(g.quedas.is_empty() && g.estado.ligado && g.estado.problemas.is_empty());
        // sem culpado no motor.json, pula quem já está marcado
        g.quedas = vec![100];
        g.estado.problemas.insert("chuva".into());
        g.saiu(Some(1), 101, &[], &mons(), false);
        assert!(g.estado.problemas.contains("neve"));
        // religar limpa o problema dos papéis em uso
        g.mudar(|e| e.ligado = true);
        assert!(g.estado.problemas.is_empty());
    }

    #[test]
    fn remover_o_papel_com_defeito_tira_o_aviso() {
        let mut g = ligada();
        g.saiu(Some(1), 100, &[], &mons(), false);
        g.saiu(Some(1), 101, &[], &mons(), false);
        g.mudar(|e| e.geral.volume = 0.1);
        assert!(matches!(g.situacao, SituacaoMotor::ComProblema(_)));
        g.mudar(|e| {
            e.monitores.remove("a");
            e.problemas.remove("chuva");
        });
        assert_eq!(g.situacao, SituacaoMotor::Desligado);
    }

    #[test]
    fn codigo_3_nao_conta_como_queda() {
        let mut g = ligada();
        for t in [100, 101] {
            assert!(!g.saiu(Some(3), t, &[], &mons(), false));
        }
        assert!(g.quedas.is_empty() && !g.abrir && g.estado.ligado);
        assert_eq!(g.situacao, SituacaoMotor::Ocupado);
        g.mudar(|e| e.geral.volume = 0.1);
        assert!(!g.abrir);
        g.mudar(|e| {
            e.monitores.remove("b");
        });
        assert!(g.abrir);
    }

    #[test]
    fn arquivo_sumido_nao_conta_como_queda() {
        let mut g = ligada();
        for _ in 0..3 {
            let a = g.aviso(1, Some("arquivo não encontrado".into())).unwrap();
            assert_eq!(a.1, "arquivo não encontrado");
        }
        assert!(g.quedas.is_empty() && g.estado.ligado && g.estado.problemas.is_empty());
        assert_eq!(g.situacao, SituacaoMotor::ComProblema("arquivo não encontrado".into()));
    }

    #[test]
    fn problema_sobrevive_ao_reinicio() {
        let d = std::env::temp_dir().join(format!("ilhota-guarda-{}", std::process::id()));
        let mut g = ligada();
        g.saiu(Some(1), 100, &[], &mons(), false);
        g.saiu(Some(1), 101, &[], &mons(), false);
        modelo::gravar_estado(&d, &g.estado).unwrap();
        let e = modelo::ler_estado(&d);
        assert!(!e.ligado && e.problemas.contains("chuva"));
        let _ = std::fs::remove_dir_all(&d);
    }

    fn esperar(o_que: &str, f: impl Fn() -> bool) {
        for _ in 0..100 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("não aconteceu: {o_que}");
    }

    fn pid() -> Option<u32> {
        guarda().filho.as_ref().map(Child::id)
    }

    fn vivo(pid: u32) -> bool {
        janela_do_motor(pid).is_some()
    }

    fn matar() {
        guarda().filho.as_mut().unwrap().kill().unwrap();
    }

    /// Processo de verdade, sem segunda ilha e sem tocar no desktop (o monitor "a" não existe).
    #[test]
    #[ignore = "precisa de ILHOTA_MOTOR_EXE"]
    fn vigia_de_verdade() {
        let Some(_) = std::env::var_os("ILHOTA_MOTOR_EXE") else { return };
        mudar(|e| *e = Estado { ligado: true, monitores: BTreeMap::from([("a".to_string(), "chuva".to_string())]), ..Default::default() });
        esperar("abrir", || pid().is_some_and(vivo));
        let antigo = pid().unwrap();
        mudar(|e| e.geral.volume = 0.1);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(pid(), Some(antigo), "mudar não reabre");
        // com o motor vivo e nada mudado, "Tentar de novo" troca o processo
        tentar_de_novo();
        esperar("trocar de motor", || pid().is_some_and(|p| p != antigo && vivo(p)));
        assert!(!vivo(antigo) && guarda().quedas.is_empty());
        let primeiro = pid().unwrap();
        matar();
        esperar("reabrir", || pid().is_some_and(|p| p != primeiro && vivo(p)));
        let segundo = pid().unwrap();
        matar();
        esperar("parar", || !estado().ligado);
        std::thread::sleep(Duration::from_millis(500));
        assert!(pid().is_none() && !vivo(segundo));
        mudar(|e| e.ligado = true);
        esperar("ligar de novo", || pid().is_some_and(vivo));
        let terceiro = pid().unwrap();
        mudar(|e| e.ligado = false);
        esperar("desligar", || pid().is_none() && !vivo(terceiro));
        mudar(|e| e.ligado = true);
        esperar("ligar outra vez", || pid().is_some_and(vivo));
        let quarto = pid().unwrap();
        mudar(|e| e.geral.volume = 0.7);
        let antes = Instant::now();
        encerrar();
        assert!(antes.elapsed() < Duration::from_millis(1500), "saiu pelo WM_CLOSE: {:?}", antes.elapsed());
        assert!(!vivo(quarto));
        assert_eq!(modelo::ler_estado(&modelo::pasta()).geral.volume, 0.7);
    }
}
