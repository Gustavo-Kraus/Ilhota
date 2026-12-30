//! Lançador (Alt+Espaço): caixa de busca na ilha para abrir programas e
//! arquivos, fazer contas, converter unidades, ver o histórico da área de
//! transferência e mandar comandos (timer, música, foco...).
//!
//! Este arquivo é só lógica (busca, contas, conversões, comandos), igual em
//! qualquer sistema. Quem lista os programas e arquivos e abre as coisas é
//! `launcher_sys` (Windows hoje; Linux depois, com os `.desktop`).

use std::collections::HashMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Quantos resultados cabem na lista.
pub const MAX_RESULTS: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Timer(u32),
    Focus,
    Stopwatch,
    PlayPause,
    Next,
    Prev,
    Settings,
    Explorer,
    Shelf,
    Lock,
    /// Tela do Plasma com desligar, reiniciar, suspender e sair.
    #[cfg(target_os = "linux")]
    Energia,
    Capture,
    /// "normal", "trabalho" ou "jogo".
    Profile(&'static str),
    /// Entrar na reunião que está começando.
    Join,
    /// Lembrete: (instante Unix, texto).
    Remind(i64, String),
    /// "tocar ..." no Spotify.
    Spotify(String),
    /// Recorte da tela que vira texto (OCR).
    Ocr,
    /// Conta-gotas: cor sob o mouse.
    ColorPick,
    /// Saída de som: "" = a próxima; senão, a que tem esse nome ("fone", "caixa").
    AudioOut(String),
    /// Janelas: guardar / restaurar / apagar o layout com esse nome.
    LayoutSave(String),
    LayoutLoad(String),
    LayoutDelete(String),
    /// Pergunta para o Claude.
    Ask(String),
    /// Abre uma aba SSH com a conexão de id (Windows).
    Ssh(String),
    /// Abre a janela de conexões salvas (Windows).
    Conexoes,
    /// Encerra o processo (pid, nome) depois de um segundo Enter.
    Kill(u32, String),
    /// Tema: nome de fábrica, "copiar" ou um código "ilhota-tema:...".
    Tema(String),
    /// Rever o tour de boas-vindas.
    Tour,
    /// Extensão por pasta (id da pasta, argumentos digitados).
    Ext(String, Vec<String>),
    /// Abre a pasta das extensões.
    Extensoes,
    /// Liga/desliga à mão o modo seguro (o mesmo do OBS ao vivo).
    Discreto,
    /// Abre a galeria de papéis de parede (Windows).
    Papeis,
    /// Próximo papel no monitor do mouse (Windows).
    ProximoPapel,
    /// Pausa ou continua o papel (Windows).
    PausarPapel,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// `target`: o que o sistema abre (atalho, "shell:AppsFolder\...", .desktop).
    App,
    File,
    Folder,
    /// Resultado de conta/conversão: Enter copia `target`.
    Answer,
    /// Texto do histórico: Enter copia de volta.
    Clip,
    Command(Cmd),
    Web,
    /// Site conhecido (YouTube, Gmail...): `target` é o endereço.
    Site,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub title: String,
    pub sub: String,
    pub target: String,
}

/// Programa ou arquivo indexado.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    /// Nome em minúsculas sem acento (para buscar).
    pub key: String,
    pub target: String,
    pub dir: bool,
}

impl Entry {
    pub fn new(name: String, target: String, dir: bool) -> Entry {
        Entry { key: fold(&name), name, target, dir }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Index {
    pub apps: Vec<Entry>,
    pub files: Vec<Entry>,
}

/// Minúsculas e sem acento: "Configurações" → "configuracoes".
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// Nota da busca (maior = melhor); `None` = não combina. `q` já em `fold`.
pub fn score(q: &str, key: &str) -> Option<i32> {
    if q.is_empty() {
        return None;
    }
    if key == q {
        return Some(1000);
    }
    if key.starts_with(q) {
        return Some(900 - key.len().min(200) as i32);
    }
    // começo de palavra: "code" em "visual studio code"; iniciais: "vsc"
    let words: Vec<&str> = key.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    if words.iter().any(|w| w.starts_with(q)) {
        return Some(800 - key.len().min(200) as i32);
    }
    // iniciais só para consulta de 2+ letras: evita a alocação em quase todas as entradas
    let initials: String = if q.len() >= 2 { words.iter().filter_map(|w| w.chars().next()).collect() } else { String::new() };
    if q.len() >= 2 && initials.starts_with(q) {
        return Some(700 - key.len().min(200) as i32);
    }
    if let Some(p) = key.find(q) {
        return Some(600 - p.min(100) as i32 - key.len().min(200) as i32 / 2);
    }
    // letras na ordem, com buracos: "sptfy" em "spotify"
    if q.chars().count() >= 3 {
        let mut it = key.chars();
        let mut gaps = 0;
        for c in q.chars() {
            let mut found = false;
            for k in it.by_ref() {
                if k == c {
                    found = true;
                    break;
                }
                gaps += 1;
            }
            if !found {
                return None;
            }
        }
        // letras muito espalhadas não contam ("discord" em "diagnóstico de memória")
        if gaps > q.chars().count() as i32 * 2 {
            return None;
        }
        return Some(300 - gaps.min(200) - key.len().min(200) as i32 / 4);
    }
    None
}

/// "pbix", ".pbix", ".docx": parece uma extensão de arquivo (uma palavra curta).
fn ext_query(q: &str) -> Option<&str> {
    let x = q.strip_prefix('.').unwrap_or(q);
    (2..=5).contains(&x.len()).then_some(x).filter(|x| x.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Várias palavras: cada uma tem de aparecer no nome ou nas pastas do caminho
/// ("gointernet estoque", "ateky pbix"). Pelo menos uma precisa estar no nome.
fn words_score(words: &[&str], e: &Entry) -> Option<i32> {
    let mut path: Option<String> = None;
    let mut in_name = 0;
    let mut total = 0;
    for w in words {
        if let Some(sc) = score(w, &e.key).filter(|s| *s >= 500) {
            in_name += 1;
            total += sc;
        } else {
            let p = path.get_or_insert_with(|| fold(&e.target));
            if !p.contains(w) {
                return None;
            }
            total += 450;
        }
    }
    (in_name > 0).then(|| total / words.len() as i32 - 50)
}

// ---------- contas ----------

/// "2+3*4", "(1,5+2)^2", "sqrt 16", "20% de 150", "2pi".
pub fn calc(src: &str) -> Option<f64> {
    // shortcut: limite de tamanho contra recursão do parser estourar a pilha da UI; sem medir a profundidade exata
    if src.chars().count() > 200 {
        return None;
    }
    let s = src.trim().trim_start_matches('=').trim().to_lowercase().replace(',', ".").replace('×', "*").replace('÷', "/").replace(" de ", " of ");
    // "20% of 150" / "20% de 150"
    if let Some((a, b)) = s.split_once("% of ") {
        return Some(eval(a)? / 100.0 * eval(b)?);
    }
    if !s.chars().any(|c| c.is_ascii_digit()) && !s.contains("pi") {
        return None;
    }
    let toks = lex(&s)?;
    // precisa ter alguma operação (um número sozinho não é conta)
    if !toks.iter().any(|t| matches!(t, Tok::Op(_) | Tok::Fun(_) | Tok::LParen)) && !s.contains("pi") {
        return None;
    }
    let mut p = Parser { t: &toks, i: 0 };
    let v = p.expr()?;
    (p.i == toks.len() && v.is_finite()).then_some(v)
}

/// Conta sem exigir operação (aceita "150").
fn eval(s: &str) -> Option<f64> {
    let toks = lex(s.trim())?;
    let mut p = Parser { t: &toks, i: 0 };
    let v = p.expr()?;
    (p.i == toks.len() && v.is_finite()).then_some(v)
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Op(char),
    LParen,
    RParen,
    Fun(String),
}

fn lex(s: &str) -> Option<Vec<Tok>> {
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                i += 1;
            }
            let n: f64 = b[st..i].iter().collect::<String>().parse().ok()?;
            // "2pi", "3(4)": multiplicação implícita
            out.push(Tok::Num(n));
            if i < b.len() && (b[i] == '(' || b[i].is_alphabetic()) {
                out.push(Tok::Op('*'));
            }
        } else if c.is_alphabetic() {
            let st = i;
            while i < b.len() && b[i].is_alphabetic() {
                i += 1;
            }
            let w: String = b[st..i].iter().collect();
            match w.as_str() {
                "pi" => out.push(Tok::Num(std::f64::consts::PI)),
                "e" => out.push(Tok::Num(std::f64::consts::E)),
                "sqrt" | "raiz" | "sin" | "sen" | "cos" | "tan" | "ln" | "log" | "abs" | "round" => out.push(Tok::Fun(w)),
                _ => return None,
            }
        } else if "+-*/^%".contains(c) {
            out.push(Tok::Op(c));
            i += 1;
        } else if c == '(' {
            out.push(Tok::LParen);
            i += 1;
        } else if c == ')' {
            out.push(Tok::RParen);
            i += 1;
        } else {
            return None;
        }
    }
    Some(out)
}

struct Parser<'a> {
    t: &'a [Tok],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.t.get(self.i)
    }
    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        while let Some(Tok::Op(o @ ('+' | '-'))) = self.peek().cloned() {
            self.i += 1;
            let r = self.term()?;
            v = if o == '+' { v + r } else { v - r };
        }
        Some(v)
    }
    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        while let Some(Tok::Op(o @ ('*' | '/' | '%'))) = self.peek().cloned() {
            self.i += 1;
            // "50%" no fim ou antes de + -: porcentagem
            if o == '%' && !matches!(self.peek(), Some(Tok::Num(_) | Tok::LParen | Tok::Fun(_))) {
                v /= 100.0;
                continue;
            }
            let r = self.power()?;
            v = match o {
                '*' => v * r,
                '/' => v / r,
                _ => v % r,
            };
        }
        Some(v)
    }
    fn power(&mut self) -> Option<f64> {
        let b = self.unary()?;
        if let Some(Tok::Op('^')) = self.peek() {
            self.i += 1;
            let e = self.power()?;
            return Some(b.powf(e));
        }
        Some(b)
    }
    fn unary(&mut self) -> Option<f64> {
        match self.peek().cloned() {
            Some(Tok::Op('-')) => {
                self.i += 1;
                Some(-self.unary()?)
            }
            Some(Tok::Op('+')) => {
                self.i += 1;
                self.unary()
            }
            _ => self.atom(),
        }
    }
    fn atom(&mut self) -> Option<f64> {
        match self.peek().cloned()? {
            Tok::Num(n) => {
                self.i += 1;
                Some(n)
            }
            Tok::LParen => {
                self.i += 1;
                let v = self.expr()?;
                if self.peek() == Some(&Tok::RParen) {
                    self.i += 1;
                }
                Some(v)
            }
            Tok::Fun(f) => {
                self.i += 1;
                let x = self.unary()?;
                Some(match f.as_str() {
                    "sqrt" | "raiz" => x.sqrt(),
                    "sin" | "sen" => x.to_radians().sin(),
                    "cos" => x.to_radians().cos(),
                    "tan" => x.to_radians().tan(),
                    "ln" => x.ln(),
                    "log" => x.log10(),
                    "abs" => x.abs(),
                    _ => x.round(),
                })
            }
            _ => None,
        }
    }
}

