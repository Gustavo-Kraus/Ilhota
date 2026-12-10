//! Extensões por pasta: `<config>/extensoes/<nome>/extensao.toml` + um script.
//!
//!   nome = "Deploy"
//!   descricao = "Publica o site"
//!   comando = "deploy"          # opcional: digitar "deploy prod" no lançador roda com "prod"
//!   executar = "deploy.ps1"     # arquivo dentro da pasta (ps1, bat/cmd, exe, py; sh no Linux)
//!   a_cada = "5m"               # opcional (mínimo 1m): roda sozinha e mostra a saída na ilha
//!
//! Segurança: extensão nova nasce DESLIGADA. Ligar grava "pasta:sha256" em
//! `extensoes_ligadas`; o hash cobre o toml e o arquivo `executar`. Se qualquer um
//! mudar, a extensão desliga sozinha e precisa ser ligada de novo. Hash e execução
//! são dois passos (há uma janela mínima entre eles), e outros arquivos que o script
//! chame não entram no hash. Sem nada de Windows aqui: serve igual no Linux.

use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;
use sha2::{Digest, Sha256};

/// Teto de uma rodada periódica e da saída lida dela.
pub const TIMEOUT: Duration = Duration::from_secs(30);
pub const MAX_SAIDA: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Ext {
    /// Nome da pasta.
    pub id: String,
    pub nome: String,
    pub descricao: String,
    pub comando: Option<String>,
    /// Caminho do arquivo (dentro da pasta).
    pub executar: PathBuf,
    pub a_cada: Option<Duration>,
    /// SHA-256 (hex) do toml + arquivo; vazio até `carregar`.
    pub hash: String,
}

/// O que a lista (lançador e Configurações) precisa saber.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub id: String,
    pub nome: String,
    pub descricao: String,
    pub comando: Option<String>,
    pub ligada: bool,
}

#[derive(Deserialize)]
struct Arquivo {
    nome: String,
    #[serde(default)]
    descricao: String,
    comando: Option<String>,
    executar: String,
    a_cada: Option<String>,
}

pub fn pasta() -> PathBuf {
    crate::config::dir().join("extensoes")
}

/// "5m", "90s", "2h"; menos de 1 minuto não vale.
fn parse_a_cada(s: &str) -> Result<Duration, String> {
    let s = s.trim();
    let (n, mult) = match s.chars().last() {
        Some('s') => (&s[..s.len() - 1], 1),
        Some('m') => (&s[..s.len() - 1], 60),
        Some('h') => (&s[..s.len() - 1], 3600),
        _ => return Err(format!("a_cada \"{s}\": use 90s, 5m ou 2h")),
    };
    let secs = n.trim().parse::<u64>().ok().and_then(|n| n.checked_mul(mult)).ok_or(format!("a_cada \"{s}\": use 90s, 5m ou 2h"))?;
    if secs < 60 {
        return Err("a_cada: o mínimo é 1m".into());
    }
    Ok(Duration::from_secs(secs))
}

/// Só caminhos relativos que ficam dentro da pasta: sem "..", sem raiz, sem letra de unidade.
fn caminho_seguro(rel: &str) -> Result<PathBuf, String> {
    let p = Path::new(rel.trim());
    let ok = p.components().next().is_some() && p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if ok {
        Ok(p.to_path_buf())
    } else {
        Err(format!("executar \"{rel}\": tem de ser um arquivo dentro da pasta (sem .. nem caminho absoluto)"))
    }
}

