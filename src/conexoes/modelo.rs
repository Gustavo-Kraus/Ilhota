//! Modelo das conexões SSH, validação e persistência em `conexoes.toml`.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Auth {
    #[default]
    Senha,
    Chave,
    Nenhuma,
}

fn porta_padrao() -> u16 {
    22
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Conexao {
    pub id: String,
    pub tipo: String, // "ssh"
    pub nome: String,
    #[serde(default)]
    pub grupo: String,
    pub host: String,
    #[serde(default = "porta_padrao")]
    pub porta: u16,
    pub usuario: String,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub chave: String,
    #[serde(default)]
    pub obs: String,
    #[serde(default)]
    pub ultimo_uso: i64,
}

#[derive(Default, Serialize, Deserialize)]
struct Arquivo {
    #[serde(default)]
    conexao: Vec<Conexao>,
}

/// Id de 16 hex a partir do tempo e de um contador (único no processo).
pub fn novo_id() -> String {
    static CONTADOR: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
    format!("{:012x}{:04x}", nanos & 0xFFFF_FFFF_FFFF, n & 0xFFFF)
}

pub fn arquivo() -> PathBuf {
    crate::config::dir().join("conexoes.toml")
}

fn agora() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Move o arquivo para `<nome>.bak-<unix>[-n]`, sem nunca sobrescrever um backup existente.
fn fazer_backup(path: &Path) -> Result<(), String> {
    let nome = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "conexoes.toml".into());
    let base = format!("{nome}.bak-{}", agora());
    let mut bak = path.with_file_name(&base);
    let mut n = 1;
    while bak.exists() {
        bak = path.with_file_name(format!("{base}-{n}"));
        n += 1;
    }
    std::fs::rename(path, &bak).map_err(|e| format!("Não foi possível guardar o backup: {e}"))
}

/// Lê e interpreta o arquivo. `Ok(None)` = não existe; `Err` = ilegível/corrompido.
fn ler(path: &Path) -> Result<Option<Vec<Conexao>>, String> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{e}")),
    };
    let txt = String::from_utf8(bytes).map_err(|e| format!("{e}"))?;
    toml::from_str::<Arquivo>(&txt)
        .map(|a| Some(a.conexao))
        .map_err(|e| format!("{e}"))
}

/// Lê a lista. Ausente → vazia. Ilegível/corrompido → vazia, e o arquivo vira
/// `<nome>.bak-<unix>` (nunca é sobrescrito em silêncio: se o backup falhar,
/// `salvar_em` recusa gravar por cima).
pub fn carregar_de(path: &Path) -> Vec<Conexao> {
    match ler(path) {
        Ok(v) => v.unwrap_or_default(),
        Err(e) => {
            crate::log(&format!("conexoes: arquivo ilegível ({e}); guardando backup"));
            if let Err(e) = fazer_backup(path) {
                crate::log(&format!("conexoes: {e}"));
            }
            Vec::new()
        }
    }
}

/// Grava de forma atômica: escreve `.tmp` e renomeia.
pub fn salvar_em(path: &Path, v: &[Conexao]) -> Result<(), String> {
    // Nunca grava por cima de um arquivo existente que não conseguimos ler.
    if ler(path).is_err() {
        fazer_backup(path)?;
    }
    let txt = toml::to_string_pretty(&Arquivo { conexao: v.to_vec() })
        .map_err(|e| format!("Não foi possível gerar o arquivo: {e}"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Não foi possível criar a pasta: {e}"))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, txt).map_err(|e| format!("Não foi possível gravar: {e}"))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Não foi possível salvar: {e}")
    })
}

pub fn carregar() -> Vec<Conexao> {
    carregar_de(&arquivo())
}

pub fn salvar(v: &[Conexao]) -> Result<(), String> {
    salvar_em(&arquivo(), v)
}

