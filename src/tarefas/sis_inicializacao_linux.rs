//! O que abre junto com a sessão: ~/.config/autostart e /etc/xdg/autostart. Os do sistema
//! nunca são mexidos: desligar grava uma cópia do usuário com `Hidden=true`.

use crate::linux::programas;
use crate::linux::terminal::{no_path, valor_ini};
use crate::tarefas::tipos::Icone;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const SECAO: &str = "Desktop Entry";

#[derive(Clone, Debug, PartialEq)]
pub struct Origem {
    /// Veio com o sistema (mesmo que o usuário tenha uma cópia por cima).
    pub todos: bool,
    /// Nome do arquivo ("steam.desktop").
    pub arquivo: String,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub nome: String,
    /// Nome do arquivo, também pesquisável; é a chave do ícone.
    pub entrada: String,
    /// O que o programa diz de si.
    pub editor: String,
    pub comando: String,
    /// Caminho do programa.
    pub exe: String,
    pub ligado: bool,
    pub travado: bool,
    pub ausente: bool,
    pub origem: Origem,
}

pub type Lista = (Vec<Item>, Vec<(String, Icone)>);

fn variavel(nome: &str, padrao: &str) -> PathBuf {
    std::env::var_os(nome).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(padrao))
}

fn do_usuario() -> PathBuf {
    variavel("XDG_CONFIG_HOME", ".config").join("autostart")
}

/// Pastas do sistema, a mais importante primeiro.
fn do_sistema() -> Vec<PathBuf> {
    let v = std::env::var("XDG_CONFIG_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/etc/xdg".into());
    std::env::split_paths(&v).map(|p| p.join("autostart")).collect()
}

