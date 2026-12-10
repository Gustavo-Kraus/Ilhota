//! Atividades ao vivo: qualquer programa ou script do PC mostra na ilha algo
//! que está acontecendo (build, render, deploy...), com progresso, botões e
//! aviso no fim.
//!
//!   POST http://127.0.0.1:47821/activity
//!     {"id":"build","title":"cargo build","detail":"compilando","progress":40,
//!      "icon":"code","buttons":[{"id":"stop","label":"Parar"},{"label":"Log","open":"C:/log.txt"}]}
//!   POST .../activity {"id":"build","state":"done","detail":"2m13s"}   (ou "failed", "end")
//!   GET  .../activity?id=build&progress=55            (mesmo, pela URL)
//!   GET  .../activity/clicks?id=build                 → {"clicks":["stop"]}
//!   GET  .../activities                               → lista
//!
//!   ilhota.exe --activity build --title "cargo build" --progress 40
//!   ilhota.exe --run -- cargo build --release         (mostra enquanto roda; --oculto: sem janela)
//!
//! Este arquivo não usa nada do Windows: o modelo, o JSON e o `--run` servem
//! igual no Linux. Só quem avisa a janela (api.rs) é do sistema.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Até quantas atividades ficam abertas ao mesmo tempo.
const MAX: usize = 12;
/// Sem notícia por esse tempo, a atividade some (o script morreu sem avisar).
pub const DEFAULT_TTL: u64 = 15 * 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    /// Volta em /activity/clicks quando clicado.
    pub id: String,
    pub label: String,
    /// Caminho ou URL para abrir direto (sem precisar do script).
    pub open: String,
}

#[derive(Clone, Debug)]
pub struct Activity {
    pub id: String,
    pub title: String,
    pub detail: String,
    /// 0..1; `None` = sem barra (mostra o tempo rodando).
    pub progress: Option<f32>,
    pub icon: String,
    pub buttons: Vec<Button>,
    pub started: Instant,
    pub updated: Instant,
    pub ttl: Duration,
}

