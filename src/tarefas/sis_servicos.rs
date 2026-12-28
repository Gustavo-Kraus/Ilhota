//! Serviços do Windows pelo SCM: listar e, só a pedido confirmado, mudar.

use super::comum::{erro, texto_de};
use std::collections::HashMap;
use std::time::Duration;
use windows::core::{Error, HSTRING, PCWSTR};
use windows::Win32::System::Services::*;

/// Permissão DELETE genérica do Windows.
const APAGAR: u32 = 0x0001_0000;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Tipo {
    Automatico,
    Atrasado,
    #[default]
    Manual,
    Desativado,
    /// Inicialização do sistema (drivers) ou leitura negada.
    Outro,
}

impl Tipo {
    pub fn nome(self) -> &'static str {
        match self {
            Tipo::Automatico => "Automático",
            Tipo::Atrasado => "Automático (atraso na inicialização)",
            Tipo::Manual => "Manual",
            Tipo::Desativado => "Desativado",
            Tipo::Outro => "—",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Servico {
    /// Nome curto (a chave no SCM).
    pub nome: String,
    pub titulo: String,
    pub pid: u32,
    /// `SERVICE_STATUS_CURRENT_STATE`: 1 parado, 4 em execução.
    pub estado: u32,
    pub tipo: Tipo,
    pub descricao: String,
    pub binario: String,
}

/// Todo serviço aceita qualquer tipo.
pub fn muda_para(_atual: Tipo, _novo: Tipo) -> bool {
    true
}

/// Aviso a mais na pergunta (só o Linux tem).
pub fn risco(_nome: &str) -> &'static str {
    ""
}

struct Alca(SC_HANDLE);

impl Drop for Alca {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn gerente(acesso: u32) -> Result<Alca, Error> {
    unsafe { OpenSCManagerW(None, None, acesso).map(Alca) }
}

fn abrir(nome: &str, acesso: u32) -> Result<(Alca, Alca), Error> {
    let g = gerente(SC_MANAGER_CONNECT)?;
    let s = unsafe { OpenServiceW(g.0, &HSTRING::from(nome), acesso)? };
    Ok((g, Alca(s)))
}

/// (tipo, descrição, binário)
type Detalhe = (Tipo, String, String);

fn detalhe(g: &Alca, nome: &str) -> Detalhe {
    let mut d: Detalhe = (Tipo::Outro, String::new(), String::new());
    unsafe {
        let Ok(h) = OpenServiceW(g.0, &HSTRING::from(nome), SERVICE_QUERY_CONFIG) else { return d };
        let h = Alca(h);
        // u64 para o alinhamento das estruturas
        let mut buf = vec![0u64; 1024];
        let mut n = 0u32;
        if QueryServiceConfigW(h.0, Some(buf.as_mut_ptr().cast()), 8192, &mut n).is_ok() {
            let c = &*(buf.as_ptr() as *const QUERY_SERVICE_CONFIGW);
            d.0 = match c.dwStartType {
                SERVICE_AUTO_START => Tipo::Automatico,
                SERVICE_DEMAND_START => Tipo::Manual,
                SERVICE_DISABLED => Tipo::Desativado,
                _ => Tipo::Outro,
            };
            d.2 = texto_de(c.lpBinaryPathName);
        }
        let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, 8192);
        if d.0 == Tipo::Automatico && QueryServiceConfig2W(h.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&mut *bytes), &mut n).is_ok() && (*(bytes.as_ptr() as *const SERVICE_DELAYED_AUTO_START_INFO)).fDelayedAutostart.as_bool() {
            d.0 = Tipo::Atrasado;
        }
        if QueryServiceConfig2W(h.0, SERVICE_CONFIG_DESCRIPTION, Some(&mut *bytes), &mut n).is_ok() {
            d.1 = texto_de((*(bytes.as_ptr() as *const SERVICE_DESCRIPTIONW)).lpDescription).replace(['\r', '\n'], " ");
        }
    }
    d
}

/// Coletor com cache da configuração (são centenas de aberturas); `tudo` refaz o cache.
pub fn coletor() -> impl FnMut(bool) -> Vec<Servico> {
    let mut cache: HashMap<String, Detalhe> = HashMap::new();
    let mut voltas = 0u32;
    move |tudo| {
        // outra ferramenta pode mudar a configuração: relê tudo de tempos em tempos
        voltas += 1;
        if tudo || voltas % 15 == 0 {
            cache.clear();
        }
        listar(&mut cache)
    }
}

