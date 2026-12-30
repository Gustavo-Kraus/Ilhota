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

/// Arquivos antigos não têm `tipo`: são SSH.
fn tipo_padrao() -> String {
    "ssh".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Conexao {
    pub id: String,
    #[serde(default = "tipo_padrao")]
    pub tipo: String, // "ssh", "rdp" ou "pc"
    pub nome: String,
    #[serde(default)]
    pub grupo: String,
    pub host: String,
    #[serde(default = "porta_padrao")]
    pub porta: u16,
    // RDP aceita usuário vazio: uma linha sem ele não pode derrubar o arquivo inteiro
    #[serde(default)]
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

impl Conexao {
    /// Área de Trabalho Remota (mstsc), em vez de SSH.
    pub fn rdp(&self) -> bool {
        self.tipo == "rdp"
    }

    /// Outro PC com a Ilhota (remoto/).
    pub fn pc(&self) -> bool {
        self.tipo == "pc"
    }

    /// Selo e subtítulo.
    pub fn sigla(&self) -> &'static str {
        match self.tipo.as_str() {
            "rdp" => "RDP",
            "pc" => "PC",
            _ => "SSH",
        }
    }
}

pub fn porta_do_tipo(tipo: &str) -> u16 {
    match tipo {
        "rdp" => 3389,
        "pc" => crate::remoto::PORTA,
        _ => 22,
    }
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

/// Segundos desde a época Unix (o `ultimo_uso` é guardado assim).
pub fn agora() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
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

/// Por que `ler` falhou. Erro de I/O pode ser transitório (antivírus, outro processo gravando);
/// corrompido é o conteúdo mesmo. Só o segundo justifica mover o arquivo.
enum Falha {
    Io(String),
    Corrompido(String),
}

/// Lê e interpreta o arquivo. `Ok(None)` = não existe.
fn ler(path: &Path) -> Result<Option<Vec<Conexao>>, Falha> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Falha::Io(format!("{e}"))),
    };
    let txt = String::from_utf8(bytes).map_err(|e| Falha::Corrompido(format!("{e}")))?;
    toml::from_str::<Arquivo>(&txt)
        .map(|a| Some(a.conexao))
        .map_err(|e| Falha::Corrompido(format!("{e}")))
}

/// Lê a lista. Ausente → vazia. Corrompido → vazia, e o arquivo vira
/// `<nome>.bak-<unix>` (nunca é sobrescrito em silêncio: se o backup falhar,
/// `salvar_em` recusa gravar por cima). Erro de leitura transitório não mexe no arquivo.
pub fn carregar_de(path: &Path) -> Vec<Conexao> {
    match ler(path) {
        Ok(v) => v.unwrap_or_default(),
        Err(Falha::Io(e)) => {
            crate::log(&format!("conexoes: não consegui ler o arquivo ({e})"));
            Vec::new()
        }
        Err(Falha::Corrompido(e)) => {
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
    match ler(path) {
        Ok(_) => {}
        Err(Falha::Io(e)) => return Err(format!("Não foi possível ler o arquivo atual ({e}); nada foi gravado.")),
        Err(Falha::Corrompido(_)) => fazer_backup(path)?,
    }
    let txt = toml::to_string_pretty(&Arquivo { conexao: v.to_vec() })
        .map_err(|e| format!("Não foi possível gerar o arquivo: {e}"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Não foi possível criar a pasta: {e}"))?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    // escrita que falha no meio (disco cheio) não pode deixar o .tmp parcial para trás
    if let Err(e) = std::fs::write(&tmp, txt) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Não foi possível gravar: {e}"));
    }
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
    // o PC aceita mais de um endereço (o de casa e o de fora), separados por vírgula
    if !c
        .host
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | ':' | '[' | ']') || (c.pc() && matches!(ch, ',' | ' ')))
    {
        return Err("Host inválido: use só letras, números, ponto, hífen e dois-pontos.".into());
    }
    if c.porta == 0 {
        return Err("Porta inválida: use um valor de 1 a 65535.".into());
    }
    // ":" no host sem colchetes: "host:porta" digitado com porta fora da faixa (ou inválida) não pode virar host
    if c.pc() {
        return Ok(());
    }
    let dois_pontos = c.host.matches(':').count();
    if dois_pontos == 1 || (c.rdp() && dois_pontos > 0 && !c.host.starts_with('[')) {
        return Err("Porta inválida, ou IPv6 sem colchetes: use host:porta ou [endereço]:porta.".into());
    }
    // RDP: o usuário é opcional (o mstsc pergunta) e não há chave
    if c.rdp() {
        return Ok(());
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
    fn toml_sem_tipo_le_como_ssh_sem_backup() {
        let d = tmp("sem-tipo");
        let p = d.join("conexoes.toml");
        let txt = "[[conexao]]\nid = \"abc\"\nnome = \"Fafa\"\nhost = \"14.141.0.10\"\nporta = 22\nusuario = \"fafa\"\nauth = \"senha\"\n";
        std::fs::write(&p, txt).unwrap();
        let v = carregar_de(&p);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].tipo, "ssh");
        assert!(!v[0].rdp());
        assert!(p.exists(), "o arquivo antigo fica no lugar");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), txt);
        let baks = std::fs::read_dir(&d).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".bak-")).count();
        assert_eq!(baks, 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn porta_no_host_e_rejeitada() {
        let mut c = con("x", "", 0);
        c.host = "1.2.3.4:99999".into();
        assert!(validar(&c).is_err());
        c.host = "host:abc".into();
        assert!(validar(&c).is_err());
        // IPv6 no SSH sem colchetes continua valendo
        c.host = "fe80::1".into();
        assert!(validar(&c).is_ok());
        // RDP: IPv6 só com colchetes
        c.tipo = "rdp".into();
        assert!(validar(&c).is_err());
        c.host = "[fe80::1]".into();
        assert!(validar(&c).is_ok());
    }

    #[test]
    fn erro_de_leitura_nao_move_o_arquivo() {
        let d = tmp("io");
        let p = d.join("conexoes.toml");
        // um diretório no lugar do arquivo: a leitura falha com erro de I/O, não com corrupção
        std::fs::create_dir_all(&p).unwrap();
        assert!(carregar_de(&p).is_empty());
        assert!(p.is_dir(), "não pode ser renomeado para .bak");
        assert!(salvar_em(&p, &[con("a", "", 0)]).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ida_e_volta_rdp() {
        let d = tmp("rdp");
        let p = d.join("conexoes.toml");
        let mut r = con("Servidor", "", 0);
        r.tipo = "rdp".into();
        r.porta = 3389;
        r.usuario = String::new();
        salvar_em(&p, &[r.clone()]).unwrap();
        let v = carregar_de(&p);
        assert_eq!(v, vec![r]);
        assert!(v[0].rdp());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn validacao_rdp_sem_usuario_e_sem_chave() {
        let mut c = con("x", "", 0);
        c.tipo = "rdp".into();
        c.porta = 3389;
        c.usuario = String::new();
        c.auth = Auth::Chave;
        c.chave = "C:\\nao\\existe".into();
        assert!(validar(&c).is_ok());
        c.host = "x&calc".into();
        assert!(validar(&c).is_err());
        c.host = "srv.exemplo.com".into();
        c.porta = 0;
        assert!(validar(&c).is_err());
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