/// 1234.5 → "1.234,5"; inteiros sem casas.
pub fn number_text(v: f64) -> String {
    if v.abs() >= 1e15 || (v != 0.0 && v.abs() < 1e-6) {
        return format!("{v:e}").replace('.', ",");
    }
    let r = (v * 1e10).round() / 1e10;
    let neg = r < 0.0;
    let r = r.abs();
    let mut int = r.trunc() as u64;
    // fração quase 1 (2,9999999996) arredonda para o inteiro seguinte
    let mut f = format!("{:.8}", r.fract());
    if f.starts_with('1') {
        int += 1;
        f = "0.00000000".into();
    }
    let mut ints = int.to_string();
    let mut grouped = String::new();
    while ints.len() > 3 {
        let tail = ints.split_off(ints.len() - 3);
        grouped = format!(".{tail}{grouped}");
    }
    grouped = format!("{ints}{grouped}");
    let mut out = if neg { format!("-{grouped}") } else { grouped };
    let f = f.trim_start_matches('0').trim_start_matches('.').trim_end_matches('0');
    if !f.is_empty() {
        out.push(',');
        out.push_str(f);
    }
    out
}

// ---------- conversões ----------

/// (nomes, grandeza, fator para a unidade base). Temperatura é à parte.
const UNITS: &[(&[&str], &str, f64)] = &[
    (&["mm", "milimetro", "milimetros"], "len", 0.001),
    (&["cm", "centimetro", "centimetros"], "len", 0.01),
    (&["m", "metro", "metros"], "len", 1.0),
    (&["km", "quilometro", "quilometros"], "len", 1000.0),
    (&["in", "pol", "polegada", "polegadas", "inch", "inches"], "len", 0.0254),
    (&["ft", "pe", "pes", "feet", "foot"], "len", 0.3048),
    (&["yd", "jarda", "jardas"], "len", 0.9144),
    (&["mi", "milha", "milhas", "mile", "miles"], "len", 1609.344),
    (&["mg", "miligrama", "miligramas"], "mass", 0.001),
    (&["g", "grama", "gramas"], "mass", 1.0),
    (&["kg", "quilo", "quilos", "quilograma", "quilogramas"], "mass", 1000.0),
    (&["t", "ton", "tonelada", "toneladas"], "mass", 1_000_000.0),
    (&["oz", "onca", "oncas", "ounce"], "mass", 28.349523125),
    (&["lb", "lbs", "libra", "libras", "pound", "pounds"], "mass", 453.59237),
    (&["ml", "mililitro", "mililitros"], "vol", 0.001),
    (&["l", "litro", "litros"], "vol", 1.0),
    (&["gal", "galao", "galoes", "gallon"], "vol", 3.785411784),
    (&["b", "byte", "bytes"], "data", 1.0),
    (&["kb", "kilobyte"], "data", 1024.0),
    (&["mb", "megabyte", "megas"], "data", 1024.0 * 1024.0),
    (&["gb", "gigabyte", "gigas", "giga"], "data", 1024.0 * 1024.0 * 1024.0),
    (&["tb", "terabyte"], "data", 1024f64 * 1024.0 * 1024.0 * 1024.0),
    (&["ms", "milissegundo", "milissegundos"], "time", 0.001),
    (&["s", "seg", "segundo", "segundos"], "time", 1.0),
    (&["min", "minuto", "minutos"], "time", 60.0),
    (&["h", "hora", "horas"], "time", 3600.0),
    (&["dia", "dias", "d", "day", "days"], "time", 86400.0),
    (&["semana", "semanas", "week", "weeks"], "time", 604800.0),
    (&["kmh", "km/h"], "speed", 1.0 / 3.6),
    (&["m/s", "ms-1"], "speed", 1.0),
    (&["mph"], "speed", 0.44704),
];

fn unit(name: &str) -> Option<(&'static str, f64, &'static str)> {
    let n = fold(name.trim().trim_end_matches('.'));
    UNITS.iter().find(|(names, _, _)| names.contains(&n.as_str())).map(|(names, k, f)| (*k, *f, names[0]))
}

fn temp(name: &str) -> Option<char> {
    match fold(name.trim()).trim_start_matches('°') {
        "c" | "celsius" => Some('C'),
        "f" | "fahrenheit" => Some('F'),
        "k" | "kelvin" => Some('K'),
        _ => None,
    }
}

/// "10 km em mi", "100f to c", "5,5 kg para lb" → ("10 km", "6,2137 mi").
pub fn convert(src: &str) -> Option<(String, String)> {
    let s = fold(src.trim()).replace(',', ".");
    let (left, right) = [" em ", " para ", " to ", " in ", " -> ", " => "].iter().find_map(|sep| s.split_once(sep))?;
    let left = left.trim();
    let split = left.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == ' ')).unwrap_or(left.len());
    let num: f64 = left[..split].trim().parse().ok()?;
    let from = left[split..].trim();
    let to = right.trim();
    if let (Some(a), Some(b)) = (temp(from), temp(to)) {
        let c = match a {
            'C' => num,
            'F' => (num - 32.0) * 5.0 / 9.0,
            _ => num - 273.15,
        };
        let v = match b {
            'C' => c,
            'F' => c * 9.0 / 5.0 + 32.0,
            _ => c + 273.15,
        };
        let sym = |u: char| if u == 'K' { "K".to_string() } else { format!("°{u}") };
        return Some((format!("{} {}", number_text(num), sym(a)), format!("{} {}", number_text((v * 100.0).round() / 100.0), sym(b))));
    }
    let (ka, fa, na) = unit(from)?;
    let (kb, fb, nb) = unit(to)?;
    if ka != kb {
        return None;
    }
    let v = num * fa / fb;
    let v = if v.abs() >= 100.0 { (v * 100.0).round() / 100.0 } else { (v * 10000.0).round() / 10000.0 };
    Some((format!("{} {na}", number_text(num)), format!("{} {nb}", number_text(v))))
}

// ---------- moedas e tradução (online; quem busca é o app) ----------

/// Código ISO de uma moeda escrita do jeito que a pessoa digita.
pub fn currency_code(word: &str) -> Option<&'static str> {
    let w = fold(word.trim()).replace('.', "");
    let code = match w.as_str() {
        "usd" | "us$" | "dolar" | "dolares" | "dollar" | "dollars" => "USD",
        "brl" | "r$" | "real" | "reais" => "BRL",
        "eur" | "euro" | "euros" | "€" => "EUR",
        "gbp" | "libra" | "libras" | "£" => "GBP",
        "jpy" | "iene" | "ienes" | "yen" | "¥" => "JPY",
        "ars" | "peso argentino" | "pesos argentinos" => "ARS",
        "cad" => "CAD",
        "aud" => "AUD",
        "chf" | "franco suico" | "francos suicos" => "CHF",
        "cny" | "yuan" | "yuans" => "CNY",
        "mxn" => "MXN",
        "clp" => "CLP",
        "uyu" => "UYU",
        "pyg" | "guarani" | "guaranis" => "PYG",
        "cop" => "COP",
        "inr" => "INR",
        "krw" => "KRW",
        "btc" | "bitcoin" => return None,
        _ => return None,
    };
    Some(code)
}

/// "100 usd", "50 euros em reais", "r$ 20 em usd" → (valor, de, para).
pub fn currency_query(src: &str) -> Option<(f64, &'static str, &'static str)> {
    let s = fold(src.trim()).replace(',', ".");
    let (left, right) = match [" em ", " para ", " to ", " in ", " -> "].iter().find_map(|sep| s.split_once(sep)) {
        Some((l, r)) => (l.trim().to_string(), Some(r.trim().to_string())),
        None => (s.clone(), None),
    };
    let start = left.find(|c: char| c.is_ascii_digit())?;
    let end = left[start..].find(|c: char| !(c.is_ascii_digit() || c == '.')).map(|e| start + e).unwrap_or(left.len());
    let num: f64 = left[start..end].parse().ok()?;
    let unit = format!("{} {}", &left[..start], &left[end..]);
    let from = currency_code(unit.trim())?;
    let to = match right {
        Some(r) => currency_code(&r)?,
        None if from == "BRL" => "USD",
        None => "BRL",
    };
    (from != to).then_some((num, from, to))
}

/// Resposta com a cotação; `rates` = quanto 1 USD vale em cada moeda.
pub fn currency_answer(num: f64, from: &str, to: &str, rates: &std::collections::HashMap<String, f64>) -> Option<Item> {
    let rf = if from == "USD" { 1.0 } else { *rates.get(from)? };
    let rt = if to == "USD" { 1.0 } else { *rates.get(to)? };
    let v = num / rf * rt;
    let v = (v * 100.0).round() / 100.0;
    let one = ((rt / rf) * 10000.0).round() / 10000.0;
    Some(Item {
        kind: Kind::Answer,
        title: format!("{} {to}", money_text(v)),
        sub: format!("{} {from} · 1 {from} = {} {to} · Enter copia", money_text(num), number_text(one)),
        target: money_text(v),
    })
}

/// 1234.5 → "1.234,50".
pub fn money_text(v: f64) -> String {
    let neg = v < 0.0;
    let cents = (v.abs() * 100.0).round() as u64;
    let int = (cents / 100).to_string();
    let mut grouped = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            grouped.push('.');
        }
        grouped.push(ch);
    }
    format!("{}{grouped},{:02}", if neg { "-" } else { "" }, cents % 100)
}

pub const LANGS: &[(&str, &str)] = &[("en", "inglês"), ("pt", "português"), ("es", "espanhol"), ("fr", "francês"), ("de", "alemão"), ("it", "italiano"), ("ja", "japonês"), ("ko", "coreano"), ("zh", "chinês"), ("ru", "russo")];