fn sim(t: &str, chave: &str) -> bool {
    valor_ini(t, SECAO, chave).is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

/// Na língua do usuário, se houver.
fn traduzido(t: &str, chave: &str) -> String {
    let idioma = std::env::var("LC_ALL").or_else(|_| std::env::var("LC_MESSAGES")).or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let idioma = idioma.split('.').next().unwrap_or("");
    let curto = idioma.split('_').next().unwrap_or("");
    valor_ini(t, SECAO, &format!("{chave}[{idioma}]")).or_else(|| valor_ini(t, SECAO, &format!("{chave}[{curto}]"))).or_else(|| valor_ini(t, SECAO, chave)).unwrap_or_default()
}

/// Vale para este ambiente (`OnlyShowIn`/`NotShowIn`)?
fn daqui(t: &str, desktop: &str) -> bool {
    let tem = |chave: &str| valor_ini(t, SECAO, chave).map(|l| l.split(';').any(|d| !d.is_empty() && desktop.split(':').any(|x| x == d)));
    tem("OnlyShowIn").unwrap_or(true) && !tem("NotShowIn").unwrap_or(false)
}

fn ligado(t: &str) -> bool {
    !sim(t, "Hidden") && valor_ini(t, SECAO, "X-GNOME-Autostart-enabled").is_none_or(|v| !v.eq_ignore_ascii_case("false"))
}

/// O mesmo arquivo com `Hidden` trocado; o resto fica como estava.
fn com_estado(t: &str, ligar: bool) -> String {
    let hidden = format!("Hidden={}", !ligar);
    let (mut out, mut dentro, mut pos) = (Vec::new(), false, None);
    for l in t.lines() {
        let chave = l.split('=').next().unwrap_or("").trim();
        if let Some(s) = l.trim().strip_prefix('[') {
            dentro = s.trim_end_matches(']') == SECAO;
            out.push(l.to_string());
            if dentro {
                pos = Some(out.len());
            }
        } else if dentro && chave == "Hidden" {
            // sai daqui e volta logo depois do cabeçalho
        } else if dentro && ligar && chave == "X-GNOME-Autostart-enabled" {
            out.push("X-GNOME-Autostart-enabled=true".into());
        } else {
            out.push(l.to_string());
        }
    }
    match pos {
        Some(p) => out.insert(p, hidden),
        None => out.splice(0..0, [format!("[{SECAO}]"), hidden]).for_each(drop),
    }
    out.join("\n") + "\n"
}

/// Primeira palavra do Exec, sem as aspas.
fn programa(exec: &str) -> String {
    let e = exec.trim();
    match e.strip_prefix('"') {
        Some(r) => r.split('"').next().unwrap_or("").into(),
        None => e.split_whitespace().next().unwrap_or("").into(),
    }
}

fn ler(usuario: &Path, sistema: &[PathBuf], desktop: &str) -> Lista {
    let (mut itens, mut icones) = (Vec::new(), Vec::new());
    let mut vistos = HashSet::new();
    for pasta in std::iter::once(usuario).chain(sistema.iter().map(PathBuf::as_path)) {
        for e in std::fs::read_dir(pasta).into_iter().flatten().flatten() {
            let arquivo = e.file_name().to_string_lossy().into_owned();
            // o do usuário esconde o do sistema de mesmo nome
            if !arquivo.ends_with(".desktop") || !vistos.insert(arquivo.clone()) {
                continue;
            }
            let Ok(meu) = std::fs::read_to_string(e.path()) else { continue };
            let original = sistema.iter().find_map(|p| std::fs::read_to_string(p.join(&arquivo)).ok());
            // a cópia que só desliga pode não ter mais nada escrito
            let t = if valor_ini(&meu, SECAO, "Exec").is_some() { &meu } else { original.as_ref().unwrap_or(&meu) };
            // com X-systemd-skip quem abre é o systemd (plasmashell, polkit…): desligar aqui não teria efeito
            if !daqui(t, desktop) || original.as_ref().is_some_and(|o| sim(o, "X-systemd-skip")) {
                continue;
            }
            let comando = valor_ini(t, SECAO, "Exec").unwrap_or_default();
            let tentar = valor_ini(t, SECAO, "TryExec").filter(|v| !v.is_empty());
            let exe = no_path(&programa(&comando));
            let ausente = exe.is_none() || tentar.is_some_and(|v| no_path(&v).is_none());
            let nome = Some(traduzido(t, "Name")).filter(|n| !n.is_empty()).unwrap_or_else(|| arquivo.trim_end_matches(".desktop").into());
            let descricao = Some(traduzido(t, "GenericName")).filter(|d| !d.is_empty()).unwrap_or_else(|| traduzido(t, "Comment"));
            if let Some(i) = valor_ini(t, SECAO, "Icon").filter(|i| !i.is_empty()).and_then(|i| programas::icone(&i, 48)) {
                icones.push((arquivo.clone(), i));
            }
            itens.push(Item {
                nome,
                entrada: arquivo.clone(),
                editor: descricao,
                comando,
                exe: exe.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                ligado: ligado(&meu),
                travado: false,
                ausente,
                origem: Origem { todos: original.is_some(), arquivo },
            });
        }
    }
    (itens, icones)
}

pub fn coletor() -> impl FnMut(bool) -> Lista {
    |_| ler(&do_usuario(), &do_sistema(), &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
}

fn mudar(usuario: &Path, sistema: &[PathBuf], o: &Origem, ligar: bool) -> std::io::Result<()> {
    let meu = usuario.join(&o.arquivo);
    let t = match std::fs::read_to_string(&meu) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let p = sistema.iter().map(|p| p.join(&o.arquivo)).find(|p| p.is_file()).ok_or(e)?;
            std::fs::read_to_string(p)?
        }
        Err(e) => return Err(e),
    };
    std::fs::create_dir_all(usuario)?;
    // grava ao lado e troca: nunca fica pela metade, e um atalho simbólico não altera o alvo
    let tmp = usuario.join(format!(".{}.ilhota", o.arquivo));
    std::fs::write(&tmp, com_estado(&t, ligar))?;
    if let Ok(m) = std::fs::metadata(&meu) {
        let _ = std::fs::set_permissions(&tmp, m.permissions());
    }
    std::fs::rename(&tmp, &meu).inspect_err(|_| drop(std::fs::remove_file(&tmp)))
}

pub fn alternar(o: &Origem, ligar: bool) -> Option<String> {
    mudar(&do_usuario(), &do_sistema(), o, ligar).err().map(|e| format!("{}: {e}", o.arquivo))
}

