//! Serviços do systemd, do sistema e do usuário, pelo D-Bus. Mudar um do sistema passa
//! pelo polkit, que mostra a própria janela de senha.

use std::collections::HashMap;
use zbus::blocking::{Connection, Proxy};
use zbus::proxy::MethodFlags;
use zbus::zvariant::OwnedObjectPath;

/// Marca, no nome, o que é da sessão do usuário.
const DO_USUARIO: &str = " · usuário";

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Tipo {
    Automatico,
    Atrasado,
    #[default]
    Manual,
    /// Mascarado: nem outro serviço consegue iniciar.
    Desativado,
    /// Só abre quando outro precisa (não tem o que ligar ou desligar).
    Outro,
}

impl Tipo {
    pub fn nome(self) -> &'static str {
        match self {
            Tipo::Automatico | Tipo::Atrasado => "Automático",
            Tipo::Manual => "Manual",
            Tipo::Desativado => "Desativado",
            Tipo::Outro => "Sob demanda",
        }
    }

    fn de(estado: &str) -> Tipo {
        match estado {
            "enabled" | "enabled-runtime" => Tipo::Automatico,
            "disabled" => Tipo::Manual,
            "masked" | "masked-runtime" => Tipo::Desativado,
            _ => Tipo::Outro,
        }
    }
}

pub fn muda_para(atual: Tipo, novo: Tipo) -> bool {
    atual != Tipo::Outro || novo == Tipo::Desativado
}