fn listar(cache: &mut HashMap<String, Detalhe>) -> Vec<Servico> {
    let mut out = Vec::new();
    let Ok(g) = gerente(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE) else { return out };
    let mut retomar = 0u32;
    let mut buf = vec![0u64; 32 * 1024];
    loop {
        let (mut falta, mut n) = (0u32, 0u32);
        let r = unsafe {
            let bytes = std::slice::from_raw_parts_mut(buf.as_mut_ptr() as *mut u8, buf.len() * 8);
            EnumServicesStatusExW(g.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, Some(bytes), &mut falta, &mut n, Some(&mut retomar), PCWSTR::null())
        };
        // ERROR_MORE_DATA: veio um pedaço, o resto na próxima volta
        let mais = r.as_ref().is_err_and(|e| e.code().0 as u32 == 0x8007_00EA);
        if r.is_err() && !mais {
            break;
        }
        // SAFETY: o SCM escreveu `n` registros no começo do buffer
        let itens = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const ENUM_SERVICE_STATUS_PROCESSW, n as usize) };
        for i in itens {
            let nome = unsafe { texto_de(i.lpServiceName) };
            let (tipo, descricao, binario) = cache.entry(nome.clone()).or_insert_with(|| detalhe(&g, &nome)).clone();
            out.push(Servico {
                titulo: unsafe { texto_de(i.lpDisplayName) },
                nome,
                pid: i.ServiceStatusProcess.dwProcessId,
                estado: i.ServiceStatusProcess.dwCurrentState.0,
                tipo,
                descricao,
                binario,
            });
        }
        if !mais || n == 0 {
            break;
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acao {
    Iniciar,
    Parar,
    Reiniciar,
    Mudar(Tipo),
    Excluir,
}

fn parar(nome: &str, espera: Duration) -> Result<(), Error> {
    let (_g, s) = abrir(nome, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    let mut st = SERVICE_STATUS::default();
    unsafe {
        ControlService(s.0, SERVICE_CONTROL_STOP, &mut st)?;
        let ate = std::time::Instant::now() + espera;
        while st.dwCurrentState != SERVICE_STOPPED && std::time::Instant::now() < ate {
            std::thread::sleep(Duration::from_millis(100));
            QueryServiceStatus(s.0, &mut st)?;
        }
    }
    Ok(())
}

fn iniciar(nome: &str) -> Result<(), Error> {
    let (_g, s) = abrir(nome, SERVICE_START)?;
    unsafe { StartServiceW(s.0, None) }
}

fn mudar(nome: &str, tipo: Tipo) -> Result<(), Error> {
    let inicio = match tipo {
        Tipo::Automatico | Tipo::Atrasado => SERVICE_AUTO_START,
        Tipo::Manual => SERVICE_DEMAND_START,
        Tipo::Desativado => SERVICE_DISABLED,
        Tipo::Outro => return Ok(()),
    };
    let (_g, s) = abrir(nome, SERVICE_CHANGE_CONFIG)?;
    let igual = PCWSTR::null();
    unsafe {
        ChangeServiceConfigW(s.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), inicio, SERVICE_ERROR(SERVICE_NO_CHANGE), igual, igual, None, igual, igual, igual, igual)?;
        if inicio == SERVICE_AUTO_START {
            let atraso = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: (tipo == Tipo::Atrasado).into() };
            ChangeServiceConfig2W(s.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some(&atraso as *const _ as *const _))?;
        }
    }
    Ok(())
}

fn excluir(nome: &str) -> Result<(), Error> {
    // parar é uma tentativa: rodando, o Windows só marca para excluir
    let _ = parar(nome, Duration::from_secs(2));
    let (_g, s) = abrir(nome, APAGAR)?;
    unsafe { DeleteService(s.0) }
}

/// Faz a ação (só depois da confirmação); devolve o erro em português.
/// shortcut: roda na thread da janela; parar espera no máximo 5 s. Se travar, mover para uma thread.
pub fn executar(nome: &str, acao: Acao) -> Option<String> {
    let r = match acao {
        Acao::Iniciar => iniciar(nome),
        Acao::Parar => parar(nome, Duration::ZERO),
        Acao::Reiniciar => parar(nome, Duration::from_secs(5)).and_then(|()| iniciar(nome)),
        Acao::Mudar(t) => mudar(nome, t),
        Acao::Excluir => excluir(nome),
    };
    r.err().map(|e| format!("{nome}: {}", erro(e)))
}

#[cfg(test)]
mod tests {
    /// Só leitura: `cargo test --release servicos_ao_vivo -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn servicos_ao_vivo() {
        let t = std::time::Instant::now();
        let l = super::coletor()(true);
        println!("{} serviços em {:?}, {} em execução", l.len(), t.elapsed(), l.iter().filter(|s| s.estado == 4).count());
        for s in l.iter().take(5) {
            println!("{s:?}");
        }
        assert!(l.len() > 50);
    }
}