/// Lixeira do usuário, no formato do freedesktop.
fn para_lixeira(p: &Path, lixeira: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let (files, info) = (lixeira.join("files"), lixeira.join("info"));
    std::fs::create_dir_all(&files)?;
    std::fs::create_dir_all(&info)?;
    let nome = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let l = crate::platform::local_time();
    let mut n = 1;
    loop {
        let este = if n == 1 { nome.clone() } else { format!("{nome}.{n}") };
        let ficha = info.join(format!("{este}.trashinfo"));
        // criar a ficha reserva o nome
        match std::fs::File::create_new(&ficha) {
            Ok(mut f) => {
                let uri = crate::linux::janelas::uri(p);
                write!(f, "[Trash Info]\nPath={}\nDeletionDate={:04}-{:02}-{:02}T{:02}:{:02}:{:02}\n", uri.trim_start_matches("file://"), l.wYear, l.wMonth, l.wDay, l.wHour, l.wMinute, l.wSecond)?;
                return std::fs::rename(p, files.join(&este)).inspect_err(|_| drop(std::fs::remove_file(&ficha)));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    }
}

/// Só os do usuário: o atalho vai para a Lixeira.
pub fn excluir(it: &Item) -> Option<String> {
    if it.origem.todos {
        return Some(format!("{}: veio com o sistema, só dá para desativar", it.nome));
    }
    para_lixeira(&do_usuario().join(&it.origem.arquivo), &variavel("XDG_DATA_HOME", ".local/share").join("Trash")).err().map(|e| format!("{}: {e}", it.nome))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_troca_so_a_propria_linha() {
        let t = "[Desktop Entry]\nName=A\nHidden=false\nExec=a\n[Desktop Action x]\nHidden=zzz\n";
        let d = com_estado(t, false);
        assert_eq!(d, "[Desktop Entry]\nHidden=true\nName=A\nExec=a\n[Desktop Action x]\nHidden=zzz\n");
        assert!(!ligado(&d) && ligado(&com_estado(&d, true)));
        let g = com_estado("[Desktop Entry]\nX-GNOME-Autostart-enabled=false\n", true);
        assert!(ligado(&g));
        assert_eq!(programa("\"/opt/a b/c\" --x"), "/opt/a b/c");
    }

    #[test]
    fn desligar_o_do_sistema_so_cria_a_copia() {
        let base = std::env::temp_dir().join(format!("ilhota-autostart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (u, s) = (base.join("u"), base.join("s"));
        std::fs::create_dir_all(&s).unwrap();
        let original = "[Desktop Entry]\nName=Teste\nExec=sh -c x\nOnlyShowIn=KDE;\n";
        std::fs::write(s.join("t.desktop"), original).unwrap();
        std::fs::write(s.join("g.desktop"), "[Desktop Entry]\nName=G\nExec=sh\nOnlyShowIn=GNOME;\n").unwrap();
        let sis = [s.clone()];
        let l = ler(&u, &sis, "KDE").0;
        assert_eq!(l.len(), 1);
        assert!(l[0].ligado && l[0].origem.todos && !l[0].ausente);
        mudar(&u, &sis, &l[0].origem, false).unwrap();
        assert_eq!(std::fs::read_to_string(s.join("t.desktop")).unwrap(), original);
        let l = ler(&u, &sis, "KDE").0;
        assert!(l.len() == 1 && !l[0].ligado && l[0].origem.todos && l[0].nome == "Teste");
        mudar(&u, &sis, &l[0].origem, true).unwrap();
        assert!(ler(&u, &sis, "KDE").0[0].ligado);
        // Lixeira: dois de mesmo nome não se sobrescrevem
        let lixo = base.join("Trash");
        for _ in 0..2 {
            std::fs::write(u.join("m.desktop"), "x").unwrap();
            para_lixeira(&u.join("m.desktop"), &lixo).unwrap();
        }
        assert!(!u.join("m.desktop").exists() && lixo.join("files/m.desktop.2").exists() && lixo.join("info/m.desktop.trashinfo").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
