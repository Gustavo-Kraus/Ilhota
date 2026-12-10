//! Temas: um pacote só com campos visuais do Config, aplicável com um clique
//! e compartilhável como código ("ilhota-tema:" + base64 de um JSON).
//!
//! O código vem de fora (colado): só as chaves de `CHAVES` entram, cada valor é
//! validado e qualquer valor ruim recusa o tema inteiro. Nada fora dessa lista
//! (tokens, chaves, atalhos...) é tocado.

use serde_json::{Map, Value};

use crate::config::Config;
use crate::settings::{self, Kind};

pub const PREFIXO: &str = "ilhota-tema:";
const MAX_CODIGO: usize = 2000;

/// Os únicos campos que um tema mexe.
pub const CHAVES: [&str; 12] = [
    "mode", "colors.background", "colors.foreground", "colors.secondary", "colors.accent", "colors.track",
    "corner_radius", "expanded_corner_radius", "font_family", "dock_theme", "dock_opacity", "dock_radius",
];

/// Temas de fábrica: (nome, JSON). Passam pela mesma validação de um código colado.
const FABRICA: [(&str, &str); 6] = [
    ("Padrão", r##"{"mode":"notch","colors.background":"#000000F2","colors.foreground":"#FFFFFF","colors.secondary":"#9A9AA0","colors.accent":"#5AC8FA","colors.track":"#FFFFFF26","corner_radius":17,"expanded_corner_radius":30,"font_family":"Segoe UI Variable Text","dock_theme":"vidro","dock_opacity":0.72,"dock_radius":20}"##),
    ("Neon", r##"{"mode":"island","colors.background":"#0A0014F2","colors.foreground":"#F5F0FF","colors.secondary":"#A78BFA","colors.accent":"#00F5D4","colors.track":"#00F5D433","corner_radius":22,"expanded_corner_radius":34,"font_family":"Segoe UI Variable Text","dock_theme":"escuro","dock_opacity":0.85,"dock_radius":26}"##),
    ("Vidro", r##"{"mode":"island","colors.background":"#14181ECC","colors.foreground":"#FFFFFF","colors.secondary":"#B0B8C4","colors.accent":"#8AB4F8","colors.track":"#FFFFFF2E","corner_radius":20,"expanded_corner_radius":32,"font_family":"Segoe UI Variable Text","dock_theme":"vidro","dock_opacity":0.55,"dock_radius":24}"##),
    ("Claro", r##"{"mode":"island","colors.background":"#F5F5F7F2","colors.foreground":"#1C1C1E","colors.secondary":"#6E6E73","colors.accent":"#0A84FF","colors.track":"#0000001F","corner_radius":18,"expanded_corner_radius":30,"font_family":"Segoe UI Variable Text","dock_theme":"claro","dock_opacity":0.8,"dock_radius":20}"##),
    ("Sakura", r##"{"mode":"island","colors.background":"#2A1620F2","colors.foreground":"#FFEFF4","colors.secondary":"#D9A5B8","colors.accent":"#FF8FAB","colors.track":"#FFB7C826","corner_radius":24,"expanded_corner_radius":36,"font_family":"Segoe UI Variable Text","dock_theme":"ilha","dock_opacity":0.75,"dock_radius":28}"##),
    ("Retrô", r##"{"mode":"notch","colors.background":"#101010FA","colors.foreground":"#33FF66","colors.secondary":"#1FA84A","colors.accent":"#FFB000","colors.track":"#33FF6628","corner_radius":4,"expanded_corner_radius":8,"font_family":"Consolas","dock_theme":"escuro","dock_opacity":0.9,"dock_radius":4}"##),
];

pub fn nomes() -> impl Iterator<Item = &'static str> {
    FABRICA.iter().map(|(n, _)| *n)
}

/// Tema de fábrica pelo nome (sem acento nem maiúsculas: "retro" acha "Retrô").
pub fn de_fabrica(nome: &str) -> Option<Vec<(&'static str, Value)>> {
    let n = crate::launcher::fold(nome);
    let (_, json) = FABRICA.iter().find(|(f, _)| crate::launcher::fold(f) == n)?;
    validar(serde_json::from_str(json).ok()?).ok()
}

/// Nome do tema de fábrica igual ao visual atual, ou "Personalizado".
pub fn atual(cfg: &Config) -> &'static str {
    let j = settings::json(cfg);
    nomes().find(|n| de_fabrica(n).is_some_and(|t| t.iter().all(|(k, v)| igual(&settings::at(&j, k), v)))).unwrap_or("Personalizado")
}

/// Números do Config são f32 (0.72 vira 0.7199…): compara com folga.
fn igual(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-4,
        _ => a == b,
    }
}

/// O tema seguinte ao atual (o clique no painel).
pub fn proximo(cfg: &Config) -> &'static str {
    let todos: Vec<_> = nomes().collect();
    let i = todos.iter().position(|n| *n == atual(cfg)).map_or(0, |i| i + 1);
    todos[i % todos.len()]
}

/// Código de compartilhar com o visual atual.
pub fn codigo(cfg: &Config) -> String {
    let obj: Map<String, Value> = CHAVES.iter().map(|k| (k.to_string(), settings::get(cfg, k))).collect();
    format!("{PREFIXO}{}", base64(Value::Object(obj).to_string().as_bytes()))
}

/// Nome de fábrica ou código colado → pares (chave, valor) já validados.
pub fn resolver(arg: &str) -> Result<Vec<(&'static str, Value)>, String> {
    let arg = arg.trim();
    if let Some(t) = de_fabrica(arg) {
        return Ok(t);
    }
    let b64 = arg.strip_prefix(PREFIXO).ok_or("Não é um tema nem um código ilhota-tema:")?;
    if arg.len() > MAX_CODIGO {
        return Err("Código grande demais".into());
    }
    let bytes = desbase64(b64).ok_or("Código corrompido")?;
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(o)) => validar(o),
        _ => Err("Código corrompido".into()),
    }
}