/// Aviso a mais na pergunta para o que segura a sessão ou a rede.
pub fn risco(nome: &str) -> &'static str {
    let n = nome.trim_end_matches(DO_USUARIO);
    let sessao = ["sddm", "plasmalogin", "gdm", "lightdm", "display-manager", "dbus", "dbus-broker", "polkit", "plasma-kwin_wayland", "plasma-plasmashell", "plasma-ksmserver"];
    if sessao.contains(&n) || n.starts_with("systemd-") || n.starts_with("user@") || n.starts_with("getty@") {
        "\n\nAtenção: a sua sessão depende dele. Ela pode fechar ou travar, e você perde o que não salvou."
    } else if ["NetworkManager", "iwd", "wpa_supplicant"].contains(&n) {
        "\n\nAtenção: o computador fica sem rede."
    } else {
        ""
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Servico {
    /// "sshd" ou "pipewire · usuário".
    pub nome: String,
    pub titulo: String,
    pub pid: u32,
    /// Os números do Windows (1 parado, 4 em execução) mais 8 concluído e 9 falhou.
    pub estado: u32,
    pub tipo: Tipo,
    /// Arquivo da unidade.
    pub descricao: String,
    pub binario: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acao {
    Iniciar,
    Parar,
    Reiniciar,
    Mudar(Tipo),
    Excluir,
}

fn estado(ativo: &str, sub: &str) -> u32 {
    match (ativo, sub) {
        ("active" | "reloading", "exited") => 8,
        ("active" | "reloading", _) => 4,
        ("activating", _) => 2,
        ("deactivating", _) => 3,
        ("failed", _) => 9,
        _ => 1,
    }
}

fn gerente(c: &Connection) -> zbus::Result<Proxy<'_>> {
    Proxy::new(c, "org.freedesktop.systemd1", "/org/freedesktop/systemd1", "org.freedesktop.systemd1.Manager")
}

fn ligar(usuario: bool) -> zbus::Result<Connection> {
    if usuario { Connection::session() } else { Connection::system() }
}

/// O que se guarda de cada unidade entre as coletas.
#[derive(Default)]
struct Guardado {
    /// nome → (arquivo, tipo)
    arquivos: HashMap<String, (String, Tipo)>,
    /// nome → PID principal, enquanto continuar rodando.
    pids: HashMap<String, u32>,
    /// arquivo → Description, para os que o systemd não carregou.
    titulos: HashMap<String, String>,
}

type Unidade = (String, String, String, String, String, String, OwnedObjectPath, u32, String, OwnedObjectPath);

fn listar(c: &Connection, usuario: bool, g: &mut Guardado) -> zbus::Result<Vec<Servico>> {
    let m = gerente(c)?;
    let padrao = (Vec::<&str>::new(), vec!["*.service"]);
    if g.arquivos.is_empty() {
        let l: Vec<(String, String)> = m.call("ListUnitFilesByPatterns", &padrao)?;
        g.arquivos = l
            .into_iter()
            .filter(|(_, e)| e != "alias")
            .filter_map(|(arq, e)| Some((arq.rsplit('/').next()?.to_string(), (arq.clone(), Tipo::de(&e)))))
            // modelo ("getty@.service"): só as cópias dele rodam
            .filter(|(n, _)| !n.contains("@."))
            .collect();
    }
    let nome = |u: &str| format!("{}{}", u.trim_end_matches(".service"), if usuario { DO_USUARIO } else { "" });
    let unidades: Vec<Unidade> = m.call("ListUnitsByPatterns", &padrao)?;
    let mut out = Vec::new();
    let mut pids = HashMap::new();
    let mut vistas = std::collections::HashSet::new();
    for (u, titulo, carga, ativo, sub, _, caminho, ..) in unidades {
        // citada por outra, mas não instalada
        if carga == "not-found" {
            continue;
        }
        let e = estado(&ativo, &sub);
        let mut pid = 0;
        if e == 4 {
            pid = match g.pids.get(&u) {
                Some(p) if std::path::Path::new("/proc").join(p.to_string()).exists() => *p,
                _ => c
                    .call_method(Some("org.freedesktop.systemd1"), &caminho, Some("org.freedesktop.DBus.Properties"), "Get", &("org.freedesktop.systemd1.Service", "MainPID"))
                    .ok()
                    .and_then(|r| u32::try_from(r.body().deserialize::<zbus::zvariant::OwnedValue>().ok()?).ok())
                    .unwrap_or(0),
            };
            pids.insert(u.clone(), pid);
        }
        let (arquivo, tipo) = g.arquivos.get(&u).cloned().unwrap_or((String::new(), if carga == "masked" { Tipo::Desativado } else { Tipo::Outro }));
        out.push(Servico { nome: nome(&u), titulo, pid, estado: e, tipo, descricao: arquivo, binario: String::new() });
        vistas.insert(u);
    }
    g.pids = pids;
    // instalados que o systemd não carregou: parados
    for (u, (arq, tipo)) in g.arquivos.iter().filter(|(u, _)| !vistas.contains(*u)) {
        let titulo = g.titulos.entry(arq.clone()).or_insert_with(|| {
            let t = std::fs::read_to_string(arq).unwrap_or_default();
            crate::linux::terminal::valor_ini(&t, "Unit", "Description").unwrap_or_else(|| u.trim_end_matches(".service").to_string())
        });
        out.push(Servico { nome: nome(u), titulo: titulo.clone(), pid: 0, estado: 1, tipo: *tipo, descricao: arq.clone(), binario: String::new() });
    }
    Ok(out)
}

/// Guarda a configuração das unidades (o systemd relê o disco para responder); `tudo` refaz.
pub fn coletor() -> impl FnMut(bool) -> Vec<Servico> {
    let mut lados = [(false, None::<Connection>, Guardado::default()), (true, None, Guardado::default())];
    let mut voltas = 0u32;
    move |tudo| {
        voltas += 1;
        let mut out = Vec::new();
        for (usuario, c, g) in &mut lados {
            if tudo || voltas % 15 == 0 {
                g.arquivos.clear();
            }
            if c.is_none() {
                *c = ligar(*usuario).ok();
            }
            let Some(con) = c.as_ref() else { continue };
            match listar(con, *usuario, g) {
                Ok(l) => out.extend(l),
                // conexão caída: liga de novo na próxima
                Err(_) => *c = None,
            }
        }
        out
    }
}

/// Mensagem em português para uma recusa do systemd ou do polkit.
fn motivo(e: zbus::Error) -> String {
    let zbus::Error::MethodError(nome, texto, _) = &e else { return e.to_string() };
    match nome.rsplit('.').next().unwrap_or("") {
        "AccessDenied" | "InteractiveAuthorizationRequired" | "NotAuthorized" => "não foi autorizado (precisa da senha de administrador)".into(),
        "NoSuchUnit" => "não existe mais".into(),
        "UnitMasked" => "o serviço está desativado".into(),
        _ => texto.clone().unwrap_or_else(|| nome.to_string()),
    }
}

fn pedir(nome: &str, acao: Acao) -> Result<(), String> {
    let usuario = nome.ends_with(DO_USUARIO);
    let unidade = format!("{}.service", nome.trim_end_matches(DO_USUARIO));
    let c = ligar(usuario).map_err(motivo)?;
    let m = gerente(&c).map_err(motivo)?;
    // deixa o polkit abrir a janela da senha
    let fl = MethodFlags::AllowInteractiveAuth;
    let trabalho = |metodo: &str| m.call_with_flags::<_, _, OwnedObjectPath>(metodo, fl.into(), &(unidade.as_str(), "replace")).map(drop).map_err(motivo);
    let um = vec![unidade.as_str()];
    type Mudou = Vec<(String, String, String)>;
    let tirar = |metodo: &str| m.call_with_flags::<_, _, Mudou>(metodo, fl.into(), &(um.clone(), false)).map(drop).map_err(motivo);
    match acao {
        Acao::Iniciar => return trabalho("StartUnit"),
        Acao::Parar => return trabalho("StopUnit"),
        Acao::Reiniciar => return trabalho("RestartUnit"),
        Acao::Excluir => return Ok(()),
        Acao::Mudar(Tipo::Desativado) => m.call_with_flags::<_, _, Mudou>("MaskUnitFiles", fl.into(), &(um, false, false)).map(drop).map_err(motivo)?,
        Acao::Mudar(Tipo::Automatico) => {
            tirar("UnmaskUnitFiles")?;
            let r = m.call_with_flags::<_, _, (bool, Mudou)>("EnableUnitFiles", fl.into(), &(um, false, false)).map_err(motivo)?;
            if r.is_some_and(|r| !r.0) {
                return Err("este serviço só abre quando outro precisa dele".into());
            }
        }
        Acao::Mudar(_) => {
            tirar("UnmaskUnitFiles")?;
            tirar("DisableUnitFiles")?;
        }
    }
    m.call_with_flags::<_, _, ()>("Reload", fl.into(), &()).map(drop).map_err(motivo)
}

pub fn executar(nome: &str, acao: Acao) -> Option<String> {
    pedir(nome, acao).err().map(|e| format!("{nome}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estados_tipos_e_avisos() {
        assert_eq!([estado("active", "running"), estado("active", "exited"), estado("inactive", "dead"), estado("failed", "failed")], [4, 8, 1, 9]);
        assert_eq!((Tipo::de("enabled"), Tipo::de("disabled"), Tipo::de("masked"), Tipo::de("static")), (Tipo::Automatico, Tipo::Manual, Tipo::Desativado, Tipo::Outro));
        assert!(!muda_para(Tipo::Outro, Tipo::Automatico) && muda_para(Tipo::Outro, Tipo::Desativado));
        assert!(!risco("plasma-kwin_wayland · usuário").is_empty() && !risco("sddm").is_empty() && risco("cups").is_empty());
    }

    /// Só consulta: `cargo test servicos_ao_vivo -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn servicos_ao_vivo() {
        let mut c = coletor();
        for _ in 0..2 {
            let t = std::time::Instant::now();
            let l = c(false);
            println!("{} serviços em {:?}", l.len(), t.elapsed());
            for s in l.iter().filter(|s| s.estado != 1).take(12) {
                println!("{:<34} {:<40} {:>6} {} {:?} {}", s.nome, s.titulo, s.pid, s.estado, s.tipo, s.descricao);
            }
        }
    }
}