/// "en: bom dia" → ("pt", "en", "bom dia"); "traduzir hello" → ("en", "pt", "hello").
pub fn translate_query(src: &str) -> Option<(&'static str, &'static str, String)> {
    let raw = src.trim();
    if let Some((head, text)) = raw.split_once(':') {
        let head = head.trim().to_lowercase();
        if let Some((code, _)) = LANGS.iter().find(|(c, _)| *c == head) {
            let text = text.trim();
            if text.is_empty() {
                return None;
            }
            let from = if *code == "pt" { "en" } else { "pt" };
            return Some((from, code, text.to_string()));
        }
    }
    let low = fold(raw);
    for pre in ["traduzir ", "traduz ", "translate "] {
        if low.starts_with(pre) {
            // o texto é o que vem depois do primeiro espaço de `raw`: os bytes de `low` não
            // servem para cortar `raw` (o fold encolhe "ç" e "ã", e o corte caía no meio da letra)
            let text = raw.split_once(' ').map_or("", |(_, t)| t).trim();
            if !text.is_empty() {
                return Some(("en", "pt", text.to_string()));
            }
        }
    }
    None
}

pub fn lang_name(code: &str) -> &'static str {
    LANGS.iter().find(|(c, _)| *c == code).map(|(_, n)| *n).unwrap_or("?")
}

// ---------- sites ----------

/// (nomes que a pessoa digita, título, endereço, busca dentro do site com `{q}`).
const SITES: &[(&[&str], &str, &str, &str)] = &[
    (&["youtube", "yt"], "YouTube", "https://www.youtube.com", "https://www.youtube.com/results?search_query={q}"),
    (&["gmail", "email"], "Gmail", "https://mail.google.com", "https://mail.google.com/mail/u/0/#search/{q}"),
    (&["github"], "GitHub", "https://github.com", "https://github.com/search?q={q}"),
    (&["whatsapp", "zap"], "WhatsApp Web", "https://web.whatsapp.com", ""),
    (&["drive"], "Google Drive", "https://drive.google.com", "https://drive.google.com/drive/search?q={q}"),
    (&["agenda", "calendar"], "Google Agenda", "https://calendar.google.com", ""),
    (&["maps", "mapa"], "Google Maps", "https://www.google.com/maps", "https://www.google.com/maps/search/{q}"),
    (&["netflix"], "Netflix", "https://www.netflix.com", "https://www.netflix.com/search?q={q}"),
    (&["twitch"], "Twitch", "https://www.twitch.tv", "https://www.twitch.tv/search?term={q}"),
    (&["chatgpt"], "ChatGPT", "https://chatgpt.com", ""),
    (&["claude"], "Claude", "https://claude.ai", ""),
    (&["instagram", "insta"], "Instagram", "https://www.instagram.com", ""),
    (&["reddit"], "Reddit", "https://www.reddit.com", "https://www.reddit.com/search/?q={q}"),
    (&["wikipedia", "wiki"], "Wikipédia", "https://pt.wikipedia.org", "https://pt.wikipedia.org/w/index.php?search={q}"),
    (&["traducao", "translate"], "Google Tradutor", "https://translate.google.com", "https://translate.google.com/?sl=auto&tl=pt&text={q}"),
];

/// "you" → YouTube; "youtube gato" → buscar "gato" no YouTube.
fn sites(q: &str) -> Vec<Item> {
    let mut out = Vec::new();
    let (first, rest) = match q.split_once(' ') {
        Some((a, b)) => (a, b.trim()),
        None => (q, ""),
    };
    if first.len() < 2 {
        return out;
    }
    for (words, title, url, search) in SITES {
        // o nome inteiro com busca, ou o começo do nome (3+ letras; "yt" exato)
        let exact = words.iter().any(|w| *w == first);
        let prefix = first.len() >= 3 && words.iter().any(|w| w.starts_with(first));
        if rest.is_empty() && (exact || prefix) {
            out.push(Item { kind: Kind::Site, title: title.to_string(), sub: "Abre no navegador".into(), target: url.to_string() });
        } else if !rest.is_empty() && exact && !search.is_empty() {
            out.push(Item { kind: Kind::Site, title: format!("Buscar \"{rest}\" no {title}"), sub: "Abre no navegador".into(), target: web_url(search, rest) });
        }
    }
    out
}

// ---------- lembretes ----------

/// "lembrar 15min ligar cliente", "lembrete 14:30 reunião", "lembrar amanhã 9h
/// pagar conta", "lembrar 1h30 tirar o bolo". `now` em Unix, `local_min` = minutos
/// desde a meia-noite local. Devolve (instante, texto, quando em texto).
pub fn reminder(q: &str, now: i64, local_min: u32) -> Option<(i64, String, String)> {
    // compara em minúsculas; o texto do lembrete sai como foi escrito
    let mut orig: Vec<&str> = q.split_whitespace().collect();
    let first = orig.first()?.trim_end_matches(':').to_lowercase();
    if !["lembrar", "lembra", "lembrete", "lembre", "remind", "lembrar-me", "lembre-me"].contains(&first.as_str()) {
        return None;
    }
    orig.remove(0);
    if orig.first().is_some_and(|w| w.eq_ignore_ascii_case("me")) {
        orig.remove(0);
    }
    let lowered: Vec<String> = orig.iter().map(|w| w.to_lowercase()).collect();
    let words: Vec<&str> = lowered.iter().map(String::as_str).collect();
    let day0 = now - now.rem_euclid(60) - local_min as i64 * 60; // meia-noite local
    let hhmm = |m: i64| format!("{:02}:{:02}", (m / 60) % 24, m % 60);
    // "14:30", "14h", "14h30", "9"
    let clock = |w: &str| -> Option<i64> {
        let w = w.trim_end_matches(',');
        let (h, m) = if let Some((h, m)) = w.split_once(':') { (h, m) } else if let Some((h, m)) = w.split_once('h') { (h, m) } else { (w, "") };
        let h: i64 = h.parse().ok()?;
        let m: i64 = if m.is_empty() { 0 } else { m.parse().ok()? };
        ((0..24).contains(&h) && (0..60).contains(&m)).then_some(h * 60 + m)
    };
    // "15", "15min", "15m", "2h", "1h30", "15 min"
    let relative = |w: &str, next: Option<&&str>| -> Option<(i64, usize)> {
        let w = w.trim_end_matches(',');
        let digits: String = w.chars().take_while(|c| c.is_ascii_digit()).collect();
        let n: i64 = digits.parse().ok()?;
        let unit = &w[digits.len()..];
        let unit_next = next.map(|n| n.trim_end_matches(',')).filter(|n| ["min", "mins", "minuto", "minutos", "m", "h", "hora", "horas"].contains(n));
        let (unit, used) = if unit.is_empty() { (unit_next.unwrap_or("min"), if unit_next.is_some() { 2 } else { 1 }) } else { (unit, 1) };
        let mins = match unit {
            "m" | "min" | "mins" | "minuto" | "minutos" => n,
            "h" | "hora" | "horas" => n * 60,
            u if u.starts_with('h') => n * 60 + u[1..].trim_end_matches("min").parse::<i64>().ok().filter(|m| *m < 60)?,
            _ => return None,
        };
        (1..=7 * 24 * 60).contains(&mins).then_some((mins, used))
    };
    let mut i = 0;
    let skip = |i: &mut usize, words: &[&str], list: &[&str]| {
        if words.get(*i).is_some_and(|w| list.contains(w)) {
            *i += 1;
        }
    };
    let (at, when);
    if words.first().is_some_and(|w| ["amanha", "amanhã", "amanhã,"].contains(w)) {
        i = 1;
        skip(&mut i, &words, &["as", "às", "a", "à"]);
        let m = words.get(i).and_then(|w| clock(w));
        if m.is_some() {
            i += 1;
        }
        let m = m.unwrap_or(9 * 60);
        at = day0 + 86_400 + m * 60;
        when = format!("amanhã às {}", hhmm(m));
    } else if words.first().is_some_and(|w| ["as", "às", "a", "à"].contains(w)) || words.first().is_some_and(|w| w.contains(':')) {
        skip(&mut i, &words, &["as", "às", "a", "à"]);
        let m = clock(words.get(i)?)?;
        i += 1;
        let today = day0 + m * 60;
        if today > now {
            at = today;
            when = format!("hoje às {}", hhmm(m));
        } else {
            at = today + 86_400;
            when = format!("amanhã às {}", hhmm(m));
        }
    } else {
        // "daqui a 15 minutos": o "a" faz parte da expressão
        if words.get(i..i + 2) == Some(&["daqui", "a"][..]) {
            i += 2;
        } else {
            skip(&mut i, &words, &["em", "daqui"]);
        }
        let (mins, used) = relative(words.get(i)?, words.get(i + 1))?;
        i += used;
        at = now + mins * 60;
        let lm = (local_min as i64 + mins) % (24 * 60);
        let span = if mins < 60 { format!("{mins} min") } else if mins % 60 == 0 { format!("{} h", mins / 60) } else { format!("{} h {} min", mins / 60, mins % 60) };
        when = format!("em {span} · {}", hhmm(lm));
    }
    skip(&mut i, &words, &["de", "para", "pra", "que", "-", "—", ":"]);
    let text = orig[i.min(orig.len())..].join(" ");
    let text = if text.trim().is_empty() { "Lembrete".to_string() } else { text };
    Some((at, text, when))
}

fn reminder_item(q: &str) -> Option<Item> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    let (.., local_min) = crate::gcal::unix_to_local(now);
    let (at, text, when) = reminder(q, now, local_min)?;
    Some(Item { kind: Kind::Command(Cmd::Remind(at, text.clone())), title: format!("Lembrar: {text}"), sub: when, target: String::new() })
}

// ---------- comandos ----------

/// "? como faço X", "claude ...", "perguntar ...": pergunta para o Claude.
fn ask_item(raw: &str) -> Option<Item> {
    let r = raw.trim();
    let rest = if let Some(x) = r.strip_prefix('?') {
        x
    } else {
        let (w, x) = r.split_once(' ')?;
        if !["claude", "perguntar", "pergunta", "ask"].contains(&fold(w).as_str()) {
            return None;
        }
        x
    };
    let rest = rest.trim();
    if rest.is_empty() {
        return Some(Item { kind: Kind::Answer, title: "Pergunte ao Claude".into(), sub: "Digite a pergunta depois do ?".into(), target: String::new() });
    }
    Some(Item { kind: Kind::Command(Cmd::Ask(rest.to_string())), title: format!("Perguntar: {rest}"), sub: "Claude · Enter envia".into(), target: String::new() })
}