/// Valida os campos para o formulário; mensagens em português.
pub fn validar(c: &Conexao) -> Result<(), String> {
    if c.host.is_empty() {
        return Err("Informe o host.".into());
    }
    if c.host.starts_with('-') {
        return Err("Host inválido: não pode começar com hífen.".into());
    }
    if !c
        .host
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | ':' | '[' | ']'))
    {
        return Err("Host inválido: use só letras, números, ponto, hífen e dois-pontos.".into());
    }
    if c.porta == 0 {
        return Err("Porta inválida: use um valor de 1 a 65535.".into());
    }
    if c.usuario.is_empty() {
        return Err("Informe o usuário.".into());
    }
    if c.usuario.starts_with('-') {
        return Err("Usuário inválido: não pode começar com hífen.".into());
    }
    if !c
        .usuario
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
    {
        return Err("Usuário inválido: use só letras, números, ponto, sublinhado e hífen.".into());
    }
    if c.auth == Auth::Chave {
        if c.chave.is_empty() {
            return Err("Informe o caminho da chave privada.".into());
        }
        if c.chave.chars().any(|ch| matches!(ch, '"' | '&' | '|' | '<' | '>' | '^' | '%')) {
            return Err("O caminho da chave tem caracteres não permitidos (\" & | < > ^ %).".into());
        }
        if !Path::new(&c.chave).is_file() {
            return Err("O arquivo da chave não existe.".into());
        }
    }
    Ok(())
}

/// Separa `host:porta` digitado no formulário. IPv6 só com colchetes.
pub fn separar_host_porta(s: &str) -> (String, Option<u16>) {
    let s = s.trim();
    if s.starts_with('[') {
        if let Some(i) = s.find("]:") {
            if let Ok(p) = s[i + 2..].parse::<u16>() {
                return (s[..=i].to_string(), Some(p));
            }
        }
        return (s.to_string(), None);
    }
    if s.matches(':').count() == 1 {
        if let Some((h, p)) = s.split_once(':') {
            if let Ok(p) = p.parse::<u16>() {
                return (h.to_string(), Some(p));
            }
        }
    }
    (s.to_string(), None)
}