/// Lê o `extensao.toml` (sem tocar em arquivos); `pasta` dá o id e a base do `executar`.
pub fn parse(texto: &str, pasta: &Path) -> Result<Ext, String> {
    let a: Arquivo = toml::from_str(texto).map_err(|e| format!("extensao.toml: {}", e.message()))?;
    if a.nome.trim().is_empty() {
        return Err("nome vazio".into());
    }
    let comando = a.comando.map(|c| c.trim().to_lowercase()).filter(|c| !c.is_empty());
    if comando.as_ref().is_some_and(|c| c.contains(char::is_whitespace)) {
        return Err("comando: uma palavra só".into());
    }
    let executar = pasta.join(caminho_seguro(&a.executar)?);
    prefixo(&executar)?; // tipo de arquivo que este sistema roda
    Ok(Ext {
        id: pasta.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        nome: a.nome.trim().to_string(),
        descricao: a.descricao.trim().to_string(),
        comando,
        executar,
        a_cada: a.a_cada.as_deref().map(parse_a_cada).transpose()?,
        hash: String::new(),
    })
}

fn hash(toml: &[u8], script: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update((toml.len() as u64).to_le_bytes());
    h.update(toml);
    h.update(script);
    format!("{:x}", h.finalize())
}

/// Lê a pasta inteira: toml, arquivo (que existe e não foge da pasta por atalho) e hash.
pub fn carregar(pasta: &Path) -> Result<Ext, String> {
    let toml = std::fs::read(pasta.join("extensao.toml")).map_err(|e| format!("extensao.toml: {e}"))?;
    let mut e = parse(&String::from_utf8_lossy(&toml), pasta)?;
    let script = std::fs::read(&e.executar).map_err(|er| format!("{}: {er}", e.executar.display()))?;
    let (base, real) = (pasta.canonicalize().map_err(|e| e.to_string())?, e.executar.canonicalize().map_err(|e| e.to_string())?);
    if !real.starts_with(&base) {
        return Err("executar aponta para fora da pasta".into());
    }
    e.hash = hash(&toml, &script);
    Ok(e)
}

/// Último erro de cada pasta: a passada relê a pasta a cada 15 s, então o log só recebe o que muda.
static ULTIMO_ERRO: std::sync::Mutex<Option<HashMap<PathBuf, String>>> = std::sync::Mutex::new(None);

pub fn listar_em(dir: &Path) -> Vec<Ext> {
    let mut pastas: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    pastas.sort();
    let mut erros = ULTIMO_ERRO.lock().unwrap_or_else(|e| e.into_inner());
    let erros = erros.get_or_insert_with(HashMap::new);
    pastas
        .iter()
        .filter_map(|p| match carregar(p) {
            Ok(e) => {
                erros.remove(p);
                Some(e)
            }
            Err(m) => {
                if erros.get(p) != Some(&m) {
                    eprintln!("extensão {}: {m}", p.display());
                    erros.insert(p.clone(), m);
                }
                None
            }
        })
        .collect()
}

pub fn listar() -> Vec<Ext> {
    listar_em(&pasta())
}

fn chave(e: &Ext) -> String {
    format!("{}:{}", e.id, e.hash)
}

pub fn ligada(ligadas: &[String], e: &Ext) -> bool {
    ligadas.contains(&chave(e))
}

pub fn infos(exts: &[Ext], ligadas: &[String]) -> Vec<Info> {
    exts.iter().map(|e| Info { id: e.id.clone(), nome: e.nome.clone(), descricao: e.descricao.clone(), comando: e.comando.clone(), ligada: ligada(ligadas, e) }).collect()
}

/// Nova lista de `extensoes_ligadas` com `e` ligada (hash de agora) ou desligada.
pub fn alternar(ligadas: &[String], e: &Ext, ligar: bool) -> Vec<String> {
    let mut v: Vec<String> = ligadas.iter().filter(|l| l.rsplit_once(':').map(|(id, _)| id) != Some(e.id.as_str())).cloned().collect();
    if ligar {
        v.push(chave(e));
    }
    v
}

