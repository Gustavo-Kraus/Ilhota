//! Lançador (Alt+Espaço): caixa de busca na ilha para abrir programas e
//! arquivos, fazer contas, converter unidades, ver o histórico da área de
//! transferência e mandar comandos (timer, música, foco...).
//!
//! Este arquivo é só lógica (busca, contas, conversões, comandos), igual em
//! qualquer sistema. Quem lista os programas e arquivos e abre as coisas é
//! `launcher_sys` (Windows hoje; Linux depois, com os `.desktop`).

use std::path::PathBuf;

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
    Capture,
    /// "normal", "trabalho" ou "jogo".
    Profile(&'static str),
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
    let initials: String = words.iter().filter_map(|w| w.chars().next()).collect();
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
    let int = r.trunc() as u64;
    let frac = r - r.trunc();
    let mut ints = int.to_string();
    let mut grouped = String::new();
    while ints.len() > 3 {
        let tail = ints.split_off(ints.len() - 3);
        grouped = format!(".{tail}{grouped}");
    }
    grouped = format!("{ints}{grouped}");
    let mut out = if neg { format!("-{grouped}") } else { grouped };
    if frac > 0.0 {
        let f = format!("{frac:.8}");
        let f = f.trim_start_matches('0').trim_start_matches('.').trim_end_matches('0');
        if !f.is_empty() {
            out.push(',');
            out.push_str(f);
        }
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
        if let Some(rest) = low.strip_prefix(pre) {
            let text = raw[raw.len() - rest.len()..].trim();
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

// ---------- comandos ----------

/// Comandos da ilha: (palavras, título, comando).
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
    let list: &[(&[&str], &str, &str, Cmd)] = &[
        (&["timer", "temporizador"], "Timer", "Começa o timer rápido (timer 10 = 10 min)", Cmd::Timer(0)),
        (&["foco", "focus", "pomodoro"], "Foco", "Liga ou pausa o timer de foco", Cmd::Focus),
        (&["cronometro", "stopwatch"], "Cronômetro", "Começa ou pausa", Cmd::Stopwatch),
        (&["pausar", "tocar", "play", "pause", "musica"], "Tocar / pausar", "Música", Cmd::PlayPause),
        (&["proxima", "next", "pular"], "Próxima música", "Música", Cmd::Next),
        (&["anterior", "prev", "voltar"], "Música anterior", "Música", Cmd::Prev),
        (&["config", "configuracoes", "ajustes", "settings"], "Configurações da Ilhota", "", Cmd::Settings),
        (&["explorador", "arquivos", "explorer"], "Explorador de arquivos", "", Cmd::Explorer),
        (&["prateleira", "shelf"], "Prateleira", "Arquivos guardados na ilha", Cmd::Shelf),
        (&["bloquear", "lock"], "Bloquear o computador", "", Cmd::Lock),
        (&["captura", "capturar", "print", "recorte", "screenshot"], "Capturar a tela", "Recorte que vai para a Prateleira", Cmd::Capture),
    ];
    if ["perfil", "profile", "modo"].contains(&first) {
        let want = parts.next().unwrap_or("");
        for (key, title, sub) in [("normal", "Perfil Normal", "Todas as abas e avisos"), ("trabalho", "Perfil Trabalho", "Abas de trabalho"), ("jogo", "Perfil Jogo", "Poucas abas, avisos quietos")] {
            if want.is_empty() || key.starts_with(want) {
                out.push(Item { kind: Kind::Command(Cmd::Profile(key)), title: title.into(), sub: sub.into(), target: String::new() });
            }
        }
        return out;
    }
    for (words, title, sub, cmd) in list {
        if *cmd == Cmd::Timer(0) && !out.is_empty() {
            continue;
        }
        if words.iter().any(|w| w.starts_with(first) && first.len() >= 2 || *w == first) && q.split_whitespace().count() <= 1 {
            out.push(Item { kind: Kind::Command(cmd.clone()), title: title.to_string(), sub: sub.to_string(), target: String::new() });
        }
    }
    out
}

/// Os resultados para `query`, melhores primeiro.
pub fn search(query: &str, idx: &Index, clips: &[String]) -> Vec<Item> {
    let raw = query.trim();
    let q = fold(raw);
    let mut out = Vec::new();
    if q.is_empty() {
        // sem texto: o histórico da área de transferência
        for c in clips.iter().take(MAX_RESULTS) {
            out.push(clip_item(c));
        }
        return out;
    }
    if let Some((a, b)) = convert(raw) {
        out.push(Item { kind: Kind::Answer, title: b.clone(), sub: format!("{a} · Enter copia"), target: b.split(' ').next().unwrap_or("").to_string() });
    } else if let Some(v) = calc(raw) {
        let t = number_text(v);
        out.push(Item { kind: Kind::Answer, title: format!("= {t}"), sub: "Enter copia o resultado".into(), target: t });
    }
    out.extend(sites(&q));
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
    if !home.is_empty() && parent.starts_with(&home) {
        let rest = parent[home.len()..].trim_start_matches(['\\', '/']);
        return if rest.is_empty() { "Pasta pessoal".into() } else { rest.to_string() };
    }
    parent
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

/// Estado da caixa de busca.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub query: String,
    pub caret: usize,
    pub sel: usize,
    pub results: Vec<Item>,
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
    use super::*;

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
    }
}