/// Fica só com as chaves conhecidas (as outras são ignoradas) e confere cada valor.
fn validar(obj: Map<String, Value>) -> Result<Vec<(&'static str, Value)>, String> {
    let mut out = Vec::new();
    for key in CHAVES {
        let Some(v) = obj.get(key) else { continue };
        let ok = match (key, v) {
            (k, Value::String(s)) if k.starts_with("colors.") => {
                let h = s.strip_prefix('#').unwrap_or(s);
                matches!(h.len(), 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit())
            }
            ("font_family", Value::String(s)) => (1..=64).contains(&s.chars().count()) && !s.chars().any(char::is_control),
            (k, v) => match settings::ITEMS.iter().find(|i| i.key == k).map(|i| i.kind) {
                Some(Kind::Slider { min, max, .. }) => v.as_f64().is_some_and(|n| n >= min as f64 && n <= max as f64),
                Some(Kind::Choice(opts)) => v.as_str().is_some_and(|s| opts.iter().any(|(o, _)| *o == s)),
                _ => false,
            },
        };
        if !ok {
            return Err(format!("Valor recusado em \"{key}\""));
        }
        // cores sempre no formato do painel: "#RRGGBB[AA]" em maiúsculas
        let v = match v.as_str().filter(|_| key.starts_with("colors.")) {
            Some(s) => Value::from(format!("#{}", s.trim_start_matches('#').to_uppercase())),
            None => v.clone(),
        };
        out.push((key, v));
    }
    if out.is_empty() {
        return Err("O código não tem nenhum campo de tema".into());
    }
    Ok(out)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64 seguro para URL, sem preenchimento (cabe em qualquer campo de texto).
fn base64(data: &[u8]) -> String {
    let mut s = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..=c.len() {
            s.push(B64[(n >> (18 - 6 * i) & 63) as usize] as char);
        }
    }
    s
}

fn desbase64(s: &str) -> Option<Vec<u8>> {
    let v: Vec<u32> = s.bytes().map(|b| B64.iter().position(|x| *x == b).map(|p| p as u32)).collect::<Option<_>>()?;
    if v.len() % 4 == 1 {
        return None;
    }
    Some(v.chunks(4).flat_map(|c| {
        let n = c.iter().enumerate().fold(0u32, |a, (i, x)| a | x << (18 - 6 * i));
        (0..c.len() - 1).map(move |i| (n >> (16 - 8 * i)) as u8)
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aplica(cfg: &Config, t: &[(&'static str, Value)]) -> Config {
        t.iter().fold(cfg.clone(), |c, (k, v)| settings::set(&c, k, v.clone()).unwrap())
    }

    #[test]
    fn base64_ida_e_volta() {
        for n in 0..20 {
            let d: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(desbase64(&base64(&d)).unwrap(), d);
        }
        assert!(desbase64("a b").is_none() && desbase64("abcde").is_none());
    }

    #[test]
    fn fabrica_valida_e_padrao_e_o_default() {
        for n in nomes() {
            assert!(de_fabrica(n).is_some(), "tema de fábrica inválido: {n}");
        }
        assert_eq!(atual(&Config::default()), "Padrão");
        assert!(de_fabrica("retro").is_some());
    }

    #[test]
    fn codigo_ida_e_volta() {
        let c = aplica(&Config::default(), &de_fabrica("Neon").unwrap());
        assert_eq!(atual(&c), "Neon");
        let cod = codigo(&c);
        assert!(cod.starts_with(PREFIXO));
        let c2 = aplica(&Config::default(), &resolver(&cod).unwrap());
        assert_eq!(codigo(&c2), cod);
        assert_eq!(c2.colors.accent, "#00F5D4");
    }

    #[test]
    fn nao_visuais_intocados_e_desconhecidos_ignorados() {
        let json = r##"{"colors.accent":"#112233","ha_token":"roubado","api_port":1,"claude_api_key":"x","colors":{"accent":"#000000"}}"##;
        let t = resolver(&format!("{PREFIXO}{}", base64(json.as_bytes()))).unwrap();
        assert_eq!(t.len(), 1);
        let mut base = Config::default();
        base.ha_token = "meu-token".into();
        let c = aplica(&base, &t);
        assert_eq!(c.colors.accent, "#112233");
        assert_eq!(c.ha_token, "meu-token");
        assert_eq!(c.api_port, base.api_port);
    }

    #[test]
    fn codigos_ruins_recusados() {
        let cod = |j: &str| format!("{PREFIXO}{}", base64(j.as_bytes()));
        for j in [
            r#"{"corner_radius":9999}"#, r#"{"corner_radius":-1}"#, r#"{"corner_radius":"17"}"#,
            r##"{"colors.accent":"vermelho"}"##, r#"{"mode":"banana"}"#, r#"{"dock_theme":"x"}"#,
            r#"{"dock_opacity":null}"#, r#"{"font_family":""}"#, r#"{"font_family":"a\u0000b"}"#,
            r#"{"ha_token":"x"}"#, r#"{}"#, r#"[1,2]"#, "isto nao e json",
        ] {
            assert!(resolver(&cod(j)).is_err(), "devia recusar: {j}");
        }
        let longo = format!("{PREFIXO}{}", "A".repeat(MAX_CODIGO));
        assert!(resolver(&longo).is_err());
        assert!(resolver("ilhota-tema:@@@").is_err());
        assert!(resolver("qualquer coisa").is_err());
    }
}