/// "tema", "tema neon", "tema copiar", "tema ilhota-tema:...". Usa o texto original (o código distingue maiúsculas).
fn tema_items(raw: &str) -> Option<Vec<Item>> {
    let (first, rest) = raw.split_once(char::is_whitespace).unwrap_or((raw, ""));
    if !["tema", "temas", "theme"].contains(&fold(first).as_str()) {
        return None;
    }
    let rest = rest.trim();
    let cmd = |a: &str, title: String, sub: &str| Item { kind: Kind::Command(Cmd::Tema(a.to_string())), title, sub: sub.into(), target: String::new() };
    if rest.starts_with(crate::tema::PREFIXO) {
        return Some(vec![match crate::tema::resolver(rest) {
            Ok(t) => cmd(rest, "Aplicar o tema colado".into(), &format!("{} campos visuais", t.len())),
            Err(e) => cmd(rest, "Código de tema inválido".into(), &e),
        }]);
    }
    let q = fold(rest);
    let mut out: Vec<Item> = crate::tema::nomes().filter(|n| fold(n).starts_with(&q)).map(|n| cmd(n, format!("Tema {n}"), "Aplica na hora")).collect();
    if "copiar".starts_with(&q) {
        out.push(cmd("copiar", "Copiar o tema atual".into(), "Código para colar em outra Ilhota (tema <código>)"));
    }
    Some(out)
}

/// "layout", "layout trabalho", "salvar layout jogo", "apagar layout x".
fn layout_items(q: &str, saved: &[String]) -> Option<Vec<Item>> {
    let w: Vec<&str> = q.split_whitespace().collect();
    let first = *w.first()?;
    let is_kw = |x: &str| x == "layout" || x == "janelas" || x == "layouts";
    let cmd = |kind: Cmd, title: String, sub: &str| Item { kind: Kind::Command(kind), title, sub: sub.into(), target: String::new() };
    if ["salvar", "guardar", "save"].contains(&first) && w.get(1).is_some_and(|x| is_kw(x)) {
        let name = w[2..].join(" ");
        let name = if name.is_empty() { "padrão".to_string() } else { name };
        return Some(vec![cmd(Cmd::LayoutSave(name.clone()), format!("Salvar as janelas como \"{name}\""), "Posição e tamanho de cada janela aberta")]);
    }
    if ["apagar", "excluir", "remover"].contains(&first) && w.get(1).is_some_and(|x| is_kw(x)) {
        let name = w[2..].join(" ");
        return Some(saved.iter().filter(|s| name.is_empty() || fold(s).starts_with(&name)).map(|s| cmd(Cmd::LayoutDelete(s.clone()), format!("Apagar o layout \"{s}\""), "")).collect());
    }
    if !is_kw(first) {
        return None;
    }
    let name = w[1..].join(" ");
    let mut out: Vec<Item> = saved.iter().filter(|s| name.is_empty() || fold(s).starts_with(&name)).map(|s| cmd(Cmd::LayoutLoad(s.clone()), format!("Layout \"{s}\""), "Arruma as janelas como estavam")).collect();
    if !name.is_empty() && !saved.iter().any(|s| fold(s) == name) {
        out.push(cmd(Cmd::LayoutSave(name.clone()), format!("Salvar as janelas como \"{name}\""), "Posição e tamanho de cada janela aberta"));
    }
    if out.is_empty() {
        out.push(Item { kind: Kind::Answer, title: "Nenhum layout ainda".into(), sub: "Digite: salvar layout trabalho".into(), target: String::new() });
    }
    Some(out)
}

/// "faltam", "contagem": as datas da config.
fn countdown_items(q: &str, list: &[(String, i64)]) -> Option<Vec<Item>> {
    let first = q.split_whitespace().next()?;
    if !["faltam", "falta", "contagem", "countdown", "quantos"].contains(&first) {
        return None;
    }
    if list.is_empty() {
        return Some(vec![Item { kind: Kind::Answer, title: "Nenhuma contagem".into(), sub: "Adicione em Configurações → Clima e agenda".into(), target: String::new() }]);
    }
    Some(list.iter().take(MAX_RESULTS).map(|(n, d)| {
        let t = crate::countdown::label(n, *d);
        Item { kind: Kind::Answer, title: t.clone(), sub: "Enter copia".into(), target: t }
    }).collect())
}

/// Processos que `matar` e `porta` nunca oferecem (o explorer reiniciaria a barra; fica de fora).
pub fn protected(pid: u32, name: &str) -> bool {
    const SISTEMA: &[&str] = &["system", "registry", "csrss", "wininit", "winlogon", "services", "lsass", "smss", "svchost", "dwm", "explorer"];
    let n = fold(name);
    pid <= 4 || SISTEMA.contains(&n.trim_end_matches(".exe"))
}

#[derive(Debug, PartialEq)]
pub enum ProcQ {
    Porta(u16),
    Matar(String),
    /// Comando reconhecido mas com argumento ruim: mensagem para o usuário.
    Erro(&'static str),
}

/// "porta 3000", "matar code", "matar 1234".
pub fn parse_proc(q: &str) -> Option<ProcQ> {
    let (w, rest) = q.trim().split_once(' ').unwrap_or((q.trim(), ""));
    let rest = rest.trim();
    match fold(w).as_str() {
        "porta" | "port" => Some(match rest.parse::<u16>() {
            Ok(p) if p > 0 => ProcQ::Porta(p),
            _ => ProcQ::Erro("Digite a porta: porta 3000"),
        }),
        "matar" | "kill" | "encerrar" if rest.is_empty() => Some(ProcQ::Erro("Digite o nome ou PID: matar code")),
        "matar" | "kill" | "encerrar" => Some(ProcQ::Matar(fold(rest))),
        _ => None,
    }
}

fn kill_item(pid: u32, name: &str, sub: String) -> Item {
    Item { kind: Kind::Command(Cmd::Kill(pid, name.to_string())), title: format!("{name} ({pid})"), sub, target: String::new() }
}

type Snap<T> = std::sync::Mutex<Option<(std::time::Instant, T)>>;
/// A busca roda a cada tecla e enumerar processos é caro: reaproveita a leitura por 2 s.
/// (Enter em matar confere de novo na hora de encerrar.)
static PROCS_SNAP: Snap<Vec<(u32, String, u64)>> = std::sync::Mutex::new(None);
static PORTAS_SNAP: Snap<(u16, Vec<(u32, bool, String)>)> = std::sync::Mutex::new(None);
const SNAP_VALIDO: std::time::Duration = std::time::Duration::from_secs(2);

fn processos() -> Vec<crate::launcher_sys::Proc> {
    let mut c = PROCS_SNAP.lock().unwrap_or_else(|e| e.into_inner());
    if !c.as_ref().is_some_and(|(t, _)| t.elapsed() < SNAP_VALIDO) {
        let v = crate::launcher_sys::processes().into_iter().map(|p| (p.pid, p.name, p.ram_mb)).collect();
        *c = Some((std::time::Instant::now(), v));
    }
    c.as_ref().map(|(_, v)| v.iter().map(|(pid, name, ram_mb)| crate::launcher_sys::Proc { pid: *pid, name: name.clone(), ram_mb: *ram_mb }).collect()).unwrap_or_default()
}

fn portas(port: u16) -> Vec<crate::launcher_sys::PortUse> {
    let mut c = PORTAS_SNAP.lock().unwrap_or_else(|e| e.into_inner());
    if !c.as_ref().is_some_and(|(t, (p, _))| *p == port && t.elapsed() < SNAP_VALIDO) {
        let v = crate::launcher_sys::port_users(port).into_iter().map(|u| (u.pid, u.listen, u.addr)).collect();
        *c = Some((std::time::Instant::now(), (port, v)));
    }
    c.as_ref().map(|(_, (_, v))| v.iter().map(|(pid, listen, addr)| crate::launcher_sys::PortUse { pid: *pid, listen: *listen, addr: addr.clone() }).collect()).unwrap_or_default()
}

/// "porta 3000" lista quem usa a porta; "matar code" lista processos. Enter pede confirmação.
fn proc_items(q: &str) -> Option<Vec<Item>> {
    let note = |t: &str, s: &str| vec![Item { kind: Kind::Answer, title: t.into(), sub: s.into(), target: String::new() }];
    let mut out = match parse_proc(q)? {
        ProcQ::Erro(m) => return Some(note(m, "")),
        ProcQ::Porta(port) => {
            let procs = processos(); // já sem protegidos e sem a Ilhota
            let mut users = portas(port);
            users.sort_by_key(|u| !u.listen);
            let v: Vec<Item> = users
                .iter()
                .filter_map(|u| procs.iter().find(|p| p.pid == u.pid).map(|p| kill_item(u.pid, &p.name, format!("{} {} · Enter encerra", if u.listen { "LISTEN" } else { "ESTABLISHED" }, u.addr))))
                .collect();
            if v.is_empty() {
                return Some(note(&format!("Ninguém usa a porta {port}"), "Só aparecem processos que a Ilhota pode encerrar"));
            }
            v
        }
        ProcQ::Matar(t) => {
            let pid = t.parse::<u32>().ok();
            let mut v: Vec<_> = processos().into_iter().filter(|p| Some(p.pid) == pid || fold(&p.name).contains(&t)).collect();
            v.sort_by(|a, b| b.ram_mb.cmp(&a.ram_mb));
            if v.is_empty() {
                return Some(note(&format!("Nenhum processo \"{t}\""), "Programas do sistema não aparecem"));
            }
            v.iter().map(|p| kill_item(p.pid, &p.name, format!("{} MB · Enter encerra", p.ram_mb))).collect()
        }
    };
    out.truncate(MAX_RESULTS);
    Some(out)
}

#[cfg(target_os = "linux")]
const ENERGIA: (&str, &str) = ("Desligar, reiniciar ou sair", "Pede confirmação");

/// Fica no fim da lista enquanto nada foi digitado.
#[cfg(target_os = "linux")]
pub fn energia_item() -> Item {
    Item { kind: Kind::Command(Cmd::Energia), title: ENERGIA.0.into(), sub: ENERGIA.1.into(), target: String::new() }
}

/// Comandos da ilha: (palavras, título, comando).
fn builtin() -> Vec<(&'static [&'static str], &'static str, &'static str, Cmd)> {
    let mut v: Vec<(&'static [&'static str], &'static str, &'static str, Cmd)> = vec![
        (&["timer", "temporizador"], "Timer", "Começa o timer rápido (timer 10 = 10 min)", Cmd::Timer(0)),
        (&["foco", "focus", "pomodoro"], "Foco", "Liga ou pausa o timer de foco", Cmd::Focus),
        (&["cronometro", "stopwatch"], "Cronômetro", "Começa ou pausa", Cmd::Stopwatch),
        (&["pausar", "tocar", "play", "pause", "musica"], "Tocar / pausar", "Música", Cmd::PlayPause),
        (&["proxima", "next", "pular"], "Próxima música", "Música", Cmd::Next),
        (&["anterior", "prev", "voltar"], "Música anterior", "Música", Cmd::Prev),
        (&["discreto", "seguro", "live"], "Modo discreto", "Liga ou desliga: avisos e histórico do copiar sem conteúdo", Cmd::Discreto),
        (&["tour", "boas-vindas", "ajuda"], "Tour da Ilhota", "Rever a apresentação rápida", Cmd::Tour),
        (&["config", "configuracoes", "ajustes", "settings"], "Configurações da Ilhota", "", Cmd::Settings),
        (&["explorador", "arquivos", "explorer"], "Explorador de arquivos", "", Cmd::Explorer),
        (&["extensoes", "extensao"], "Extensões", "Abre a pasta das extensões", Cmd::Extensoes),
        (&["conexoes", "ssh", "servidores", "remoto"], "Conexões", "Servidores SSH salvos", Cmd::Conexoes),
        (&["prateleira", "shelf"], "Prateleira", "Arquivos guardados na ilha", Cmd::Shelf),
        (&["bloquear", "lock"], "Bloquear o computador", "", Cmd::Lock),
        #[cfg(target_os = "linux")]
        (&["desligar", "reiniciar", "suspender", "sair", "energia", "shutdown", "reboot", "logout"], ENERGIA.0, ENERGIA.1, Cmd::Energia),
        (&["captura", "capturar", "print", "recorte", "screenshot"], "Capturar a tela", "Recorte que vai para a Prateleira", Cmd::Capture),
        (&["entrar", "reuniao", "join", "chamada"], "Entrar na reunião", "A que está começando (Meet, Teams, Zoom)", Cmd::Join),
        (&["ocr", "texto", "extrair"], "Copiar texto da tela", "Selecione uma área: o texto vai para a área de transferência", Cmd::Ocr),
        (&["cor", "conta-gotas", "contagotas", "picker", "eyedropper"], "Conta-gotas de cor", "Clique num ponto da tela: copia o #HEX", Cmd::ColorPick),
    ];
    if cfg!(windows) {
        v.push((&["papel", "wallpaper", "papel de parede"], "Papéis de parede", "Abre a galeria", Cmd::Papeis));
        v.push((&["proximo papel"], "Próximo papel", "Troca o papel de parede do monitor do mouse", Cmd::ProximoPapel));
        v.push((&["pausar papel", "continuar papel"], "Pausar papel", "Papel de parede", Cmd::PausarPapel));
    }
    v
}