impl PartialEq for Activity {
    fn eq(&self, o: &Self) -> bool {
        self.id == o.id && self.title == o.title && self.detail == o.detail && self.progress == o.progress && self.icon == o.icon && self.buttons == o.buttons
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum End {
    Done,
    Failed,
    /// Some sem aviso.
    Quiet,
}

/// Terminou: vira aviso na ilha.
#[derive(Clone, Debug, PartialEq)]
pub struct Ended {
    pub title: String,
    pub detail: String,
    pub how: End,
    pub took: Duration,
}

#[derive(Default)]
pub struct Store {
    pub list: Vec<Activity>,
    pub ended: Vec<Ended>,
    clicks: HashMap<String, Vec<String>>,
    /// Fechadas pelo X há pouco: o "dismiss" fica até o script ler (prune não o apaga).
    fechadas: HashMap<String, Instant>,
}

pub type Shared = Arc<Mutex<Store>>;

pub fn shared() -> Shared {
    Arc::new(Mutex::new(Store::default()))
}

/// Pedido já lido (do JSON ou da URL). Campos `None` não mudam.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Update {
    pub id: String,
    pub title: Option<String>,
    pub detail: Option<String>,
    /// `Some(None)` tira a barra.
    pub progress: Option<Option<f32>>,
    pub icon: Option<String>,
    pub buttons: Option<Vec<Button>>,
    pub state: Option<End>,
    pub ttl: Option<u64>,
}

fn clip(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

/// 0..1, 0..100 ou "40%".
pub fn parse_progress(v: &serde_json::Value) -> Option<Option<f32>> {
    let n = match v {
        serde_json::Value::Null => return Some(None),
        serde_json::Value::Number(n) => n.as_f64()? as f32,
        serde_json::Value::String(s) => {
            let t = s.trim().trim_end_matches('%');
            if t.is_empty() {
                return Some(None);
            }
            let x: f32 = t.parse().ok()?;
            // "nan" passa no parse: NaN não pode virar progresso (repintaria sem parar)
            if !x.is_finite() {
                return None;
            }
            if s.contains('%') {
                return Some(Some((x / 100.0).clamp(0.0, 1.0)));
            }
            x
        }
        _ => return None,
    };
    Some(Some(if n > 1.0 { n / 100.0 } else { n }.clamp(0.0, 1.0)))
}

fn parse_state(s: &str) -> Option<Option<End>> {
    Some(match s.trim().to_lowercase().as_str() {
        "" | "running" | "run" | "start" | "update" => None,
        "done" | "ok" | "success" | "finished" | "fim" => Some(End::Done),
        "failed" | "fail" | "error" | "erro" | "falhou" => Some(End::Failed),
        "end" | "close" | "remove" | "cancel" | "cancelled" => Some(End::Quiet),
        _ => return None,
    })
}

impl Update {
    pub fn from_json(j: &serde_json::Value) -> Result<Update, String> {
        let s = |k: &str| j.get(k).and_then(|v| v.as_str());
        let id = clip(s("id").ok_or("falta id")?, 80);
        if id.is_empty() {
            return Err("falta id".into());
        }
        let mut u = Update { id, ..Default::default() };
        u.title = s("title").map(|v| clip(v, 160));
        u.detail = s("detail").or(s("body")).map(|v| clip(v, 200));
        u.icon = s("icon").map(|v| clip(v, 30));
        if let Some(p) = j.get("progress") {
            u.progress = Some(parse_progress(p).ok_or("progress inválido")?);
        }
        if let Some(st) = s("state") {
            u.state = parse_state(st).ok_or("state: running, done, failed ou end")?;
        }
        u.ttl = j.get("ttl").and_then(|v| v.as_u64());
        if let Some(arr) = j.get("buttons").and_then(|v| v.as_array()) {
            let mut bs = Vec::new();
            for (i, b) in arr.iter().take(3).enumerate() {
                let label = clip(b.get("label").and_then(|v| v.as_str()).unwrap_or(""), 24);
                if label.is_empty() {
                    continue;
                }
                let id = b.get("id").and_then(|v| v.as_str()).map(|v| clip(v, 40)).unwrap_or_else(|| format!("b{i}"));
                let open = clip(b.get("open").and_then(|v| v.as_str()).unwrap_or(""), 1000);
                bs.push(Button { id, label, open });
            }
            u.buttons = Some(bs);
        }
        Ok(u)
    }

    /// `id=build&title=...&progress=40&state=done` (já decodificado).
    pub fn from_query(get: impl Fn(&str) -> Option<String>) -> Result<Update, String> {
        let mut j = serde_json::Map::new();
        for k in ["id", "title", "detail", "body", "icon", "state", "progress"] {
            if let Some(v) = get(k) {
                j.insert(k.into(), serde_json::Value::String(v));
            }
        }
        if let Some(t) = get("ttl").and_then(|v| v.parse::<u64>().ok()) {
            j.insert("ttl".into(), t.into());
        }
        Update::from_json(&serde_json::Value::Object(j))
    }
}

impl Store {
    /// Aplica; devolve `true` se algo mudou na tela.
    pub fn apply(&mut self, u: Update) -> bool {
        let now = Instant::now();
        let pos = self.list.iter().position(|a| a.id == u.id);
        if let Some(how) = u.state {
            let Some(p) = pos else {
                // terminou sem ter começado (ex.: só manda o "done"): só o aviso
                if how != End::Quiet {
                    self.ended.push(Ended { title: u.title.unwrap_or(u.id), detail: u.detail.unwrap_or_default(), how, took: Duration::ZERO });
                    return true;
                }
                return false;
            };
            let a = self.list.remove(p);
            self.clicks.remove(&a.id);
            if how != End::Quiet {
                self.ended.push(Ended { title: u.title.unwrap_or(a.title), detail: u.detail.unwrap_or_default(), how, took: a.started.elapsed() });
            }
            return true;
        }
        let a = match pos {
            Some(p) => &mut self.list[p],
            None => {
                if self.list.len() >= MAX {
                    // a mais velha sem notícia sai
                    // prefere sair a que não tem botão (quem tem botão ainda pode estar rodando)
                    if let Some(old) = self.list.iter().enumerate().min_by_key(|(_, a)| (!a.buttons.is_empty(), a.updated)).map(|(i, _)| i) {
                        let saiu = self.list.remove(old);
                        self.clicks.remove(&saiu.id);
                    }
                }
                self.list.push(Activity { id: u.id.clone(), title: u.id.clone(), detail: String::new(), progress: None, icon: String::new(), buttons: Vec::new(), started: now, updated: now, ttl: Duration::from_secs(DEFAULT_TTL) });
                self.list.last_mut().unwrap()
            }
        };
        let before = a.clone();
        if let Some(t) = u.title.filter(|t| !t.is_empty()) {
            a.title = t;
        }
        if let Some(d) = u.detail {
            a.detail = d;
        }
        if let Some(p) = u.progress {
            a.progress = p;
        }
        if let Some(i) = u.icon {
            a.icon = i;
        }
        if let Some(b) = u.buttons {
            a.buttons = b;
        }
        if let Some(t) = u.ttl {
            a.ttl = Duration::from_secs(t.clamp(10, 24 * 3600));
        }
        a.updated = now;
        pos.is_none() || before != *a
    }

    /// Tira as que pararam de dar notícia. `true` se tirou alguma.
    pub fn prune(&mut self) -> bool {
        let n = self.list.len();
        self.list.retain(|a| a.updated.elapsed() < a.ttl);
        let ids: Vec<String> = self.list.iter().map(|a| a.id.clone()).collect();
        let fechadas = &self.fechadas;
        self.clicks.retain(|k, _| ids.contains(k) || fechadas.get(k).is_some_and(|t| t.elapsed() < Duration::from_secs(10)));
        self.fechadas.retain(|_, t| t.elapsed() < Duration::from_secs(10));
        self.list.len() != n
    }

    pub fn click(&mut self, id: &str, button: &str) {
        let v = self.clicks.entry(id.to_string()).or_default();
        if v.len() < 20 {
            v.push(button.to_string());
        }
    }

    pub fn take_clicks(&mut self, id: &str) -> Vec<String> {
        self.clicks.remove(id).unwrap_or_default()
    }

    /// Fechada pelo X na ilha: some e o script fica sabendo ("dismiss").
    pub fn dismiss(&mut self, id: &str) {
        self.list.retain(|a| a.id != id);
        self.click(id, "dismiss");
        self.fechadas.insert(id.to_string(), Instant::now());
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::Value::Array(
            self.list
                .iter()
                .map(|a| serde_json::json!({"id": a.id, "title": a.title, "detail": a.detail, "progress": a.progress, "icon": a.icon, "seconds": a.started.elapsed().as_secs()}))
                .collect(),
        )
    }
}

/// "2:13", "1:02:03", "45 s".
pub fn took_text(d: Duration) -> String {
    let t = d.as_secs();
    if t < 60 {
        format!("{t} s")
    } else if t < 3600 {
        format!("{}:{:02}", t / 60, t % 60)
    } else {
        format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
    }
}

/// Último "NN%" de uma linha de saída (cargo, ffmpeg, pip...).
pub fn percent_in(line: &str) -> Option<f32> {
    let b = line.as_bytes();
    let mut best = None;
    for (i, c) in b.iter().enumerate() {
        if *c != b'%' {
            continue;
        }
        let mut j = i;
        while j > 0 && (b[j - 1].is_ascii_digit() || b[j - 1] == b'.' || b[j - 1] == b',') {
            j -= 1;
        }
        if j < i {
            if let Ok(v) = line[j..i].replace(',', ".").parse::<f32>() {
                if (0.0..=100.0).contains(&v) {
                    best = Some(v / 100.0);
                }
            }
        }
    }
    best
}

/// "[ 12/340]" ou "12/340" (cargo, ninja, make -j...).
pub fn fraction_in(line: &str) -> Option<f32> {
    let t = line.trim_start().trim_start_matches(['[', '(', ' ']);
    let end = t.find(|c: char| !(c.is_ascii_digit() || c == '/' || c == ' ')).unwrap_or(t.len());
    let (a, b) = t[..end].split_once('/')?;
    let (a, b): (f32, f32) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (b > 0.0 && a <= b).then_some(a / b)
}

// ---------- linha de comando ----------

/// `--activity id [--title t] [--detail d] [--progress n] [--icon i] [--ttl s]
/// [--button "Rótulo=url"] [--done|--fail|--end]` → JSON para o POST.
pub fn cli_json(args: &[String]) -> Result<serde_json::Value, String> {
    let mut it = args.iter();
    let id = it.next().filter(|s| !s.starts_with("--")).ok_or("uso: --activity <id> [--title ...] [--progress 40] [--done|--fail|--end]")?;
    let mut j = serde_json::json!({ "id": id });
    let mut buttons = Vec::new();
    while let Some(a) = it.next() {
        let mut val = |k: &str| it.next().cloned().ok_or(format!("{a}: falta o valor ({k})"));
        match a.as_str() {
            "--title" => j["title"] = val("título")?.into(),
            "--detail" => j["detail"] = val("detalhe")?.into(),
            "--progress" => j["progress"] = val("0-100")?.into(),
            "--icon" => j["icon"] = val("ícone")?.into(),
            "--ttl" => j["ttl"] = val("segundos")?.parse::<u64>().map_err(|_| "--ttl: segundos")?.into(),
            "--button" => {
                let v = val("Rótulo=url")?;
                let (label, open) = v.split_once('=').unwrap_or((&v, ""));
                buttons.push(serde_json::json!({ "label": label, "open": open, "id": label.to_lowercase() }));
            }
            "--done" => j["state"] = "done".into(),
            "--fail" | "--failed" => j["state"] = "failed".into(),
            "--end" => j["state"] = "end".into(),
            o => return Err(format!("opção desconhecida: {o}")),
        }
    }
    if !buttons.is_empty() {
        j["buttons"] = buttons.into();
    }
    Ok(j)
}

/// `--run [--title t] [--id x] -- comando args...`: roda, mostra na ilha
/// enquanto roda (tempo, e progresso se a saída tiver "NN%" ou "12/340"), com
/// botão Parar, e avisa no fim. Devolve o código de saída do comando.
/// `post(json)` manda para a ilha; `clicks(id)` lê os cliques.
/// Mata o processo e, no Windows, os netos (cargo->rustc, cmd /c->programa): senão o pipe fica aberto.
fn mata_arvore(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("taskkill").args(["/T", "/F", "/PID", &child.id().to_string()]).creation_flags(0x0800_0000).status();
    }
    let _ = child.kill();
}

pub fn run_cli(args: &[String], post: impl Fn(&serde_json::Value) -> Result<(), String>, clicks: impl Fn(&str) -> Vec<String>) -> i32 {
    use std::io::BufReader;
    use std::process::{Command, Stdio};
    let mut title = None;
    let mut id = None;
    let mut oculto = false;
    let mut i = 0;
    while i < args.len() && args[i] != "--" {
        match args[i].as_str() {
            "--title" => {
                title = args.get(i + 1).cloned();
                i += 1;
            }
            "--id" => {
                id = args.get(i + 1).cloned();
                i += 1;
            }
            // sem janela de console para o comando (quem chama é um app sem console)
            "--oculto" => oculto = true,
            _ => break,
        }
        i += 1;
    }
    if args.get(i).map(String::as_str) == Some("--") {
        i += 1;
    }
    let cmd = &args[i.min(args.len())..];
    let Some(prog) = cmd.first() else {
        eprintln!("uso: ilhota --run [--title \"Build\"] -- comando args...");
        return 2;
    };
    let title = title.unwrap_or_else(|| cmd.iter().take(3).cloned().collect::<Vec<_>>().join(" "));
    let id = id.unwrap_or_else(|| format!("run-{}", std::process::id()));
    let mut c = Command::new(prog);
    c.args(&cmd[1..]).stdout(Stdio::piped()).stderr(Stdio::piped());
    if oculto {
        c.stdin(Stdio::null());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000);
    }
    let mut child = match c.spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("não consegui rodar {prog}: {e}");
            return 127;
        }
    };
    let start = serde_json::json!({ "id": id, "title": title, "detail": "", "progress": null, "icon": "code",
        "buttons": [{ "id": "stop", "label": "Parar" }], "ttl": 120 });
    let online = post(&start).is_ok();
    // saída: repassa para o terminal e procura progresso
    let last: Arc<Mutex<(Option<f32>, String)>> = Arc::new(Mutex::new((None, String::new())));
    let mut readers = Vec::new();
    for (pipe, err) in [(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), false), (child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>), true)] {
        let Some(pipe) = pipe else { continue };
        let last = last.clone();
        readers.push(std::thread::spawn(move || {
            // linhas com \r (barras de progresso) contam como linhas
            let mut rd = BufReader::new(pipe);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                let mut byte = [0u8; 1];
                let mut got = false;
                while let Ok(1) = std::io::Read::read(&mut rd, &mut byte) {
                    got = true;
                    buf.push(byte[0]);
                    if byte[0] == b'\n' || byte[0] == b'\r' {
                        break;
                    }
                }
                if !got {
                    break;
                }
                use std::io::Write;
                if err {
                    let _ = std::io::stderr().write_all(&buf);
                } else {
                    let _ = std::io::stdout().write_all(&buf);
                }
                let line = String::from_utf8_lossy(&buf).trim().to_string();
                if line.is_empty() {
                    continue;
                }
                let p = percent_in(&line).or_else(|| fraction_in(&line));
                let mut g = last.lock().unwrap();
                if p.is_some() {
                    g.0 = p;
                }
                g.1 = line.chars().take(90).collect();
            }
        }));
    }
    let t0 = Instant::now();
    let mut sent: (Option<f32>, String) = (None, String::new());
    let mut stopped = false;
    let mut ultimo_post = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {}
            Err(_) => {
                mata_arvore(&mut child);
                break child.wait().ok();
            }
        }
        std::thread::sleep(Duration::from_millis(500));
        if !online {
            continue;
        }
        if clicks(&id).iter().any(|c| c == "stop" || c == "dismiss") {
            stopped = true;
            mata_arvore(&mut child);
            continue;
        }
        let now = last.lock().unwrap().clone();
        // manda só o que mudou (e um "estou vivo" a cada 30 s)
        if now != sent || ultimo_post.elapsed() >= Duration::from_secs(30) {
            let _ = post(&serde_json::json!({ "id": id, "progress": now.0, "detail": now.1 }));
            sent = now;
            ultimo_post = Instant::now();
        }
    };
    // um neto órfão pode segurar o pipe: espera só um pouco, sem travar o aviso de fim
    let prazo = Instant::now() + Duration::from_secs(2);
    while readers.iter().any(|r| !r.is_finished()) && Instant::now() < prazo {
        std::thread::sleep(Duration::from_millis(50));
    }
    for r in readers.into_iter().filter(|r| r.is_finished()) {
        let _ = r.join();
    }
    let code = status.and_then(|s| s.code()).unwrap_or(1);
    let took = took_text(t0.elapsed());
    let end = if stopped {
        serde_json::json!({ "id": id, "state": "failed", "title": format!("{title} parado"), "detail": took })
    } else if code == 0 {
        serde_json::json!({ "id": id, "state": "done", "title": format!("{title} terminou"), "detail": took })
    } else {
        serde_json::json!({ "id": id, "state": "failed", "title": format!("{title} falhou"), "detail": format!("código {code} · {took}") })
    };
    if online {
        let _ = post(&end);
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn progress_forms() {
        assert_eq!(parse_progress(&json!(0.4)), Some(Some(0.4)));
        assert_eq!(parse_progress(&json!(40)), Some(Some(0.4)));
        assert_eq!(parse_progress(&json!("40%")), Some(Some(0.4)));
        assert_eq!(parse_progress(&json!(null)), Some(None));
        assert_eq!(parse_progress(&json!(true)), None);
        // "nan" e "nan%" não viram progresso
        assert_eq!(parse_progress(&json!("nan")), None);
        assert_eq!(parse_progress(&json!("nan%")), None);
    }

    #[test]
    fn lifecycle() {
        let mut s = Store::default();
        let u = Update::from_json(&json!({"id":"b","title":"Build","progress":10,"buttons":[{"id":"stop","label":"Parar"}]})).unwrap();
        assert!(s.apply(u));
        assert_eq!(s.list[0].progress, Some(0.1));
        assert_eq!(s.list[0].buttons[0].id, "stop");
        // mesma coisa de novo: nada muda
        assert!(!s.apply(Update::from_json(&json!({"id":"b","progress":10})).unwrap()));
        s.click("b", "stop");
        assert_eq!(s.take_clicks("b"), vec!["stop"]);
        assert!(s.take_clicks("b").is_empty());
        assert!(s.apply(Update::from_json(&json!({"id":"b","state":"done","detail":"2m"})).unwrap()));
        assert!(s.list.is_empty());
        assert_eq!(s.ended[0].title, "Build");
        assert_eq!(s.ended[0].how, End::Done);
        // "end" some sem aviso
        s.ended.clear();
        s.apply(Update::from_json(&json!({"id":"x"})).unwrap());
        s.apply(Update::from_json(&json!({"id":"x","state":"end"})).unwrap());
        assert!(s.list.is_empty() && s.ended.is_empty());
        assert!(Update::from_json(&json!({"title":"sem id"})).is_err());
        assert!(Update::from_json(&json!({"id":"a","state":"???"})).is_err());
    }

    #[test]
    fn query_and_cli() {
        let q = |k: &str| match k {
            "id" => Some("r".to_string()),
            "progress" => Some("55".to_string()),
            _ => None,
        };
        let u = Update::from_query(q).unwrap();
        assert_eq!(u.progress, Some(Some(0.55)));
        let a: Vec<String> = ["b", "--title", "Render", "--progress", "30", "--button", "Abrir=C:/x.mp4", "--done"].iter().map(|s| s.to_string()).collect();
        let j = cli_json(&a).unwrap();
        assert_eq!(j["state"], "done");
        assert_eq!(j["buttons"][0]["open"], "C:/x.mp4");
        let u = Update::from_json(&j).unwrap();
        assert_eq!(u.progress, Some(Some(0.3)));
    }

    #[test]
    fn output_progress() {
        assert_eq!(percent_in("Downloading  42% |####"), Some(0.42));
        assert_eq!(percent_in("frame= 10 fps=30 1.5%"), Some(0.015));
        assert_eq!(percent_in("nada aqui"), None);
        assert_eq!(fraction_in("[ 12/48] Compiling serde"), Some(0.25));
        assert_eq!(fraction_in("Building [=====>   ] 120/400: serde"), None);
    }
}
