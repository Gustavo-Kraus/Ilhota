//! Cotações (dólar, euro, bitcoin...) em reais, da AwesomeAPI (pública, sem
//! chave), a cada 5 minutos. Aparecem na aba Hoje, opcionalmente no selo da ilha
//! fechada, e avisam quando passam de um valor (`quote_alerts`). Só informativo.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::http;
use crate::platform::WM_APP;

pub const WM_QUOTES: u32 = WM_APP + 75;

#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    /// "USD", "EUR", "BTC".
    pub code: String,
    /// Em reais.
    pub value: f64,
    /// Variação do dia em %.
    pub pct: f64,
}

/// Regra de aviso: "USD > 5.80".
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub code: String,
    pub above: bool,
    pub limit: f64,
}

/// Códigos da config ("dólar, euro, btc" → USD, EUR, BTC).
pub fn codes(s: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for w in s.split([',', ';', ' ']).map(str::trim).filter(|w| !w.is_empty()) {
        let c = match crate::launcher::fold(w).as_str() {
            "dolar" | "usd" | "us$" => "USD".to_string(),
            "euro" | "eur" | "€" => "EUR".to_string(),
            "bitcoin" | "btc" => "BTC".to_string(),
            "libra" | "gbp" => "GBP".to_string(),
            "ethereum" | "eth" => "ETH".to_string(),
            other => other.to_uppercase(),
        };
        if c.chars().all(|ch| ch.is_ascii_alphanumeric()) && (2..=5).contains(&c.len()) && !v.contains(&c) {
            v.push(c);
        }
    }
    v
}

/// "USD > 5,80, BTC < 250000" → regras.
pub fn alerts(s: &str) -> Vec<Alert> {
    s.split([';', '\n'])
        .flat_map(|part| {
            // vírgula separa regras, mas também é decimal: "USD > 5,80, EUR < 6"
            let mut out = Vec::new();
            let mut cur = String::new();
            for piece in part.split(',') {
                let starts_new = piece.trim_start().chars().next().is_some_and(|c| c.is_alphabetic());
                if starts_new && !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                if !cur.is_empty() {
                    cur.push('.');
                }
                cur.push_str(piece.trim());
            }
            if !cur.is_empty() {
                out.push(cur);
            }
            out
        })
        .filter_map(|r| {
            let (i, above) = r.find('>').map(|i| (i, true)).or_else(|| r.find('<').map(|i| (i, false)))?;
            let code = codes(&r[..i]).into_iter().next()?;
            let num: String = r[i + 1..].trim().replace(' ', "");
            // "5.80" / "250.000" (milhar) / "5,80" já virou "5.80"
            // ponto de milhar: "250.000" (ou mais de um ponto)
            let thousands = num.matches('.').count() > 1 || num.split_once('.').is_some_and(|(_, f)| f.len() == 3);
            let num = if thousands { num.replace('.', "") } else { num };
            let limit = num.parse::<f64>().ok()?;
            Some(Alert { code, above, limit })
        })
        .collect()
}

pub fn url(codes: &[String]) -> String {
    let pairs: Vec<String> = codes.iter().map(|c| format!("{c}-BRL")).collect();
    format!("https://economia.awesomeapi.com.br/json/last/{}", pairs.join(","))
}

pub fn parse(j: &serde_json::Value, codes: &[String]) -> Vec<Quote> {
    codes
        .iter()
        .filter_map(|c| {
            let o = j.get(format!("{c}BRL"))?;
            let num = |k: &str| o.get(k).and_then(|v| v.as_str()).and_then(|s| s.parse::<f64>().ok());
            Some(Quote { code: c.clone(), value: num("bid")?, pct: num("pctChange").unwrap_or(0.0) })
        })
        .collect()
}

fn br(v: f64, dec: usize) -> String {
    let s = format!("{v:.dec$}");
    let (int, frac) = s.split_once('.').map(|(a, b)| (a.to_string(), Some(b.to_string()))).unwrap_or((s.clone(), None));
    let neg = int.starts_with('-');
    let digits: Vec<char> = int.trim_start_matches('-').chars().collect();
    let mut out = String::new();
    for (i, ch) in digits.iter().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(*ch);
    }
    format!("{}{}{}", if neg { "-" } else { "" }, out, frac.map(|f| format!(",{f}")).unwrap_or_default())
}

/// Valor curto: "US$ 5,70", "€ 6,18", "BTC 275,5 mil".
pub fn money(q: &Quote) -> String {
    let v = if q.value >= 10_000.0 { format!("{} mil", br(q.value / 1000.0, 1)) } else { br(q.value, 2) };
    match q.code.as_str() {
        "USD" => format!("US$ {v}"),
        "EUR" => format!("€ {v}"),
        c => format!("{c} {v}"),
    }
}

/// "▲0,8%" / "▼7,9%".
pub fn change(q: &Quote) -> String {
    format!("{}{}%", if q.pct >= 0.0 { "▲" } else { "▼" }, br(q.pct.abs(), 1))
}

/// Linhas da aba Hoje (uma por cotação).
pub fn line(list: &[Quote]) -> String {
    list.iter().map(|q| format!("{}  {}", money(q), change(q))).collect::<Vec<_>>().join("\n")
}