/// Palavras que já são comando interno (exatas): extensão com o mesmo nome não esconde o interno.
const PALAVRAS_ESPECIAIS: &[&str] = &["timer", "t", "temporizador", "alarme", "saida", "som", "audio", "output", "fone", "caixa", "headset", "speaker", "alto-falante", "tocar", "toca", "toque", "play", "ouvir", "spotify", "perfil", "profile", "modo"];

fn is_builtin(w: &str) -> bool {
    PALAVRAS_ESPECIAIS.contains(&w) || builtin().iter().any(|(ws, ..)| ws.contains(&w))
}

fn commands(q: &str) -> Vec<Item> {
    let mut out = Vec::new();

    // "timer 5", "timer 10m", "t 25"
    let mut parts = q.split_whitespace();
    let first = parts.next().unwrap_or("");
    if ["timer", "t", "temporizador", "alarme"].contains(&first) {
        if let Some(n) = parts.next().and_then(|v| v.trim_end_matches("min").trim_end_matches('m').parse::<u32>().ok()).filter(|n| (1..=600).contains(n)) {
            out.push(Item { kind: Kind::Command(Cmd::Timer(n)), title: format!("Timer de {n} min"), sub: "Começa agora na ilha".into(), target: String::new() });
        }
    }
    let list = builtin();
    // "som", "saida fone", "audio caixa"
    if ["saida", "som", "audio", "output"].contains(&first) {
        let rest = q[first.len()..].trim();
        let (title, sub) = if rest.is_empty() { ("Trocar saída de som".to_string(), "Vai para a próxima (fone, caixa...)".to_string()) } else { (format!("Saída de som: {rest}"), "Usa o aparelho com esse nome".to_string()) };
        out.push(Item { kind: Kind::Command(Cmd::AudioOut(rest.to_string())), title, sub, target: String::new() });
        return out;
    }
    if ["fone", "caixa", "headset", "speaker", "alto-falante"].contains(&first) && q.split_whitespace().count() == 1 {
        out.push(Item { kind: Kind::Command(Cmd::AudioOut(first.to_string())), title: format!("Saída de som: {first}"), sub: "Troca o aparelho de som".into(), target: String::new() });
    }
    // "tocar daft punk", "play lofi", "ouvir ..."
    if ["tocar", "toca", "toque", "play", "ouvir", "spotify"].contains(&first) {
        let rest = q[first.len()..].trim();
        if !rest.is_empty() {
            out.push(Item { kind: Kind::Command(Cmd::Spotify(rest.to_string())), title: format!("Tocar \"{rest}\" no Spotify"), sub: "Spotify".into(), target: String::new() });
            return out;
        }
    }
    if ["perfil", "profile", "modo"].contains(&first) {
        let want = parts.next().unwrap_or("");
        for (key, title, sub) in [("normal", "Perfil Normal", "Todas as abas e avisos"), ("trabalho", "Perfil Trabalho", "Abas de trabalho"), ("jogo", "Perfil Jogo", "Poucas abas, avisos quietos")] {
            if want.is_empty() || key.starts_with(want) {
                out.push(Item { kind: Kind::Command(Cmd::Profile(key)), title: title.into(), sub: sub.into(), target: String::new() });
            }
        }
        return out;
    }
    for (words, title, sub, cmd) in &list {
        if *cmd == Cmd::Timer(0) && !out.is_empty() {
            continue;
        }
        // com mais de uma palavra, só vale o começo de uma frase ("proximo papel")
        let casa = if q.split_whitespace().count() <= 1 { words.iter().any(|w| w.starts_with(first) && first.len() >= 2 || *w == first) } else { words.iter().any(|w| w.contains(' ') && w.starts_with(q)) };
        if casa {
            out.push(Item { kind: Kind::Command(cmd.clone()), title: title.to_string(), sub: sub.to_string(), target: String::new() });
        }
    }
    out
}

/// Os resultados para `query`, melhores primeiro.
// ---------- o que você mais abre ----------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Use {
    pub title: String,
    /// 0 programa, 1 arquivo, 2 pasta, 3 site.
    pub kind: u8,
    pub count: u32,
    /// Última vez (segundos Unix).
    pub last: i64,
}

/// Contagem do que foi aberto pelo lançador (fica em `lancador.json`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Usage {
    pub items: HashMap<String, Use>,
}

/// Mais usado + recente: vale mais. Uma semana sem abrir já pesa menos.
pub fn frecency(count: u32, age_secs: i64) -> f32 {
    let day = 86_400;
    let w = if age_secs < day { 1.0 } else if age_secs < 7 * day { 0.7 } else if age_secs < 30 * day { 0.4 } else { 0.15 };
    count.min(30) as f32 * w
}

impl Usage {
    pub fn load(path: &std::path::Path) -> Usage {
        std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &std::path::Path) {
        if let Ok(t) = serde_json::to_string(self) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, t).is_ok() {
                let _ = std::fs::rename(&tmp, path);
            }
        }
    }

    /// Abriu: conta. Só programas, arquivos, pastas e sites.
    pub fn record(&mut self, it: &Item, now: i64) {
        let kind = match it.kind {
            Kind::App => 0,
            Kind::File => 1,
            Kind::Folder => 2,
            Kind::Site => 3,
            _ => return,
        };
        let u = self.items.entry(it.target.clone()).or_default();
        u.title = it.title.clone();
        u.kind = kind;
        u.count += 1;
        u.last = now;
        // não cresce para sempre: some o que tem menos peso
        if self.items.len() > 300 {
            let mut v: Vec<(String, f32)> = self.items.iter().map(|(k, u)| (k.clone(), frecency(u.count, now - u.last))).collect();
            v.sort_by(|a, b| a.1.total_cmp(&b.1));
            for (k, _) in v.into_iter().take(50) {
                self.items.remove(&k);
            }
        }
    }

    /// Pontos a mais na busca (até 240).
    pub fn bonus(&self, target: &str, now: i64) -> i32 {
        self.items.get(target).map_or(0, |u| (frecency(u.count, now - u.last) * 12.0).min(240.0) as i32)
    }

    /// Programas para o painel do lançador: os `n` com mais peso e, fora eles e `fora`, os `m`
    /// abertos por último.
    pub fn apps(&self, n: usize, m: usize, fora: &[String], now: i64) -> (Vec<(&String, &Use)>, Vec<(&String, &Use)>) {
        let mut v: Vec<(&String, &Use)> = self.items.iter().filter(|(_, u)| u.kind == 0).collect();
        v.sort_by(|a, b| frecency(b.1.count, now - b.1.last).total_cmp(&frecency(a.1.count, now - a.1.last)).then_with(|| b.1.last.cmp(&a.1.last)));
        let mut resto = v.split_off(n.min(v.len()));
        resto.retain(|(t, _)| !fora.contains(t));
        resto.sort_by_key(|(_, u)| std::cmp::Reverse(u.last));
        resto.truncate(m);
        (v, resto)
    }

    /// Os N com mais peso, como resultados.
    pub fn top(&self, n: usize, now: i64) -> Vec<Item> {
        let mut v: Vec<(&String, &Use)> = self.items.iter().collect();
        v.sort_by(|a, b| frecency(b.1.count, now - b.1.last).total_cmp(&frecency(a.1.count, now - a.1.last)).then_with(|| b.1.last.cmp(&a.1.last)));
        v.into_iter()
            .take(n)
            .map(|(t, u)| {
                let kind = match u.kind {
                    0 => Kind::App,
                    1 => Kind::File,
                    2 => Kind::Folder,
                    _ => Kind::Site,
                };
                Item { kind, title: u.title.clone(), sub: "Mais usado".into(), target: t.clone() }
            })
            .collect()
    }
}

/// O que deixa a busca pessoal: uso e arquivos abertos há pouco no Windows.
#[derive(Clone, Debug, Default)]
pub struct Learn {
    pub usage: Usage,
    /// Arquivos recentes do sistema (mais novo primeiro).
    pub recent: Vec<Item>,
    /// Quantos mais usados aparecem com a busca vazia.
    pub top: usize,
    /// Favoritos (Ctrl+D): sempre na frente; "go" lista todos.
    pub pins: Vec<Entry>,
    /// Layouts de janelas guardados.
    pub layouts: Vec<String>,
    /// Contagens regressivas (nome, dias).
    pub countdowns: Vec<(String, i64)>,
    /// Conexões SSH salvas (recarregadas quando o lançador abre).
    pub conexoes: Vec<crate::conexoes::Conexao>,
    /// Extensões por pasta (recarregadas quando o lançador abre).
    pub extensoes: Vec<crate::extensoes::Info>,
}

