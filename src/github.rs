//! GitHub Actions: workflow rodando aparece na ilha fechada; quando termina,
//! aviso de passou/falhou.
//!
//! Consulta `/repos/{dono}/{repo}/actions/runs` dos repositórios do config. Sem
//! token só funciona com repositórios públicos (60 consultas/hora por IP), por
//! isso usa ETag: resposta "nada mudou" (304) não conta no limite.

use crate::http;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

pub const WM_GITHUB: u32 = WM_APP + 66;

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub repo: String,
    pub name: String,
    pub branch: String,
    /// Segundos rodando (na hora da consulta).
    pub started: Instant,
}

#[derive(Clone, Debug)]
pub struct Done {
    pub repo: String,
    pub name: String,
    pub ok: bool,
    /// "success", "failure", "cancelled"...
    pub conclusion: String,
}

#[derive(Default)]
pub struct State {
    pub running: Vec<Run>,
    pub done: Vec<Done>,
    pub error: Option<String>,
}

pub enum Cmd {
    Config { repos: Vec<String>, token: String, on: bool },
}

pub struct GitHub {
    tx: Sender<Cmd>,
    pub state: Arc<Mutex<State>>,
}

/// "dono/repo, outro/repo" → lista; aceita também a URL do GitHub.
pub fn parse_repos(s: &str) -> Vec<String> {
    s.split([',', ';', ' ', '\n'])
        .map(|r| r.trim().trim_end_matches('/').trim_end_matches(".git"))
        .map(|r| r.strip_prefix("https://github.com/").or_else(|| r.strip_prefix("github.com/")).unwrap_or(r))
        // dono e repo só com letras, números, - _ . (sem ?, #, % nem ..): vão direto na URL da API
        .filter(|r| {
            let p: Vec<&str> = r.split('/').collect();
            p.len() == 2 && p.iter().all(|s| !s.is_empty() && *s != "." && *s != ".." && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        })
        .map(String::from)
        .collect()
}

impl GitHub {
    pub fn start(hwnd: HWND, repos: Vec<String>, token: String, on: bool) -> GitHub {
        let (tx, rx) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let st = state.clone();
        let raw = hwnd.0 as isize;
        let _ = std::thread::Builder::new().name("github".into()).spawn(move || run(rx, st, raw, repos, token, on));
        GitHub { tx, state }
    }

    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

struct Repo {
    etag: Option<String>,
    /// id da execução → (nome, status, branch, início) da última consulta. O início é o do primeiro avistamento.
    runs: HashMap<u64, (String, String, String, Instant)>,
    first: bool,
}

fn run(rx: Receiver<Cmd>, state: Arc<Mutex<State>>, hwnd: isize, mut repos: Vec<String>, mut token: String, mut on: bool) {
    let post = || unsafe {
        let _ = PostMessageW(HWND(hwnd as _), WM_GITHUB, WPARAM(0), LPARAM(0));
    };
    let mut known: HashMap<String, Repo> = HashMap::new();
    let mut wait = Duration::from_secs(3);
    loop {
        match rx.recv_timeout(wait) {
            Ok(Cmd::Config { repos: r, token: t, on: o }) => {
                repos = r;
                token = t;
                on = o;
                known.retain(|k, _| repos.contains(k));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if !on || repos.is_empty() {
            let mut s = state.lock().unwrap();
            if !s.running.is_empty() {
                s.running.clear();
                drop(s);
                post();
            }
            wait = Duration::from_secs(3600);
            continue;
        }
        let mut running = Vec::new();
        let mut done = Vec::new();
        let mut error = None;
        for repo in &repos {
            let k = known.entry(repo.clone()).or_insert(Repo { etag: None, runs: HashMap::new(), first: true });
            let url = format!("https://api.github.com/repos/{repo}/actions/runs?per_page=6");
            let auth = format!("Bearer {}", token.trim());
            let mut h: Vec<(&str, &str)> = vec![("Accept", "application/vnd.github+json"), ("X-GitHub-Api-Version", "2022-11-28")];
            if !token.trim().is_empty() {
                h.push(("Authorization", &auth));
            }
            if let Some(e) = &k.etag {
                h.push(("If-None-Match", e));
            }
            let resp = match http::get(&url, &h) {
                Ok(r) => r,
                Err(e) => {
                    error = Some(e);
                    continue;
                }
            };
            if resp.status == 304 {
                // nada mudou: os que rodavam continuam rodando
                for (name, status, branch, started) in k.runs.values() {
                    if status != "completed" {
                        running.push(Run { repo: short(repo), name: name.clone(), branch: branch.clone(), started: *started });
                    }
                }
                continue;
            }
            if !resp.ok() {
                error = Some(match resp.status {
                    401 => "GitHub: token inválido".into(),
                    403 | 429 => "GitHub: limite de consultas (coloque um token)".into(),
                    404 => format!("GitHub: {repo} não encontrado (privado precisa de token)"),
                    s => format!("GitHub: erro {s}"),
                });
                continue;
            }
            k.etag = resp.etag.clone();
            let Some(j) = resp.json() else { continue };
            let mut now = HashMap::new();
            for r in j["workflow_runs"].as_array().into_iter().flatten() {
                let Some(id) = r["id"].as_u64() else { continue };
                let name = r["name"].as_str().unwrap_or("workflow").to_string();
                let status = r["status"].as_str().unwrap_or("").to_string();
                let branch = r["head_branch"].as_str().unwrap_or("").to_string();
                // quem já estava rodando guarda o início do primeiro avistamento (o cronômetro não zera)
                let started = k.runs.get(&id).filter(|(_, st, _, _)| st != "completed").map(|(_, _, _, t)| *t).unwrap_or_else(|| {
                    r["run_started_at"].as_str().and_then(secs_since).and_then(|s| Instant::now().checked_sub(Duration::from_secs(s))).unwrap_or_else(Instant::now)
                });
                if status != "completed" {
                    running.push(Run { repo: short(repo), name: name.clone(), branch: branch.clone(), started });
                } else if !k.first {
                    // terminou desde a última olhada (estava rodando ou nem tinha aparecido)
                    let was_open = k.runs.get(&id).map(|(_, st, _, _)| st != "completed").unwrap_or(true);
                    let recent = r["updated_at"].as_str().and_then(secs_since).is_some_and(|s| s < 15 * 60);
                    if was_open && recent {
                        let conclusion = r["conclusion"].as_str().unwrap_or("").to_string();
                        done.push(Done { repo: short(repo), name: name.clone(), ok: conclusion == "success", conclusion });
                    }
                }
                now.insert(id, (name, status, branch, started));
            }
            k.runs = now;
            k.first = false;
        }
        let busy = !running.is_empty();
        {
            let mut s = state.lock().unwrap();
            let changed = s.running.iter().map(|r| (&r.repo, &r.name)).ne(running.iter().map(|r| (&r.repo, &r.name))) || !done.is_empty() || s.error != error;
            s.running = running;
            s.done.extend(done);
            s.error = error;
            if changed {
                drop(s);
                post();
            }
        }
        // rodando: olha a cada 20 s; parado, a cada 90 s (cabe no limite sem token)
        wait = Duration::from_secs(if busy { 20 } else { 90 });
    }
}

fn short(repo: &str) -> String {
    repo.rsplit('/').next().unwrap_or(repo).to_string()
}

/// Segundos desde "2026-12-03T12:34:56Z".
fn secs_since(ts: &str) -> Option<u64> {
    let b = ts.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |a: usize, l: usize| ts.get(a..a + l)?.parse::<i64>().ok();
    let days = crate::gcal::days_from_civil(n(0, 4)?, n(5, 2)? as u32, n(8, 2)? as u32);
    let t = days * 86400 + n(11, 2)? * 3600 + n(14, 2)? * 60 + n(17, 2)?;
    let now = crate::gcal::now_unix();
    Some((now - t).max(0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repos() {
        assert_eq!(parse_repos("a/b, https://github.com/c/d.git ; lixo"), vec!["a/b", "c/d"]);
        assert!(parse_repos("").is_empty());
    }

    #[test]
    fn repos_seguros() {
        // ?, #, %, .. ou barra sobrando não podem ir para a URL da API
        assert_eq!(parse_repos("a/b?x, c/d#e, f/%2e, g/.., h/i/j, k/"), Vec::<String>::new());
        assert_eq!(parse_repos("dono.x/repo_1-2"), vec!["dono.x/repo_1-2"]);
    }

    #[test]
    fn since() {
        assert!(secs_since("2000-01-01T00:00:00Z").unwrap() > 800_000_000);
    }
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn etag() {
        let url = "https://api.github.com/repos/rust-lang/rustlings/actions/runs?per_page=2";
        let h = [("Accept", "application/vnd.github+json")];
        let r = crate::http::get(url, &h).unwrap();
        let j = r.json().unwrap();
        println!("status {} etag {:?} runs {}", r.status, r.etag, j["workflow_runs"].as_array().map(|a| a.len()).unwrap_or(0));
        println!("primeiro: {} {}", j["workflow_runs"][0]["name"], j["workflow_runs"][0]["status"]);
        let e = r.etag.unwrap();
        let r2 = crate::http::get(url, &[("Accept", "application/vnd.github+json"), ("If-None-Match", &e)]).unwrap();
        println!("de novo: status {}", r2.status);
    }
}