/// Avisos que dispararam agora. `armed` guarda quais regras podem avisar
/// (desarma ao avisar, rearma quando o valor volta).
pub fn fired(rules: &[Alert], list: &[Quote], armed: &mut Vec<bool>) -> Vec<(Alert, Quote)> {
    armed.resize(rules.len(), true);
    let mut out = Vec::new();
    for (i, r) in rules.iter().enumerate() {
        let Some(q) = list.iter().find(|q| q.code == r.code) else { continue };
        let hit = if r.above { q.value > r.limit } else { q.value < r.limit };
        if hit && armed[i] {
            armed[i] = false;
            out.push((r.clone(), q.clone()));
        } else if !hit {
            armed[i] = true;
        }
    }
    out
}

/// Ao mudar as regras: regra igual à anterior mantém o estado de aviso (senão
/// repetiria o aviso); regra nova ou alterada começa armada.
fn rearma(antigas: &[Alert], novas: &[Alert], armed: &[bool]) -> Vec<bool> {
    novas.iter().map(|n| antigas.iter().position(|a| a == n).and_then(|j| armed.get(j).copied()).unwrap_or(true)).collect()
}

pub struct Handle {
    tx: Sender<(String, String)>,
    pub state: Arc<Mutex<Vec<Quote>>>,
    pub alerts: Arc<Mutex<Vec<(Alert, Quote)>>>,
}

impl Handle {
    pub fn start(hwnd: isize, list: String, rules: String) -> Handle {
        let (tx, rx) = channel::<(String, String)>();
        let state: Arc<Mutex<Vec<Quote>>> = Arc::new(Mutex::new(Vec::new()));
        let fired_q: Arc<Mutex<Vec<(Alert, Quote)>>> = Arc::new(Mutex::new(Vec::new()));
        let (st, fq) = (state.clone(), fired_q.clone());
        let _ = std::thread::Builder::new().name("quotes".into()).spawn(move || {
            let (mut list, mut rules) = (list, rules);
            let mut armed: Vec<bool> = Vec::new();
            loop {
                let cs = codes(&list);
                let rs = alerts(&rules);
                let mut all = cs.clone();
                for r in &rs {
                    if !all.contains(&r.code) {
                        all.push(r.code.clone());
                    }
                }
                if !all.is_empty() {
                    if let Some(j) = http::get(&url(&all), &[]).ok().filter(|r| r.ok()).and_then(|r| r.json()) {
                        let got = parse(&j, &all);
                        let hits = fired(&rs, &got, &mut armed);
                        let shown: Vec<Quote> = got.iter().filter(|q| cs.contains(&q.code)).cloned().collect();
                        let changed = {
                            let mut cur = st.lock().unwrap();
                            let c = *cur != shown;
                            *cur = shown;
                            c
                        };
                        if !hits.is_empty() {
                            fq.lock().unwrap().extend(hits);
                        }
                        if changed || !fq.lock().unwrap().is_empty() {
                            crate::platform::post(hwnd, WM_QUOTES, 0, 0);
                        }
                    }
                } else if !st.lock().unwrap().is_empty() {
                    st.lock().unwrap().clear();
                    crate::platform::post(hwnd, WM_QUOTES, 0, 0);
                }
                match rx.recv_timeout(Duration::from_secs(300)) {
                    Ok((l, r)) => {
                        list = l;
                        if r != rules {
                            armed = rearma(&alerts(&rules), &alerts(&r), &armed);
                        }
                        rules = r;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Handle { tx, state, alerts: fired_q }
    }

    pub fn set(&self, list: &str, rules: &str) {
        let _ = self.tx.send((list.to_string(), rules.to_string()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_and_alerts() {
        assert_eq!(codes("dólar, Euro btc,usd"), vec!["USD", "EUR", "BTC"]);
        let rs = alerts("USD > 5,80, BTC < 250.000; euro>6.5");
        assert_eq!(rs, vec![Alert { code: "USD".into(), above: true, limit: 5.8 }, Alert { code: "BTC".into(), above: false, limit: 250000.0 }, Alert { code: "EUR".into(), above: true, limit: 6.5 }]);
        let j = serde_json::json!({"USDBRL": {"bid": "5.704", "pctChange": "0.775605"}, "BTCBRL": {"bid": "275465", "pctChange": "-7.907"}});
        let cs = codes("USD, EUR, BTC");
        let q = parse(&j, &cs);
        assert_eq!(q.len(), 2);
        assert_eq!(line(&q), "US$ 5,70  ▲0,8%\nBTC 275,5 mil  ▼7,9%");
        assert_eq!(url(&cs), "https://economia.awesomeapi.com.br/json/last/USD-BRL,EUR-BRL,BTC-BRL");
        // regra inalterada mantém o desarme; a alterada começa armada
        let a = alerts("USD > 5.5; EUR > 6");
        let b = alerts("EUR > 6; USD > 5.5");
        assert_eq!(rearma(&a, &b, &[false, true]), vec![true, false]);
        assert_eq!(rearma(&a, &alerts("USD > 5.6"), &[false, true]), vec![true]);
        // avisa uma vez, rearma quando volta
        let mut armed = Vec::new();
        let rule = alerts("USD > 5.5");
        assert_eq!(fired(&rule, &q, &mut armed).len(), 1);
        assert!(fired(&rule, &q, &mut armed).is_empty());
        let low = vec![Quote { code: "USD".into(), value: 5.2, pct: 0.0 }];
        assert!(fired(&rule, &low, &mut armed).is_empty());
        assert_eq!(fired(&rule, &q, &mut armed).len(), 1);
        assert_eq!(br(1234567.891, 2), "1.234.567,89");
    }
}