/// "deploy prod": extensão cujo `comando` é a 1ª palavra. Desligada não roda: o Enter abre as Configurações.
pub fn extension_items(q: &str, lista: &[crate::extensoes::Info]) -> Vec<Item> {
    let mut w = q.split_whitespace();
    let Some(first) = w.next().map(fold) else { return Vec::new() };
    let args: Vec<String> = w.map(String::from).collect();
    lista
        .iter()
        // comando igual a um interno (config, tema...) não esconde o interno
        .filter(|e| e.comando.as_deref().is_some_and(|c| fold(c) == first) && !is_builtin(&first))
        .map(|e| {
            let title = if e.descricao.is_empty() { e.nome.clone() } else { format!("{} · {}", e.nome, e.descricao) };
            let (kind, sub) = if e.ligada {
                (Kind::Command(Cmd::Ext(e.id.clone(), args.clone())), if args.is_empty() { "Extensão · Enter roda".to_string() } else { format!("Extensão · Enter roda com: {}", args.join(" ")) })
            } else {
                (Kind::Command(Cmd::Settings), "Desligada · Enter abre Configurações → Extensões para ligar".to_string())
            };
            Item { kind, title, sub, target: String::new() }
        })
        .collect()
}

/// Conexões SSH salvas que casam com `q` (só com texto): até 4 itens.
pub fn connection_items(q: &str, lista: &[crate::conexoes::Conexao]) -> Vec<Item> {
    if q.trim().is_empty() {
        return Vec::new();
    }
    crate::conexoes::desenho::filtrar(lista, q)
        .into_iter()
        .take(4)
        .map(|i| {
            let c = &lista[i];
            Item { kind: Kind::Command(Cmd::Ssh(c.id.clone())), title: crate::conexoes::conectar::titulo(c), sub: format!("{} · {}", c.sigla(), crate::conexoes::desenho::detalhe(c)), target: String::new() }
        })
        .collect()
}

/// Caminhos do config ("a|b|c") → favoritos.
pub fn pins_from(s: &str) -> Vec<Entry> {
    s.split('|')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let pb = PathBuf::from(p);
            // nome = último pedaço (aceita \ e / nos dois sistemas)
            let name = p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().filter(|n| !n.is_empty()).unwrap_or(p).to_string();
            Entry::new(name, p.to_string(), pb.is_dir())
        })
        .collect()
}

/// Fixa ou solta um caminho; devolve o texto novo e se ficou fixado.
pub fn toggle_pin(s: &str, path: &str) -> (String, bool) {
    let mut v: Vec<&str> = s.split('|').map(str::trim).filter(|p| !p.is_empty()).collect();
    let had = v.iter().any(|p| p.eq_ignore_ascii_case(path));
    if had {
        v.retain(|p| !p.eq_ignore_ascii_case(path));
    } else {
        v.push(path);
    }
    (v.join("|"), !had)
}

fn pin_item(e: &Entry) -> Item {
    Item { kind: if e.dir { Kind::Folder } else { Kind::File }, title: e.name.clone(), sub: "Favorito".into(), target: e.target.clone() }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub fn search(query: &str, idx: &Index, clips: &[String]) -> Vec<Item> {
    search_with(query, idx, clips, &Learn::default())
}

pub fn search_with(query: &str, idx: &Index, clips: &[String], learn: &Learn) -> Vec<Item> {
    let raw = query.trim();
    let q = fold(raw);
    let mut out: Vec<Item> = Vec::new();
    let now = now_secs();
    if q.is_empty() {
        // sem texto: favoritos, o que você mais abre, os recentes do Windows e o que copiou
        for it in learn.pins.iter().take(3).map(pin_item).chain(learn.usage.top(learn.top, now)).chain(learn.recent.iter().cloned()) {
            if out.len() >= 6 {
                break;
            }
            if !out.iter().any(|o| o.target == it.target) {
                out.push(it);
            }
        }
        for c in clips.iter() {
            if out.len() >= MAX_RESULTS {
                break;
            }
            out.push(clip_item(c));
        }
        return out;
    }
    // "go" / "go:" / "go cliente": só os favoritos
    if !learn.pins.is_empty() && (q == "go" || q.starts_with("go ") || q.starts_with("go:")) {
        let rest = q[2..].trim_start_matches(':').trim();
        let mut v: Vec<(i32, &Entry)> = learn.pins.iter().filter_map(|e| if rest.is_empty() { Some((0, e)) } else { score(rest, &e.key).filter(|s| *s >= 300).map(|s| (s, e)) }).collect();
        v.sort_by(|a, b| b.0.cmp(&a.0));
        return v.into_iter().take(MAX_RESULTS).map(|(_, e)| pin_item(e)).collect();
    }
    if let Some((a, b)) = convert(raw) {
        out.push(Item { kind: Kind::Answer, title: b.clone(), sub: format!("{a} · Enter copia"), target: b.split(' ').next().unwrap_or("").to_string() });
    } else if let Some(v) = calc(raw) {
        let t = number_text(v);
        out.push(Item { kind: Kind::Answer, title: format!("= {t}"), sub: "Enter copia o resultado".into(), target: t });
    }
    out.extend(sites(&q));
    if let Some(it) = reminder_item(raw) {
        out.push(it); // "lembrar ..." não mistura com o resto
        return out;
    }
    if let Some(it) = ask_item(raw) {
        // "claude desktop" é o programa: só vira pergunta se nenhum programa casar com o texto inteiro
        let programa = !raw.starts_with('?') && idx.apps.iter().any(|e| score(&q, &e.key).is_some_and(|s| s >= 800));
        if !programa {
            return vec![it];
        }
    }
    if let Some(v) = tema_items(raw) {
        return v;
    }
    if let Some(v) = layout_items(&q, &learn.layouts) {
        return v;
    }
    if let Some(v) = countdown_items(&q, &learn.countdowns) {
        return v;
    }
    if let Some(v) = proc_items(&q) {
        return v;
    }
    out.extend(commands(&q));
    let mut scored: Vec<(i32, &Entry, bool)> = Vec::new();
    for e in &idx.apps {
        if let Some(sc) = score(&q, &e.key) {
            scored.push((sc + 150, e, true)); // programas antes de arquivos
        }
    }
    // "pbix" / ".pbix": arquivos com essa extensão vêm antes das pastas de mesmo nome
    let ext = ext_query(&q);
    let words: Vec<&str> = q.split_whitespace().collect();
    for e in &idx.files {
        if let Some(ext) = ext {
            if !e.dir && e.key.rsplit_once('.').is_some_and(|(_, x)| x == ext) {
                scored.push((1010 - e.key.len().min(200) as i32 / 20, e, false));
                continue;
            }
        }
        if let Some(sc) = score(&q, &e.key) {
            if sc >= 500 {
                scored.push((sc, e, false));
                continue;
            }
        }
        if words.len() > 1 {
            if let Some(sc) = words_score(&words, e) {
                scored.push((sc, e, false));
            }
        }
    }
    // favoritos entram mesmo fora do índice, e na frente
    for e in &learn.pins {
        if let Some(sc) = score(&q, &e.key).filter(|s| *s >= 500) {
            scored.retain(|x| x.1.target != e.target);
            scored.push((sc + 300, e, false));
        }
    }
    if !learn.usage.items.is_empty() {
        for x in scored.iter_mut() {
            x.0 += learn.usage.bonus(&x.1.target, now);
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.len().cmp(&b.1.name.len())));
    let mut seen = std::collections::HashSet::new();
    for (_, e, app) in scored {
        if out.len() >= MAX_RESULTS - 1 {
            break;
        }
        if app && !seen.insert(e.key.clone()) {
            continue; // o mesmo programa no menu de todos e no seu
        }
        let kind = if app { Kind::App } else if e.dir { Kind::Folder } else { Kind::File };
        let sub = if app { "Programa".to_string() } else { parent_text(&e.target) };
        out.push(Item { kind, title: e.name.clone(), sub, target: e.target.clone() });
    }
    for c in clips.iter().filter(|c| fold(c).contains(&q)).take(2) {
        if out.len() >= MAX_RESULTS - 1 {
            break;
        }
        out.push(clip_item(c));
    }
    out.push(Item { kind: Kind::Web, title: format!("Pesquisar \"{raw}\" na web"), sub: String::new(), target: raw.to_string() });
    out.truncate(MAX_RESULTS);
    out
}

fn clip_item(c: &str) -> Item {
    let one: String = c.split_whitespace().collect::<Vec<_>>().join(" ");
    Item { kind: Kind::Clip, title: one.chars().take(120).collect(), sub: "Área de transferência · Enter copia".into(), target: c.to_string() }
}

/// "C:\Users\voce\Documents\a.txt" → "Documents" (pasta onde está).
fn parent_text(p: &str) -> String {
    let pb = PathBuf::from(p);
    let parent = pb.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    texto_pasta(&parent, &home)
}

/// Pasta dentro da pessoal vira caminho relativo; "C:\Users\Anabela" não é "Ana" + "bela".
fn texto_pasta(parent: &str, home: &str) -> String {
    if !home.is_empty() {
        if let Some(rest) = parent.strip_prefix(home).filter(|r| r.is_empty() || r.starts_with(['\\', '/'])) {
            let rest = rest.trim_start_matches(['\\', '/']);
            return if rest.is_empty() { "Pasta pessoal".into() } else { rest.to_string() };
        }
    }
    parent.to_string()
}

/// Endereço de busca: `{q}` vira o texto (codificado).
pub fn web_url(template: &str, q: &str) -> String {
    let enc: String = q
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    if template.contains("{q}") {
        template.replace("{q}", &enc)
    } else {
        format!("{template}{enc}")
    }
}

/// Resposta do Claude no lugar dos resultados.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub question: String,
    /// `None` = ainda pensando.
    pub text: Option<String>,
    pub error: bool,
}

/// Estado da caixa de busca.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub query: String,
    pub caret: usize,
    pub sel: usize,
    pub results: Vec<Item>,
    pub answer: Option<Answer>,
    /// PID do processo que espera o segundo Enter para ser encerrado.
    pub armed: Option<u32>,
    /// Painel solto ao lado: mais usados ou a prévia.
    pub painel: crate::launcher_painel::Painel,
}

