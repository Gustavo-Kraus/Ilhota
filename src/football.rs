//! Placar do seu time: lê o placar público da ESPN (sem conta) para as ligas
//! escolhidas. Sem jogo perto, olha a cada 15 min; com jogo rolando, a cada
//! 45 s. Só o nome da liga sai do PC (o time é procurado aqui).

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::http;
use crate::platform::WM_APP;

pub const WM_FOOTBALL: u32 = WM_APP + 71;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Pre,
    Live,
    Done,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Match {
    pub id: String,
    pub league: String,
    pub home: String,
    pub away: String,
    pub home_abbr: String,
    pub away_abbr: String,
    pub hs: i32,
    pub aws: i32,
    pub phase: Phase,
    /// "67'", "HT", "FT"...
    pub clock: String,
    /// Início (segundos Unix).
    pub start: i64,
    /// O seu time joga em casa?
    pub mine_home: bool,
}

impl Match {
    pub fn mine(&self) -> &str {
        if self.mine_home { &self.home } else { &self.away }
    }
    /// "FLA 2 × 1 PAL"
    pub fn score(&self) -> String {
        format!("{} {} × {} {}", self.home_abbr, self.hs, self.aws, self.away_abbr)
    }
    /// Gols (seu time, adversário).
    pub fn goals(&self) -> (i32, i32) {
        if self.mine_home { (self.hs, self.aws) } else { (self.aws, self.hs) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Kickoff,
    /// `true` = gol do seu time.
    Goal(bool),
    Final,
}

/// O que mudou entre duas leituras do mesmo jogo.
pub fn events(old: Option<&Match>, new: &Match) -> Vec<Event> {
    let mut out = Vec::new();
    let Some(o) = old.filter(|o| o.id == new.id) else {
        return out; // primeira vez que vemos o jogo: nada de aviso atrasado
    };
    if o.phase == Phase::Pre && new.phase == Phase::Live {
        out.push(Event::Kickoff);
    }
    let (om, ot) = o.goals();
    let (nm, nt) = new.goals();
    for _ in om..nm {
        out.push(Event::Goal(true));
    }
    for _ in ot..nt {
        out.push(Event::Goal(false));
    }
    if o.phase != Phase::Done && new.phase == Phase::Done {
        out.push(Event::Final);
    }
    out
}

fn iso_to_unix(s: &str) -> i64 {
    // "2026-12-03T00:30Z" ou "2026-12-03T00:30:00Z"
    let num = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    let days = crate::countdown::days_from_civil(num(0, 4), num(5, 7), num(8, 10));
    days * 86_400 + num(11, 13) * 3600 + num(14, 16) * 60
}

/// Quão bem um nome de time casa com o que foi pedido: 2 = igual, 1 = prefixo
/// ("atletico" casa com "Atlético-MG"), 0 = não casa.
fn nivel_casa(nome: &str, want: &str) -> u8 {
    let f = crate::launcher::fold(nome);
    if f.is_empty() {
        0
    } else if f == want {
        2
    } else if f.starts_with(&format!("{want} ")) || f.starts_with(&format!("{want}-")) {
        1
    } else {
        0
    }
}

/// Procura o time num placar da ESPN (JSON de `scoreboard`).
pub fn find(j: &serde_json::Value, team: &str, league: &str) -> Vec<Match> {
    let want = crate::launcher::fold(team.trim());
    let mut out: Vec<(u8, Match)> = Vec::new();
    if want.is_empty() {
        return Vec::new();
    }
    let Some(evs) = j.get("events").and_then(|e| e.as_array()) else { return Vec::new() };
    for e in evs {
        let Some(c) = e.get("competitions").and_then(|c| c.get(0)) else { continue };
        let Some(teams) = c.get("competitors").and_then(|t| t.as_array()) else { continue };
        let mut m = Match { id: e.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string(), league: league.to_string(), start: iso_to_unix(e.get("date").and_then(|v| v.as_str()).unwrap_or("")), ..Default::default() };
        let mut nivel = 0u8;
        for t in teams {
            let tm = t.get("team");
            let s = |k: &str| tm.and_then(|x| x.get(k)).and_then(|v| v.as_str()).unwrap_or("").to_string();
            let name = s("displayName");
            let short = s("shortDisplayName");
            let abbr = s("abbreviation");
            let score = t.get("score").and_then(|v| v.as_str()).and_then(|v| v.parse().ok()).unwrap_or(0);
            let home = t.get("homeAway").and_then(|v| v.as_str()) == Some("home");
            let n = [&name, &short, &abbr].iter().map(|x| nivel_casa(x, &want)).max().unwrap_or(0);
            if home {
                (m.home, m.home_abbr, m.hs) = (name, abbr, score);
            } else {
                (m.away, m.away_abbr, m.aws) = (name, abbr, score);
            }
            if n > nivel {
                nivel = n;
                m.mine_home = home;
            }
        }
        if nivel == 0 {
            continue;
        }
        let st = e.get("status");
        let ty = st.and_then(|s| s.get("type"));
        m.phase = match ty.and_then(|t| t.get("state")).and_then(|v| v.as_str()) {
            Some("in") => Phase::Live,
            Some("post") => Phase::Done,
            _ => Phase::Pre,
        };
        m.clock = ty.and_then(|t| t.get("shortDetail")).and_then(|v| v.as_str()).unwrap_or("").to_string();
        out.push((nivel, m));
    }
    // Nome igual ganha de prefixo: só os jogos do melhor casamento seguem adiante
    let melhor = out.iter().map(|(n, _)| *n).max().unwrap_or(0);
    out.into_iter().filter(|(n, _)| *n == melhor).map(|(_, m)| m).collect()
}

/// O jogo que interessa agora: rolando > começa em até 12 h > acabou há até 3 h.
pub fn pick(all: Vec<Match>, now: i64) -> Option<Match> {
    if let Some(m) = all.iter().find(|m| m.phase == Phase::Live) {
        return Some(m.clone());
    }
    let next = all.iter().filter(|m| m.phase == Phase::Pre && m.start >= now - 3600 && m.start - now <= 12 * 3600).min_by_key(|m| m.start);
    if let Some(m) = next {
        return Some(m.clone());
    }
    all.into_iter().filter(|m| m.phase == Phase::Done && now - m.start <= 5 * 3600).max_by_key(|m| m.start)
}

#[derive(Clone)]
pub struct Handle {
    tx: Sender<(String, String)>,
    pub state: Arc<Mutex<Option<Match>>>,
    pub events: Arc<Mutex<Vec<(Event, Match)>>>,
}

impl Handle {
    pub fn start(hwnd: isize, team: String, leagues: String) -> Handle {
        let (tx, rx) = channel::<(String, String)>();
        let state: Arc<Mutex<Option<Match>>> = Arc::new(Mutex::new(None));
        let evq = Arc::new(Mutex::new(Vec::new()));
        let (st, ev) = (state.clone(), evq.clone());
        let _ = std::thread::Builder::new().name("football".into()).spawn(move || {
            let (mut team, mut leagues) = (team, leagues);
            loop {
                let mut live_or_soon = false;
                if !team.trim().is_empty() {
                    let mut all = Vec::new();
                    let mut ok_all = true;
                    for lg in leagues.split(',').map(str::trim).filter(|l| !l.is_empty()) {
                        let url = format!("https://site.api.espn.com/apis/site/v2/sports/soccer/{}/scoreboard", http::encode(lg));
                        match http::get(&url, &[]).ok().filter(|r| r.ok()).and_then(|r| r.json()) {
                            Some(j) => all.extend(find(&j, &team, lg)),
                            None => ok_all = false,
                        }
                    }
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
                    let m = pick(all, now);
                    let mut cur = st.lock().unwrap();
                    // Liga que falhou pode ter o jogo: mantém o estado atual (senão gols e fim da falha somem)
                    let m = if m.is_none() && !ok_all { (*cur).clone() } else { m };
                    live_or_soon = m.as_ref().is_some_and(|m| m.phase == Phase::Live || (m.phase == Phase::Pre && m.start - now <= 15 * 60));
                    let changed = *cur != m;
                    if let Some(new) = &m {
                        let evs = events(cur.as_ref(), new);
                        if !evs.is_empty() {
                            ev.lock().unwrap().extend(evs.into_iter().map(|e| (e, new.clone())));
                        }
                    }
                    *cur = m;
                    drop(cur);
                    if changed {
                        crate::platform::post(hwnd, WM_FOOTBALL, 0, 0);
                    }
                }
                let wait = if team.trim().is_empty() { Duration::from_secs(u32::MAX as u64) } else if live_or_soon { Duration::from_secs(45) } else { Duration::from_secs(900) };
                match rx.recv_timeout(wait) {
                    Ok((t, l)) => {
                        if t != team {
                            *st.lock().unwrap() = None;
                            // sem isso, o novo time sem jogo na janela deixa o placar antigo na tela
                            crate::platform::post(hwnd, WM_FOOTBALL, 0, 0);
                        }
                        (team, leagues) = (t, l);
                        if team.trim().is_empty() {
                            crate::platform::post(hwnd, WM_FOOTBALL, 0, 0);
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Handle { tx, state, events: evq }
    }

    /// Config nova (time ou ligas).
    pub fn set(&self, team: &str, leagues: &str) {
        let _ = self.tx.send((team.to_string(), leagues.to_string()));
    }
}

/// `--futebol` no terminal: mostra o que acharia agora.
pub fn debug(team: &str, leagues: &str) {
    for lg in leagues.split(',').map(str::trim).filter(|l| !l.is_empty()) {
        let url = format!("https://site.api.espn.com/apis/site/v2/sports/soccer/{lg}/scoreboard");
        match http::get(&url, &[]) {
            Ok(r) => {
                let found = r.json().map(|j| find(&j, team, lg)).unwrap_or_default();
                println!("{lg}: HTTP {} · {} jogo(s) do time", r.status, found.len());
                for m in found {
                    println!("  {} ({:?}, {})", m.score(), m.phase, m.clock);
                }
            }
            Err(e) => println!("{lg}: erro {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(state: &str, hs: &str, aws: &str) -> serde_json::Value {
        serde_json::json!({"events": [{
            "id": "1", "date": "2026-12-03T00:30Z",
            "status": {"type": {"state": state, "shortDetail": "67'"}},
            "competitions": [{"competitors": [
                {"homeAway": "home", "score": hs, "team": {"displayName": "Flamengo", "shortDisplayName": "Flamengo", "abbreviation": "FLA"}},
                {"homeAway": "away", "score": aws, "team": {"displayName": "Atlético-MG", "shortDisplayName": "Atlético-MG", "abbreviation": "CAM"}}
            ]}]
        }]})
    }

    #[test]
    fn finds_team_and_events() {
        let pre = find(&board("pre", "0", "0"), "atletico", "bra.1");
        assert_eq!(pre.len(), 1);
        assert!(!pre[0].mine_home);
        assert_eq!(pre[0].start, crate::countdown::days_from_civil(2026, 12, 3) * 86_400 + 30 * 60);
        assert!(find(&board("pre", "0", "0"), "palmeiras", "bra.1").is_empty());
        assert!(find(&board("pre", "0", "0"), "fla", "bra.1")[0].mine_home);
        let live = find(&board("in", "1", "0"), "Atlético-MG", "bra.1").remove(0);
        assert_eq!(events(Some(&pre[0]), &live), vec![Event::Kickoff, Event::Goal(false)]);
        let done = find(&board("post", "1", "2"), "atletico", "bra.1").remove(0);
        assert_eq!(events(Some(&live), &done), vec![Event::Goal(true), Event::Goal(true), Event::Final]);
        assert_eq!(done.score(), "FLA 1 × 2 CAM");
        assert_eq!(done.goals(), (2, 1));
        // jogo novo (outro id) não avisa nada
        assert!(events(None, &done).is_empty());
    }

    #[test]
    fn nome_exato_ganha_de_prefixo() {
        let j = serde_json::json!({"events": [
            {"id": "1", "date": "2026-12-03T00:30Z", "status": {"type": {"state": "pre"}}, "competitions": [{"competitors": [
                {"homeAway": "home", "score": "0", "team": {"displayName": "Atlético-GO", "shortDisplayName": "Atlético-GO", "abbreviation": "ACG"}},
                {"homeAway": "away", "score": "0", "team": {"displayName": "Vasco", "shortDisplayName": "Vasco", "abbreviation": "VAS"}}
            ]}]},
            {"id": "2", "date": "2026-12-04T00:30Z", "status": {"type": {"state": "pre"}}, "competitions": [{"competitors": [
                {"homeAway": "home", "score": "0", "team": {"displayName": "Outro", "shortDisplayName": "Outro", "abbreviation": "OUT"}},
                {"homeAway": "away", "score": "0", "team": {"displayName": "Atlético", "shortDisplayName": "Atlético", "abbreviation": "CAM"}}
            ]}]}
        ]});
        let r = find(&j, "atletico", "bra.1");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].id, "2");
        assert!(!r[0].mine_home);
    }

    #[test]
    fn picks_live_first() {
        let mk = |id: &str, phase, start| Match { id: id.into(), phase, start, ..Default::default() };
        let now = 100_000;
        let v = vec![mk("a", Phase::Done, now - 3600), mk("b", Phase::Pre, now + 600), mk("c", Phase::Live, now - 1800)];
        assert_eq!(pick(v.clone(), now).unwrap().id, "c");
        assert_eq!(pick(v[..2].to_vec(), now).unwrap().id, "b");
        assert_eq!(pick(v[..1].to_vec(), now).unwrap().id, "a");
        assert!(pick(vec![mk("x", Phase::Done, now - 10 * 3600)], now).is_none());
    }
}