/// Grupo (alfabético, vazio por último), depois `ultimo_uso` desc, depois nome.
pub fn ordenar(v: &mut [Conexao]) {
    v.sort_by(|a, b| {
        a.grupo
            .is_empty()
            .cmp(&b.grupo.is_empty())
            .then_with(|| a.grupo.to_lowercase().cmp(&b.grupo.to_lowercase()))
            .then_with(|| b.ultimo_uso.cmp(&a.ultimo_uso))
            .then_with(|| a.nome.to_lowercase().cmp(&b.nome.to_lowercase()))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ilhota-conexoes-{}-{}", nome, novo_id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn con(nome: &str, grupo: &str, uso: i64) -> Conexao {
        Conexao {
            id: novo_id(),
            tipo: "ssh".into(),
            nome: nome.into(),
            grupo: grupo.into(),
            host: "srv.exemplo.com".into(),
            porta: 22,
            usuario: "fafa".into(),
            auth: Auth::Senha,
            chave: String::new(),
            obs: String::new(),
            ultimo_uso: uso,
        }
    }

    #[test]
    fn ida_e_volta_toml() {
        let d = tmp("ida");
        let p = d.join("conexoes.toml");
        let mut b = con("Cliente \"Fafa\" Ltda", "Clientes", 5);
        b.auth = Auth::Chave;
        b.chave = "C:\\k\\id_ed25519".into();
        b.obs = "linha1\nlinha2".into();
        let v = vec![con("A", "", 0), b];
        salvar_em(&p, &v).unwrap();
        assert!(!d.join("conexoes.toml.tmp").exists());
        assert_eq!(carregar_de(&p), v);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn arquivo_ausente_da_vazio() {
        let d = tmp("ausente");
        assert!(carregar_de(&d.join("nao-existe.toml")).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn arquivo_corrompido_vira_bak() {
        let d = tmp("bak");
        let p = d.join("conexoes.toml");
        std::fs::write(&p, "isso [não é toml").unwrap();
        assert!(carregar_de(&p).is_empty());
        assert!(!p.exists());
        let baks: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("conexoes.toml.bak-"))
            .collect();
        assert_eq!(baks.len(), 1);
        assert_eq!(std::fs::read_to_string(baks[0].path()).unwrap(), "isso [não é toml");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn arquivo_nao_utf8_vira_bak_sem_perder() {
        let d = tmp("utf8");
        let p = d.join("conexoes.toml");
        let lixo = [0xff, 0xfe, b'a', 0x80];
        std::fs::write(&p, lixo).unwrap();
        assert!(carregar_de(&p).is_empty());
        assert!(!p.exists());
        // segundo arquivo ruim no mesmo segundo: backup anterior preservado
        std::fs::write(&p, [0xff, 0xff]).unwrap();
        assert!(carregar_de(&p).is_empty());
        let mut baks: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("conexoes.toml.bak-"))
            .map(|e| std::fs::read(e.path()).unwrap())
            .collect();
        baks.sort();
        assert_eq!(baks.len(), 2);
        assert!(baks.contains(&lixo.to_vec()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn salvar_nao_sobrescreve_arquivo_ilegivel() {
        let d = tmp("salvar");
        let p = d.join("conexoes.toml");
        std::fs::write(&p, [0xff, 0x00]).unwrap();
        salvar_em(&p, &[con("A", "", 0)]).unwrap();
        assert_eq!(carregar_de(&p).len(), 1);
        let n = std::fs::read_dir(&d)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".bak-"))
            .count();
        assert_eq!(n, 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn validacao() {
        let ok = |h: &str| {
            let mut c = con("x", "", 0);
            c.host = h.into();
            validar(&c).is_ok()
        };
        assert!(ok("14.141.0.10") && ok("srv.exemplo.com") && ok("[fe80::1]"));
        assert!(!ok("a b") && !ok("x&calc") && !ok("\"x\"") && !ok("") && !ok("-oProxyCommand=x"));
        let mut c = con("", "", 0);
        c.nome = String::new();
        assert!(validar(&c).is_ok());

        let user = |u: &str| {
            let mut c = con("x", "", 0);
            c.usuario = u.into();
            validar(&c).is_ok()
        };
        assert!(user("fafa") && user("deploy.bot"));
        assert!(!user("a;b") && !user("") && !user("-Fx") && !user("-oProxyCommand=x"));

        let mut c = con("x", "", 0);
        c.porta = 0;
        assert!(validar(&c).is_err());

        let d = tmp("val");
        let boa = d.join("id_ed25519");
        std::fs::write(&boa, "k").unwrap();
        let mut c = con("x", "", 0);
        c.auth = Auth::Chave;
        c.chave = boa.to_string_lossy().into_owned();
        assert!(validar(&c).is_ok());
        c.chave = "C:\\k\\100%\\id".into();
        assert!(validar(&c).is_err());
        c.chave = d.join("inexistente").to_string_lossy().into_owned();
        assert!(validar(&c).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn separa_host_porta() {
        assert_eq!(separar_host_porta("1.2.3.4:2222"), ("1.2.3.4".into(), Some(2222)));
        assert_eq!(separar_host_porta("[fe80::1]:22"), ("[fe80::1]".into(), Some(22)));
        assert_eq!(separar_host_porta("fe80::1"), ("fe80::1".into(), None));
        assert_eq!(separar_host_porta("host"), ("host".into(), None));
        assert_eq!(separar_host_porta("[fe80::1]"), ("[fe80::1]".into(), None));
    }

    #[test]
    fn ordem() {
        let mut v = vec![
            con("x", "B", 1),
            con("sem", "", 9),
            con("velho", "A", 1),
            con("novo", "A", 7),
        ];
        ordenar(&mut v);
        let nomes: Vec<_> = v.iter().map(|c| c.nome.as_str()).collect();
        assert_eq!(nomes, ["novo", "velho", "x", "sem"]);
    }

    #[test]
    fn ids_unicos() {
        let a: std::collections::HashSet<_> = (0..1000).map(|_| novo_id()).collect();
        assert_eq!(a.len(), 1000);
        assert!(a.iter().all(|i| i.len() == 16));
    }
}