/// Arquivos e pastas a indexar: só o útil de cada pasta (sem `.git`,
/// `node_modules`, `target`...), até `depth` níveis e `max` itens.
pub fn walk(roots: &[PathBuf], depth: usize, max: usize) -> Vec<Entry> {
    const SKIP: &[&str] = &["node_modules", "target", ".git", "__pycache__", ".venv", "venv", "build", "dist", ".gradle", ".idea", ".vs", "bin", "obj", "AppData", ".cache"];
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    while let Some((dir, d)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if out.len() >= max {
                return out;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.starts_with('~') || name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let path = e.path();
            let is_dir = ft.is_dir();
            out.push(Entry::new(name.clone(), path.display().to_string(), is_dir));
            if is_dir && d + 1 < depth && !SKIP.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                stack.push((path, d + 1));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[cfg(windows)]
    #[test]
    fn lancador_acha_papel() {
        let k = |q: &str| super::search(q, &Default::default(), &[]).into_iter().map(|i| i.kind).find(|k| matches!(k, super::Kind::Command(_)));
        let cmd = |c| Some(super::Kind::Command(c));
        assert_eq!(k("papel"), cmd(super::Cmd::Papeis));
        assert_eq!(k("wallpaper"), cmd(super::Cmd::Papeis));
        assert_eq!(k("papel de parede"), cmd(super::Cmd::Papeis));
        assert_eq!(k("próximo papel"), cmd(super::Cmd::ProximoPapel));
        assert_eq!(k("proximo papel"), cmd(super::Cmd::ProximoPapel));
        assert_eq!(k("pausar papel"), cmd(super::Cmd::PausarPapel));
        assert_eq!(k("continuar papel"), cmd(super::Cmd::PausarPapel));
    }

    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn desligar_acha_a_tela_de_energia() {
        for q in ["desl", "reiniciar", "sair"] {
            assert!(commands(q).iter().any(|i| i.kind == Kind::Command(Cmd::Energia)), "{q}");
        }
    }

    #[test]
    fn pins_and_spotify() {
        let (s, on) = toggle_pin("", r"C:\Clientes\GOInternet");
        assert!(on);
        let (s, _) = toggle_pin(&s, r"C:\Clientes\Ateky");
        assert_eq!(s, r"C:\Clientes\GOInternet|C:\Clientes\Ateky");
        let (s2, on) = toggle_pin(&s, r"c:\clientes\goInternet");
        assert!(!on);
        assert_eq!(s2, r"C:\Clientes\Ateky");
        let learn = Learn { pins: pins_from(&s), ..Default::default() };
        assert_eq!(learn.pins[0].name, "GOInternet");
        let idx = Index::default();
        let t = |q: &str| search_with(q, &idx, &[], &learn).into_iter().map(|i| (i.title, i.sub)).collect::<Vec<_>>();
        assert_eq!(t("go").len(), 2);
        assert_eq!(t("go ateky"), vec![("Ateky".to_string(), "Favorito".to_string())]);
        assert_eq!(t("go:goint")[0].0, "GOInternet");
        assert_eq!(t("gointernet")[0].0, "GOInternet");
        assert_eq!(t("")[0].1, "Favorito");
        // sem favoritos, "go" é uma busca comum
        assert!(search("go", &idx, &[]).iter().all(|i| i.sub != "Favorito"));
        let r = search("tocar daft punk", &idx, &[]);
        assert_eq!(r[0].kind, Kind::Command(Cmd::Spotify("daft punk".into())));
        // "tocar" sozinho continua sendo tocar/pausar
        assert_eq!(search("tocar", &idx, &[])[0].kind, Kind::Command(Cmd::PlayPause));
    }

    #[test]
    fn conexoes_no_lancador() {
        use crate::conexoes::{Auth, Conexao};
        let c = Conexao { id: "abc".into(), tipo: "ssh".into(), nome: "servidor web".into(), grupo: "Cliente Fafa".into(), host: "14.141.0.10".into(), porta: 22, usuario: "fafa".into(), auth: Auth::default(), chave: String::new(), obs: String::new(), ultimo_uso: 0 };
        let lista = vec![c];
        let r = connection_items("fafa", &lista);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].kind, Kind::Command(Cmd::Ssh("abc".into())));
        assert_eq!(r[0].title, "servidor web");
        assert_eq!(r[0].sub, "SSH · fafa@14.141.0.10");
        assert!(connection_items("", &lista).is_empty());
        assert!(connection_items("zzz", &lista).is_empty());
        let idx = Index::default();
        assert!(search("conexoes", &idx, &[]).iter().any(|i| i.kind == Kind::Command(Cmd::Conexoes)));
    }

    #[test]
    fn porta_e_matar() {
        assert_eq!(parse_proc("porta 3000"), Some(ProcQ::Porta(3000)));
        assert!(matches!(parse_proc("porta abc"), Some(ProcQ::Erro(_))));
        assert!(matches!(parse_proc("porta 70000"), Some(ProcQ::Erro(_))));
        assert!(matches!(parse_proc("porta"), Some(ProcQ::Erro(_))));
        assert_eq!(parse_proc("matar Code"), Some(ProcQ::Matar("code".into())));
        assert_eq!(parse_proc("matar 1234"), Some(ProcQ::Matar("1234".into())));
        assert_eq!(parse_proc("portal"), None);
        assert_eq!(parse_proc("timer 5"), None);
        let r = search("porta abc", &Index::default(), &[]);
        assert_eq!(r[0].kind, Kind::Answer);
    }

    #[test]
    fn processos_protegidos() {
        for (pid, n) in [(0, "x.exe"), (4, "System"), (900, "csrss.exe"), (900, "LSASS.EXE"), (900, "svchost.exe"), (900, "explorer.exe"), (900, "winlogon.exe"), (900, "services.exe"), (900, "smss.exe"), (900, "wininit.exe")] {
            assert!(protected(pid, n), "{n}");
        }
        assert!(!protected(1234, "node.exe"));
        assert!(!protected(1234, "Code.exe"));
    }

    #[test]
    fn extensoes_no_lancador() {
        use crate::extensoes::Info;
        let info = |ligada| Info { id: "deploy".into(), nome: "Deploy".into(), descricao: "Publica".into(), comando: Some("deploy".into()), ligada };
        let it = extension_items("Deploy prod --fast", &[info(true)]);
        assert_eq!(it[0].kind, Kind::Command(Cmd::Ext("deploy".into(), vec!["prod".into(), "--fast".into()])));
        assert_eq!(it[0].title, "Deploy · Publica");
        // desligada: só leva às Configurações
        assert_eq!(extension_items("deploy", &[info(false)])[0].kind, Kind::Command(Cmd::Settings));
        assert!(extension_items("deplo", &[info(true)]).is_empty() && extension_items("", &[info(true)]).is_empty());
        assert_eq!(search("extensoes", &Index::default(), &[])[0].kind, Kind::Command(Cmd::Extensoes));
        // comando que só começa como um interno ("re" → reuniao) continua aparecendo; igual a um interno, não
        let com = |c: &str| Info { comando: Some(c.into()), ..info(true) };
        assert_eq!(extension_items("re", &[com("re")]).len(), 1);
        assert!(extension_items("config", &[com("config")]).is_empty());
        assert!(extension_items("som", &[com("som")]).is_empty());
    }

    #[test]
    fn new_commands() {
        let idx = Index::default();
        let learn = Learn { layouts: vec!["Trabalho".into(), "Jogo".into()], countdowns: vec![("Férias".into(), 12)], ..Default::default() };
        let k = |q: &str| search_with(q, &idx, &[], &learn).into_iter().map(|i| i.kind).collect::<Vec<_>>();
        assert_eq!(k("? como faço X no Power BI")[0], Kind::Command(Cmd::Ask("como faço X no Power BI".into())));
        assert_eq!(k("claude o que é DAX"), vec![Kind::Command(Cmd::Ask("o que é DAX".into()))]);
        assert_eq!(k("ocr")[0], Kind::Command(Cmd::Ocr));
        assert_eq!(k("cor")[0], Kind::Command(Cmd::ColorPick));
        assert_eq!(k("som")[0], Kind::Command(Cmd::AudioOut(String::new())));
        assert_eq!(k("saida fone")[0], Kind::Command(Cmd::AudioOut("fone".into())));
        assert_eq!(k("fone")[0], Kind::Command(Cmd::AudioOut("fone".into())));
        assert_eq!(k("layout").len(), 2);
        assert_eq!(k("layout trab"), vec![Kind::Command(Cmd::LayoutLoad("Trabalho".into())), Kind::Command(Cmd::LayoutSave("trab".into()))]);
        assert_eq!(k("salvar layout estudo"), vec![Kind::Command(Cmd::LayoutSave("estudo".into()))]);
        assert_eq!(k("apagar layout jo"), vec![Kind::Command(Cmd::LayoutDelete("Jogo".into()))]);
        let t = search_with("faltam", &idx, &[], &learn);
        assert_eq!(t[0].title, "Férias em 12 dias");
    }

    #[test]
    fn learns_from_use() {
        let f = |name: &str, target: &str| Entry::new(name.into(), target.into(), false);
        let idx = Index { apps: Vec::new(), files: vec![f("Relatório Vendas.pbix", r"C:\a\Relatório Vendas.pbix"), f("Relatório Estoque.pbix", r"C:\a\Relatório Estoque.pbix")] };
        let first = |l: &Learn| search_with("relatorio", &idx, &[], l)[0].title.clone();
        let mut l = Learn { top: 3, ..Default::default() };
        // sem uso: o nome mais curto
        assert_eq!(first(&l), "Relatório Vendas.pbix");
        let now = now_secs();
        let est = Item { kind: Kind::File, title: "Relatório Estoque.pbix".into(), sub: String::new(), target: r"C:\a\Relatório Estoque.pbix".into() };
        l.usage.record(&est, now);
        l.usage.record(&est, now);
        assert_eq!(first(&l), "Relatório Estoque.pbix");
        // busca vazia: mais usados, depois recentes, depois o que copiou
        l.recent = vec![Item { kind: Kind::File, title: "notas.txt".into(), sub: "Recente".into(), target: r"C:\r\notas.txt.lnk".into() }];
        let r = search_with("", &idx, &["copiado".into()], &l);
        assert_eq!(r.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Relatório Estoque.pbix", "notas.txt", "copiado"]);
        // comandos e respostas não contam
        l.usage.record(&Item { kind: Kind::Answer, title: "= 4".into(), sub: String::new(), target: "4".into() }, now);
        assert_eq!(l.usage.items.len(), 1);
        assert!(frecency(10, 0) > frecency(10, 10 * 86_400));
    }

    #[test]
    fn reminders() {
        // agora: 10:00 local (e uns segundos); meia-noite = agora - segundos - 10 h
        let now = 1_000_000;
        let day0 = now - now % 60 - 600 * 60;
        let r = |q: &str| reminder(q, now, 600);
        assert_eq!(r("lembrar 15min ligar cliente"), Some((now + 900, "ligar cliente".into(), "em 15 min · 10:15".into())));
        assert_eq!(r("lembrar 15 min ligar"), Some((now + 900, "ligar".into(), "em 15 min · 10:15".into())));
        assert_eq!(r("lembrar em 2h pagar"), Some((now + 7200, "pagar".into(), "em 2 h · 12:00".into())));
        assert_eq!(r("lembrar 1h30 tirar o bolo").map(|x| x.0), Some(now + 90 * 60));
        assert_eq!(r("lembrete 14:30 reunião"), Some((day0 + 870 * 60, "reunião".into(), "hoje às 14:30".into())));
        assert_eq!(r("lembrar às 9h pão"), Some((day0 + 86_400 + 540 * 60, "pão".into(), "amanhã às 09:00".into())));
        assert_eq!(r("lembrar amanhã pagar conta"), Some((day0 + 86_400 + 540 * 60, "pagar conta".into(), "amanhã às 09:00".into())));
        assert_eq!(r("lembrar amanha às 18:15 academia").map(|x| x.0), Some(day0 + 86_400 + (18 * 60 + 15) * 60));
        assert_eq!(r("lembrar 10 de beber água").map(|x| x.1), Some("beber água".into()));
        assert_eq!(r("lembrar 5").map(|x| x.1), Some("Lembrete".into()));
        assert_eq!(r("lembrar ligar cliente"), None);
        assert_eq!(r("timer 5"), None);
    }

    #[test]
    fn extension_and_words() {
        let f = |name: &str, target: &str, dir: bool| Entry::new(name.into(), target.into(), dir);
        let idx = Index {
            apps: Vec::new(),
            files: vec![
                f("PBIX", r"C:\S\Clientes\Ateky\PBIX", true),
                f("Ateky - Estoque.pbix", r"C:\S\Clientes\Ateky\PBIX\Ateky - Estoque.pbix", false),
                f("GOInternet - ESTOQUE.pbix", r"C:\S\Clientes\GOInternet\PBIX\GOInternet - ESTOQUE.pbix", false),
                f("GOInternet - Main.pbix", r"C:\S\Clientes\GOInternet\PBIX\GOInternet - Main.pbix", false),
                f("notas.txt", r"C:\S\notas.txt", false),
            ],
        };
        let titles = |q: &str| search(q, &idx, &[]).into_iter().filter(|i| i.kind != Kind::Web).map(|i| i.title).collect::<Vec<_>>();
        // extensão: só arquivos .pbix, antes da pasta PBIX
        let t = titles("pbix");
        assert!(t[0].ends_with(".pbix") && t[1].ends_with(".pbix") && t[2].ends_with(".pbix"), "{t:?}");
        assert!(!t.iter().any(|x| x == "notas.txt"));
        assert!(titles(".pbix")[0].ends_with(".pbix"));
        // várias palavras
        assert_eq!(titles("gointernet estoque").first().map(String::as_str), Some("GOInternet - ESTOQUE.pbix"));
        // palavra no caminho (pasta Ateky) + palavra no nome
        assert_eq!(titles("ateky estoque").first().map(String::as_str), Some("Ateky - Estoque.pbix"));
        assert!(titles("goint main").contains(&"GOInternet - Main.pbix".to_string()));
        assert!(titles("zzz estoque").is_empty());
    }

    #[test]
    fn walk_finds_deep_files() {
        // como a biblioteca do SharePoint: Site/Clientes/X/PBIX/arquivo.pbix
        let root = std::env::temp_dir().join(format!("ilhota-walk-{}", std::process::id()));
        let deep = root.join("Site - Documentos").join("Clientes").join("GOInternet").join("PBIX");
        std::fs::create_dir_all(&deep).unwrap();
        std::fs::write(deep.join("GOInternet - Main.pbix"), b"x").unwrap();
        let files = walk(&[root.clone()], 7, 1000);
        let idx = Index { apps: Vec::new(), files };
        let r = search("gointernet", &idx, &[]);
        assert!(r.iter().any(|i| i.title == "GOInternet - Main.pbix"), "{:?}", r.iter().map(|i| &i.title).collect::<Vec<_>>());
        let shallow = walk(&[root.clone()], 3, 1000);
        assert!(!shallow.iter().any(|e| e.name.ends_with(".pbix")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn math() {
        assert_eq!(calc("2+3*4"), Some(14.0));
        assert_eq!(calc("(1,5+2)^2"), Some(12.25));
        assert_eq!(calc("sqrt 16"), Some(4.0));
        assert_eq!(calc("20% de 150"), Some(30.0));
        assert_eq!(calc("50%"), Some(0.5));
        assert_eq!(calc("10 / 4"), Some(2.5));
        assert_eq!(calc("-3 + 1"), Some(-2.0));
        assert_eq!(calc("spotify"), None);
        assert_eq!(calc("42"), None);
        assert_eq!(calc("2pi").map(|v| (v * 100.0).round()), Some(628.0));
        assert_eq!(number_text(1234567.5), "1.234.567,5");
        assert_eq!(number_text(-0.25), "-0,25");
        assert_eq!(number_text(3.0), "3");
    }

    #[test]
    fn casos_de_borda() {
        // fração que arredonda para o inteiro seguinte não sai com vírgula sobrando
        assert_eq!(number_text(2.9999999996), "3");
        assert_eq!(number_text(1.5), "1,5");
        // conta enorme é recusada antes do parser recursivo
        assert!(calc(&"(".repeat(5000)).is_none());
        // "daqui a" é expressão de tempo
        assert_eq!(reminder("lembrar daqui a 15 minutos pagar conta", 1_000_000, 0).map(|r| r.1), Some("pagar conta".to_string()));
        // pasta pessoal: só corta no separador
        assert_eq!(texto_pasta("C:\\Users\\Anabela\\Docs", "C:\\Users\\Ana"), "C:\\Users\\Anabela\\Docs");
        assert_eq!(texto_pasta("C:\\Users\\Ana\\Docs", "C:\\Users\\Ana"), "Docs");
        assert_eq!(texto_pasta("C:\\Users\\Ana", "C:\\Users\\Ana"), "Pasta pessoal");
    }

    #[test]
    fn units() {
        assert_eq!(convert("10 km em mi").unwrap().1, "6,2137 mi");
        assert_eq!(convert("100 f para c").unwrap().1, "37,78 °C");
        assert_eq!(convert("5,5 kg to lb").unwrap().1, "12,1254 lb");
        assert_eq!(convert("2 gb em mb").unwrap().1, "2.048 mb");
        assert_eq!(convert("90 min em h").unwrap().1, "1,5 h");
        assert!(convert("10 kg em km").is_none());
        assert!(convert("abacate em banana").is_none());
    }

    #[test]
    fn ranking() {
        assert!(score("spot", "spotify").unwrap() > score("spot", "windows spotlight").unwrap());
        assert!(score("code", "visual studio code").is_some());
        assert!(score("vsc", "visual studio code").is_some());
        assert!(score("sptfy", "spotify").is_some());
        assert!(score("zz", "spotify").is_none());
        assert_eq!(fold("Configurações"), "configuracoes");
        let idx = Index { apps: vec![Entry::new("Spotify".into(), "a".into(), false), Entry::new("Discord".into(), "b".into(), false)], files: vec![Entry::new("spot.txt".into(), "c".into(), false)] };
        let r = search("spot", &idx, &[]);
        assert_eq!(r[0].title, "Spotify");
        assert_eq!(r.last().unwrap().kind, Kind::Web);
        let r = search("timer 5", &idx, &[]);
        assert_eq!(r[0].kind, Kind::Command(Cmd::Timer(5)));
        let r = search("2+2", &idx, &[]);
        assert_eq!(r[0].title, "= 4");
        let r = search("", &idx, &["copiado".into()]);
        assert_eq!(r[0].kind, Kind::Clip);
        assert_eq!(web_url("https://www.google.com/search?q={q}", "olá mundo"), "https://www.google.com/search?q=ol%C3%A1+mundo");
    }
}

#[cfg(test)]
mod online_tests {
    use super::*;

    #[test]
    fn known_sites() {
        let r = sites("you");
        assert_eq!(r[0].title, "YouTube");
        assert_eq!(r[0].target, "https://www.youtube.com");
        let r = sites("youtube gato preto");
        assert_eq!(r[0].target, "https://www.youtube.com/results?search_query=gato+preto");
        assert!(sites("y").is_empty());
        assert!(sites("xyzabc").is_empty());
        let idx = Index::default();
        assert_eq!(search("youtube", &idx, &[])[0].kind, Kind::Site);
    }

    #[test]
    fn currency_parse() {
        assert_eq!(currency_query("100 usd"), Some((100.0, "USD", "BRL")));
        assert_eq!(currency_query("50 euros em reais"), Some((50.0, "EUR", "BRL")));
        assert_eq!(currency_query("r$ 20 em usd"), Some((20.0, "BRL", "USD")));
        assert_eq!(currency_query("20 reais"), Some((20.0, "BRL", "USD")));
        assert_eq!(currency_query("10 km em m"), None);
        assert_eq!(currency_query("100 usd em usd"), None);
    }

    #[test]
    fn currency_math() {
        let mut r = std::collections::HashMap::new();
        r.insert("BRL".to_string(), 5.0);
        r.insert("EUR".to_string(), 0.5);
        assert_eq!(currency_answer(10.0, "USD", "BRL", &r).unwrap().title, "50,00 BRL");
        assert_eq!(currency_answer(10.0, "EUR", "BRL", &r).unwrap().title, "100,00 BRL");
        assert_eq!(money_text(1234.5), "1.234,50");
    }

    #[test]
    fn translate_parse() {
        assert_eq!(translate_query("en: bom dia"), Some(("pt", "en", "bom dia".to_string())));
        assert_eq!(translate_query("pt: good morning"), Some(("en", "pt", "good morning".to_string())));
        assert_eq!(translate_query("traduzir Hello there"), Some(("en", "pt", "Hello there".to_string())));
        assert_eq!(translate_query("http://x"), None);
        // acento no texto: antes cortava no meio do "ç" e a ilha fechava
        assert_eq!(translate_query("traduzir ação"), Some(("en", "pt", "ação".to_string())));
        assert_eq!(translate_query("Tradúzir maçã verde"), Some(("en", "pt", "maçã verde".to_string())));
    }
}