/// Tira da lista as que mudaram (hash diferente) ou sumiram da pasta `dir`. Devolve (lista nova, nomes das que mudaram).
/// Falha de leitura (pasta ilegível, toml em edição) não apaga ninguém: só some quem teve a pasta removida.
pub fn verificar(dir: &Path, ligadas: &[String], exts: &[Ext]) -> (Vec<String>, Vec<String>) {
    if std::fs::read_dir(dir).is_err() {
        return (ligadas.to_vec(), Vec::new());
    }
    let (mut novas, mut mudou) = (Vec::new(), Vec::new());
    for l in ligadas {
        let id = l.rsplit_once(':').map(|(id, _)| id).unwrap_or(l);
        match exts.iter().find(|e| e.id == id) {
            Some(e) if chave(e) == *l => novas.push(l.clone()),
            Some(e) => mudou.push(e.nome.clone()),
            None if dir.join(id).is_dir() => novas.push(l.clone()),
            None => mudou.push(id.to_string()),
        }
    }
    (novas, mudou)
}

/// Programa + argumentos que rodam o arquivo neste sistema.
fn prefixo(arq: &Path) -> Result<Vec<String>, String> {
    let ext = arq.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let p = arq.to_string_lossy().into_owned();
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    match (ext.as_str(), cfg!(windows)) {
        ("ps1", true) => Ok([s(&["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]), vec![p]].concat()),
        ("bat" | "cmd" | "exe", true) => Ok(vec![p]),
        ("py", w) => Ok(vec![if w { "python" } else { "python3" }.into(), p]),
        ("sh", false) => Ok(vec!["sh".into(), p]),
        _ => Err(format!("executar: .{ext} não roda neste sistema (ps1, bat, cmd, exe, py; sh no Linux)")),
    }
}

/// Linha de comando completa: interpretador, arquivo e os argumentos digitados.
pub fn comando(e: &Ext, args: &[String]) -> Result<Vec<String>, String> {
    let mut c = prefixo(&e.executar)?;
    c.extend(args.iter().cloned());
    Ok(c)
}

/// Roda e devolve a saída (até `max` bytes). Passou de `timeout`: mata e dá erro.
pub fn rodar(cmd: &[String], timeout: Duration, max: usize) -> Result<String, String> {
    let mut c = Command::new(cmd.first().ok_or("comando vazio")?);
    c.args(&cmd[1..]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // sem janela de console
    let mut child = c.spawn().map_err(|e| format!("não consegui rodar: {e}"))?;
    let mut out = child.stdout.take().ok_or("sem saída")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        // continua lendo além do limite (descartando) para o script não travar no pipe cheio
        let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
        while let Ok(n @ 1..) = out.read(&mut chunk) {
            let sobra = max.saturating_sub(buf.len());
            buf.extend_from_slice(&chunk[..n.min(sobra)]);
        }
        let _ = tx.send(buf);
    });
    let t0 = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if t0.elapsed() >= timeout => {
                // no Windows mata a árvore: um neto que herdou o pipe manteria a leitura presa
                // shortcut: no Linux só o filho direto morre, neto que herdou o pipe segura a leitura; upgrade com process group (setsid/killpg)
                #[cfg(windows)]
                {
                    let mut tk = Command::new("taskkill");
                    tk.args(["/T", "/F", "/PID", &child.id().to_string()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                    std::os::windows::process::CommandExt::creation_flags(&mut tk, 0x0800_0000);
                    let _ = tk.status();
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("passou de {} s", timeout.as_secs()));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e.to_string()),
        }
    };
    // um neto que herdou o pipe pode segurá-lo aberto: não espera para sempre
    let buf = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
    if !status.success() {
        return Err(format!("terminou com código {}", status.code().unwrap_or(-1)));
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

#[derive(Debug, PartialEq)]
pub enum Saida {
    /// 1ª linha: aviso discreto.
    Aviso(String),
    /// JSON `{"title","progress","state"}` → corpo do POST /activity.
    Atividade(serde_json::Value),
}

/// Saída de uma rodada periódica → aviso ou atividade (id `ext-<id>`); `None` se vazia.
pub fn interpretar(id: &str, nome: &str, texto: &str, ttl: Duration) -> Option<Saida> {
    let t = texto.trim();
    if t.starts_with('{') {
        if let Some(v) = serde_json::from_str::<serde_json::Value>(t).ok().filter(|v| v.is_object()) {
            let mut j = serde_json::json!({ "id": format!("ext-{id}"), "title": v.get("title").and_then(|x| x.as_str()).unwrap_or(nome), "ttl": ttl.as_secs() });
            for k in ["progress", "state"] {
                if let Some(x) = v.get(k) {
                    j[k] = x.clone();
                }
            }
            return crate::activity::Update::from_json(&j).ok().map(|_| Saida::Atividade(j));
        }
    }
    t.lines().map(str::trim).find(|l| !l.is_empty()).map(|l| Saida::Aviso(l.to_string()))
}

/// Uma passada do timer: confere hashes e roda o que venceu. Falhas só vão para o log.
fn passada(port: u16, ultimo: &mut HashMap<String, Instant>, linhas: &mut HashMap<String, String>) {
    let (mut cfg, _) = crate::config::load();
    if cfg.extensoes_ligadas.is_empty() {
        return;
    }
    let dir = pasta();
    let exts = listar_em(&dir);
    let (novas, mudou) = verificar(&dir, &cfg.extensoes_ligadas, &exts);
    if novas != cfg.extensoes_ligadas {
        cfg.extensoes_ligadas = novas;
        // o app vê o config.toml mudar e recarrega
        let _ = crate::settings::save(&cfg, &["extensoes_ligadas"]);
        for n in mudou {
            let j = serde_json::json!({ "title": format!("{n} foi desligada"), "body": "O arquivo mudou: confira e ligue de novo em Configurações" });
            let _ = crate::api::post(port, "/notify", &j.to_string());
        }
    }
    for e in exts.iter().filter(|e| ligada(&cfg.extensoes_ligadas, e)) {
        let Some(cada) = e.a_cada else { continue };
        if ultimo.get(&e.id).is_some_and(|t| t.elapsed() < cada) {
            continue;
        }
        ultimo.insert(e.id.clone(), Instant::now());
        let r = comando(e, &[]).and_then(|c| rodar(&c, TIMEOUT, MAX_SAIDA));
        match r.map(|t| interpretar(&e.id, &e.nome, &t, (cada * 3).max(Duration::from_secs(60)))) {
            Ok(Some(Saida::Aviso(l))) => {
                // mesma linha de novo não repete o aviso
                if linhas.insert(e.id.clone(), l.clone()).as_deref() != Some(l.as_str()) {
                    let _ = crate::api::post(port, "/notify", &serde_json::json!({ "title": e.nome, "body": l }).to_string());
                }
            }
            Ok(Some(Saida::Atividade(j))) => {
                let _ = crate::api::post(port, "/activity", &j.to_string());
            }
            Ok(None) => {}
            Err(m) => eprintln!("extensão {}: {m}", e.nome),
        }
    }
}

/// O único timer residente: acorda a cada 15 s, quase sempre sem fazer nada.
/// Entrega pela API local (precisa de `api_enabled`).
pub fn iniciar(port: u16) {
    let _ = std::thread::Builder::new().name("extensoes".into()).spawn(move || {
        let (mut ultimo, mut linhas) = (HashMap::new(), HashMap::new());
        loop {
            std::thread::sleep(Duration::from_secs(15));
            // API desligada em tempo de execução: a thread para (só sobe de novo no próximo boot)
            if !crate::config::load().0.api_enabled {
                break;
            }
            passada(port, &mut ultimo, &mut linhas);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> PathBuf {
        PathBuf::from("extensoes").join("deploy")
    }

    #[test]
    fn toml_campos() {
        let e = parse("nome = \"Deploy\"\ndescricao = \"d\"\ncomando = \"Deploy\"\nexecutar = \"x.py\"\na_cada = \"5m\"", &p()).unwrap();
        assert_eq!((e.id.as_str(), e.nome.as_str(), e.comando.as_deref()), ("deploy", "Deploy", Some("deploy")));
        assert_eq!(e.a_cada, Some(Duration::from_secs(300)));
        // só o obrigatório
        let e = parse("nome = \"X\"\nexecutar = \"x.py\"", &p()).unwrap();
        assert!(e.comando.is_none() && e.a_cada.is_none() && e.descricao.is_empty());
        // faltando campos
        assert!(parse("executar = \"x.py\"", &p()).is_err());
        assert!(parse("nome = \"X\"", &p()).is_err());
        assert!(parse("nome = \"X\"\nexecutar = \"x.py\"\ncomando = \"dois nomes\"", &p()).is_err());
        assert!(parse("nome = \"X\"\nexecutar = \"x.txt\"", &p()).is_err());
    }

    #[test]
    fn a_cada_valido_e_invalido() {
        assert_eq!(parse_a_cada("90s"), Ok(Duration::from_secs(90)));
        assert_eq!(parse_a_cada("1m"), Ok(Duration::from_secs(60)));
        assert_eq!(parse_a_cada("2h"), Ok(Duration::from_secs(7200)));
        for ruim in ["30s", "0m", "59s", "5", "", "abc", "m", "-5m", "1.5m"] {
            assert!(parse_a_cada(ruim).is_err(), "{ruim}");
        }
        assert!(parse("nome = \"X\"\nexecutar = \"x.py\"\na_cada = \"10s\"", &p()).is_err());
    }

    #[test]
    fn caminho_fora_da_pasta() {
        // letra de unidade e barra invertida só são caminho no Windows (no Linux são nome de arquivo)
        let win: &[&str] = if cfg!(windows) { &["C:\\x.py", "\\x.py"] } else { &[] };
        for ruim in ["../x.py", "sub/../../x.py", "/etc/x.py", "", ".."].iter().chain(win) {
            assert!(caminho_seguro(ruim).is_err(), "{ruim}");
            assert!(parse(&format!("nome = \"X\"\nexecutar = {ruim:?}"), &p()).is_err(), "{ruim}");
        }
        assert!(caminho_seguro("sub/x.py").is_ok() && caminho_seguro("./x.py").is_ok());
    }

    fn pasta_teste(nome: &str, script: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ilhota-ext-{}-{nome}", std::process::id())).join("ext");
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let arq = if cfg!(windows) { "t.bat" } else { "t.sh" };
        std::fs::write(d.join("extensao.toml"), format!("nome = \"T\"\ncomando = \"t\"\nexecutar = \"{arq}\"")).unwrap();
        std::fs::write(d.join(arq), script).unwrap();
        d
    }

    fn script(linhas_win: &str, linhas_sh: &str) -> String {
        if cfg!(windows) { format!("@echo off\r\n{linhas_win}\r\n") } else { format!("{linhas_sh}\n") }
    }

    #[test]
    fn hash_mudou_desliga() {
        let d = pasta_teste("hash", &script("echo oi", "echo oi"));
        let e = carregar(&d).unwrap();
        let ligadas = alternar(&[], &e, true);
        assert!(ligada(&ligadas, &e));
        assert_eq!(verificar(d.parent().unwrap(), &ligadas, std::slice::from_ref(&e)), (ligadas.clone(), vec![]));
        // o arquivo mudou
        std::fs::write(&e.executar, script("echo outra coisa", "echo outra coisa")).unwrap();
        let e2 = carregar(&d).unwrap();
        assert!(!ligada(&ligadas, &e2));
        assert_eq!(verificar(d.parent().unwrap(), &ligadas, &[e2.clone()]), (vec![], vec!["T".to_string()]));
        // o toml mudou
        let e = e2;
        let ligadas = alternar(&ligadas, &e, true);
        std::fs::write(d.join("extensao.toml"), std::fs::read_to_string(d.join("extensao.toml")).unwrap() + "\ndescricao = \"nova\"").unwrap();
        assert_eq!(verificar(d.parent().unwrap(), &ligadas, &[carregar(&d).unwrap()]).1, vec!["T".to_string()]);
        // desligar tira só a dela
        assert!(alternar(&["a:1".into(), chave(&e)], &e, false) == vec!["a:1".to_string()]);
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn falha_de_carregar_nao_tira_da_lista() {
        let d = pasta_teste("quebrada", &script("echo oi", "echo oi"));
        let e = carregar(&d).unwrap();
        let ligadas = alternar(&[], &e, true);
        let base = d.parent().unwrap().to_path_buf();
        // toml em edição: a pasta existe, mas a extensão não carrega agora
        std::fs::write(d.join("extensao.toml"), "nome = ").unwrap();
        assert_eq!(verificar(&base, &ligadas, &[]), (ligadas.clone(), vec![]));
        // pasta removida: sai da lista e avisa
        std::fs::remove_dir_all(&d).unwrap();
        assert_eq!(verificar(&base, &ligadas, &[]), (vec![], vec![e.id.clone()]));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn executar_fora_da_pasta_recusado_ao_carregar() {
        let d = pasta_teste("fora", "x");
        std::fs::write(d.join("extensao.toml"), "nome = \"T\"\nexecutar = \"../t.bat\"").unwrap();
        assert!(carregar(&d).is_err());
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn saida_linha_ou_json() {
        let ttl = Duration::from_secs(900);
        assert_eq!(interpretar("d", "Deploy", "\n  ok: 3 pendentes \nsegunda", ttl), Some(Saida::Aviso("ok: 3 pendentes".into())));
        assert_eq!(interpretar("d", "Deploy", "  \n ", ttl), None);
        let Some(Saida::Atividade(j)) = interpretar("d", "Deploy", "{\"title\":\"Build\",\"progress\":40,\"state\":\"running\"}", ttl) else { panic!("era JSON") };
        assert_eq!((j["id"].as_str(), j["title"].as_str(), j["progress"].as_i64()), (Some("ext-d"), Some("Build"), Some(40)));
        // sem title: usa o nome da extensão
        let Some(Saida::Atividade(j)) = interpretar("d", "Deploy", "{\"state\":\"done\"}", ttl) else { panic!("era JSON") };
        assert_eq!(j["title"], "Deploy");
        // JSON com campo inválido: ignora a rodada; texto que só começa com "{": 1ª linha
        assert!(matches!(interpretar("d", "Deploy", "{\"progress\":true}", ttl), None));
        assert_eq!(interpretar("d", "Deploy", "{não é json", ttl), Some(Saida::Aviso("{não é json".into())));
    }

    #[test]
    fn rodar_saida_limite_e_timeout() {
        let d = pasta_teste("rodar", &script("echo primeira\r\necho segunda", "echo primeira; echo segunda"));
        let e = carregar(&d).unwrap();
        let c = comando(&e, &[]).unwrap();
        let t = rodar(&c, TIMEOUT, MAX_SAIDA).unwrap();
        assert_eq!(t.lines().next(), Some("primeira"));
        // saída cortada no limite
        assert_eq!(rodar(&c, TIMEOUT, 5).unwrap(), "prime");
        // argumentos chegam ao script
        std::fs::write(&e.executar, script("echo %1", "echo $1")).unwrap();
        assert_eq!(rodar(&comando(&e, &["prod".into()]).unwrap(), TIMEOUT, MAX_SAIDA).unwrap().trim(), "prod");
        // timeout
        std::fs::write(&e.executar, script("ping -n 6 127.0.0.1 >nul", "sleep 5")).unwrap();
        let t0 = Instant::now();
        let r = rodar(&comando(&e, &[]).unwrap(), Duration::from_millis(700), MAX_SAIDA);
        assert!(r.is_err() && t0.elapsed() < Duration::from_secs(4), "{r:?}");
        // código de saída diferente de zero é erro
        std::fs::write(&e.executar, script("exit /b 3", "exit 3")).unwrap();
        assert!(rodar(&comando(&e, &[]).unwrap(), TIMEOUT, MAX_SAIDA).is_err());
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }
}
