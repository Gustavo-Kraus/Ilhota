//! Notas e tarefas rápidas da aba Notas, salvas em `notas.json` ao lado do config.
//!
//! Cada nota pode ter um lembrete: o sino troca entre sem lembrete, 15 min,
//! 1 h, 3 h e amanhã às 9h. Na hora, a ilha mostra um aviso.

use serde::{Deserialize, Serialize};

/// Máximo de notas guardadas (a lista é para coisas rápidas).
pub const MAX: usize = 40;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub text: String,
    #[serde(default)]
    pub done: bool,
    /// Lembrete: segundos Unix (hora local não importa, é um instante).
    #[serde(default)]
    pub remind_at: Option<i64>,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Store {
    pub items: Vec<Note>,
}

fn path() -> std::path::PathBuf {
    crate::config::dir().join("notas.json")
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Store {
    pub fn load() -> Store {
        let p = path();
        let Ok(t) = std::fs::read_to_string(&p) else { return Store::default() };
        serde_json::from_str(&t).unwrap_or_else(|_| {
            // guarda o arquivo ilegível antes que o próximo save o sobrescreva
            let _ = std::fs::copy(&p, p.with_extension("json.bak"));
            Store::default()
        })
    }

    pub fn save(&self) {
        let p = path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(t) = serde_json::to_string_pretty(self) {
            let tmp = p.with_extension("json.tmp");
            if std::fs::write(&tmp, t).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }

    /// Nova nota no topo. Texto vazio não entra; lista cheia sem feita para
    /// sair também não (nunca se apaga uma nota pendente, que pode ter lembrete).
    pub fn add(&mut self, text: &str) -> bool {
        let t = text.trim();
        if t.is_empty() {
            return false;
        }
        if self.items.len() >= MAX {
            match self.items.iter().rposition(|n| n.done) {
                Some(i) => {
                    self.items.remove(i);
                }
                None => return false,
            }
        }
        self.items.insert(0, Note { text: t.chars().take(200).collect(), done: false, remind_at: None });
        true
    }

    /// Marca/desmarca; feita vai para o fim da lista e perde o lembrete.
    pub fn toggle(&mut self, i: usize) {
        let Some(n) = self.items.get_mut(i) else { return };
        n.done = !n.done;
        if n.done {
            n.remind_at = None;
            let n = self.items.remove(i);
            self.items.push(n);
        } else {
            let n = self.items.remove(i);
            let first_done = self.items.iter().position(|n| n.done).unwrap_or(self.items.len());
            self.items.insert(first_done, n);
        }
    }

    pub fn remove(&mut self, i: usize) {
        if i < self.items.len() {
            self.items.remove(i);
        }
    }

    /// Próximo lembrete do ciclo. `tomorrow_9` = instante de amanhã às 9h.
    pub fn cycle_reminder(&mut self, i: usize, now: i64, tomorrow_9: i64) {
        let Some(n) = self.items.get_mut(i) else { return };
        let steps = [15 * 60, 60 * 60, 3 * 60 * 60];
        n.remind_at = match n.remind_at {
            None => Some(now + steps[0]),
            Some(at) if at == tomorrow_9 => None,
            Some(at) => {
                let left = at - now;
                // acha em que passo está (com folga, o tempo andou desde o clique)
                match steps.iter().position(|s| left <= *s + 30) {
                    Some(k) if k + 1 < steps.len() => Some(now + steps[k + 1]),
                    Some(_) => Some(tomorrow_9),
                    None => None,
                }
            }
        };
    }

    /// Lembretes vencidos: tira o lembrete e devolve os textos.
    pub fn due(&mut self, now: i64) -> Vec<String> {
        let mut out = Vec::new();
        for n in &mut self.items {
            if n.remind_at.is_some_and(|t| t <= now) {
                n.remind_at = None;
                out.push(n.text.clone());
            }
        }
        out
    }
}

/// Texto curto do lembrete: "15 min", "1 h", "09:00".
pub fn reminder_label(at: i64, now: i64, local_hm: impl Fn(i64) -> (u16, u16)) -> String {
    let left = (at - now).max(0);
    if left < 60 * 60 {
        format!("{} min", (left + 59) / 60)
    } else if left < 6 * 60 * 60 {
        format!("{} h", (left + 1800) / 3600)
    } else {
        let (h, m) = local_hm(at);
        format!("{h:02}:{m:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_toggle_and_order() {
        let mut s = Store::default();
        assert!(!s.add("   "));
        s.add("comprar pão");
        s.add("ligar pro João");
        assert_eq!(s.items[0].text, "ligar pro João");
        s.toggle(0); // feita vai para o fim
        assert_eq!(s.items[1].text, "ligar pro João");
        assert!(s.items[1].done);
        s.toggle(1); // desfeita volta antes das feitas
        assert_eq!(s.items[1].text, "ligar pro João");
        assert!(!s.items[1].done);
    }

    #[test]
    fn reminder_cycle_and_due() {
        let mut s = Store::default();
        s.add("x");
        let now = 1_000_000;
        let t9 = now + 20 * 3600;
        s.cycle_reminder(0, now, t9);
        assert_eq!(s.items[0].remind_at, Some(now + 900));
        s.cycle_reminder(0, now + 5, t9);
        assert_eq!(s.items[0].remind_at, Some(now + 5 + 3600));
        s.cycle_reminder(0, now + 10, t9);
        assert_eq!(s.items[0].remind_at, Some(now + 10 + 3 * 3600));
        s.cycle_reminder(0, now + 15, t9);
        assert_eq!(s.items[0].remind_at, Some(t9));
        s.cycle_reminder(0, now + 20, t9);
        assert_eq!(s.items[0].remind_at, None);
        s.cycle_reminder(0, now, t9);
        assert!(s.due(now + 899).is_empty());
        assert_eq!(s.due(now + 900), vec!["x".to_string()]);
        assert_eq!(s.items[0].remind_at, None);
    }

    #[test]
    fn lista_cheia_nao_apaga_pendente() {
        let mut s = Store::default();
        for i in 0..MAX {
            s.add(&format!("n{i}"));
        }
        s.cycle_reminder(MAX - 1, 0, 0); // a mais antiga tem lembrete
        assert!(!s.add("nova"));
        assert_eq!(s.items.len(), MAX);
        s.toggle(3); // uma feita: é ela que sai
        assert!(s.add("nova"));
        assert_eq!(s.items.len(), MAX);
        assert!(s.items.iter().all(|n| !n.done));
        assert!(s.items.last().unwrap().remind_at.is_some());
    }

    #[test]
    fn labels() {
        let hm = |_| (9, 0);
        assert_eq!(reminder_label(900, 0, hm), "15 min");
        assert_eq!(reminder_label(3600, 0, hm), "1 h");
        assert_eq!(reminder_label(30 * 3600, 0, hm), "09:00");
    }
}
