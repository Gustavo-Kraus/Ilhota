//! Filtros da busca (tipo, data, tamanho): o que cada um aceita, o painel de botões e as
//! etiquetas dos que estão ligados. Digitar `tipo:pdf` na busca vira etiqueta também.

use super::*;
use crate::render::{with_alpha, Align, Shape};
use crate::settings::dobra;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Campo {
    Tipo,
    Data,
    Tamanho,
}

/// Um filtro ligado: o campo e o valor já arrumado ("imagem", "pdf", "hoje", ">100mb").
pub(super) type Filtro = (Campo, String);

struct Pronto {
    campo: Campo,
    valor: &'static str,
    nome: &'static str,
    icone: char,
    cor: Color,
    exts: &'static [&'static str],
}

const fn pronto(campo: Campo, valor: &'static str, nome: &'static str) -> Pronto {
    let (icone, cor) = visual(campo);
    Pronto { campo, valor, nome, icone, cor, exts: &[] }
}

const fn visual(c: Campo) -> (char, Color) {
    match c {
        Campo::Tipo => ('\u{E8A5}', [0.45, 0.68, 1.0, 1.0]),
        Campo::Data => ('\u{E787}', [0.38, 0.82, 0.62, 1.0]),
        Campo::Tamanho => ('\u{EDA2}', [1.0, 0.62, 0.38, 1.0]),
    }
}

const PRONTOS: [Pronto; 16] = [
    Pronto { campo: Campo::Tipo, valor: "imagem", nome: "Imagens", icone: '\u{E8B9}', cor: [0.25, 0.82, 0.78, 1.0], exts: &["jpg", "jpeg", "png", "gif", "bmp", "webp", "heic", "heif", "tif", "tiff", "svg", "avif", "jfif", "ico", "psd", "raw", "cr2", "nef", "arw", "dng"] },
    Pronto { campo: Campo::Tipo, valor: "video", nome: "Vídeos", icone: '\u{E714}', cor: [0.70, 0.55, 1.0, 1.0], exts: &["mp4", "mkv", "mov", "avi", "wmv", "webm", "m4v", "mpg", "mpeg", "flv", "3gp"] },
    Pronto { campo: Campo::Tipo, valor: "musica", nome: "Músicas", icone: '\u{EC4F}', cor: [1.0, 0.50, 0.70, 1.0], exts: &["mp3", "flac", "m4a", "wav", "ogg", "opus", "aac", "wma", "aiff", "mid"] },
    Pronto { campo: Campo::Tipo, valor: "documento", nome: "Documentos", icone: '\u{E8A5}', cor: [0.45, 0.68, 1.0, 1.0], exts: &["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "txt", "rtf", "md", "csv", "epub"] },
    Pronto { campo: Campo::Tipo, valor: "compactado", nome: "Compactados", icone: '\u{E7B8}', cor: [1.0, 0.70, 0.35, 1.0], exts: &["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "zst", "iso"] },
    Pronto { campo: Campo::Tipo, valor: "pasta", nome: "Pastas", icone: '\u{E8B7}', cor: [1.0, 0.83, 0.36, 1.0], exts: &[] },
    pronto(Campo::Data, "hoje", "Hoje"),
    pronto(Campo::Data, "ontem", "Ontem"),
    pronto(Campo::Data, "semana", "7 dias"),
    pronto(Campo::Data, "mes", "Este mês"),
    pronto(Campo::Data, "ano", "Este ano"),
    pronto(Campo::Tamanho, "<1mb", "< 1 MB"),
    pronto(Campo::Tamanho, ">1mb", "> 1 MB"),
    pronto(Campo::Tamanho, ">10mb", "> 10 MB"),
    pronto(Campo::Tamanho, ">100mb", "> 100 MB"),
    pronto(Campo::Tamanho, ">1gb", "> 1 GB"),
];

fn achar_pronto(f: &Filtro) -> Option<&'static Pronto> {
    PRONTOS.iter().find(|p| p.campo == f.0 && p.valor == f.1)
}

/// A cor do tipo deste arquivo no painel de filtros.
pub(super) fn cor_do_tipo(e: &Entry) -> Option<Color> {
    PRONTOS.iter().find(|p| p.campo == Campo::Tipo && p.exts.contains(&e.ext.as_str())).map(|p| p.cor)
}

/// "1,5gb" em bytes; sem unidade, já são bytes.
fn bytes(t: &str) -> Option<u64> {
    let fim = t.find(|c: char| !c.is_ascii_digit() && c != ',' && c != '.').unwrap_or(t.len());
    let n: f64 = t[..fim].replace(',', ".").parse().ok()?;
    let mult = match &t[fim..] {
        "" | "b" => 1u64,
        "k" | "kb" => 1 << 10,
        "m" | "mb" => 1 << 20,
        "g" | "gb" => 1 << 30,
        "t" | "tb" => 1 << 40,
        _ => return None,
    };
    Some((n * mult as f64) as u64)
}

/// Separa o sinal: ">=10mb" → (">=", "10mb").
fn sinal(t: &str) -> (&str, &str) {
    [">=", "<=", ">", "<"].into_iter().find_map(|o| t.strip_prefix(o).map(|r| (o, r))).unwrap_or(("", t))
}

/// Tamanhos aceitos, com as pontas. Sem sinal: a partir daquele.
fn faixa_bytes(t: &str) -> Option<(u64, u64)> {
    if let Some((a, b)) = t.split_once("..") {
        return Some((bytes(a)?, bytes(b)?)).filter(|(a, b)| a <= b);
    }
    let (op, v) = sinal(t);
    let n = bytes(v)?;
    match op {
        ">" => Some((n.saturating_add(1), u64::MAX)),
        "<" => Some((0, n.checked_sub(1)?)),
        "<=" => Some((0, n)),
        _ => Some((n, u64::MAX)),
    }
}

pub(super) fn hoje() -> (i32, u32, u32) {
    let t = crate::platform::local_time();
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

fn inicio_do_mes(a: i32, m: u32) -> i64 {
    fs::days(a, m, 1)
}

fn fim_do_mes(a: i32, m: u32) -> i64 {
    if m == 12 { fs::days(a + 1, 1, 1) - 1 } else { fs::days(a, m + 1, 1) - 1 }
}

/// "2026", "12/2026", "25/12/2026" ou "25/12" (deste ano): primeiro e último dia.
fn dias(t: &str, ano: i32) -> Option<(i64, i64)> {
    if t.split('/').any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let p: Vec<u32> = t.split('/').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let ano_ok = |a: u32| (1601..=9999).contains(&a).then_some(a as i32);
    let mes_ok = |m: u32| (1..=12).contains(&m).then_some(m);
    let dia = |d: u32, m: u32, a: i32| {
        let (n, m) = (fs::days(a, mes_ok(m)?, d), m);
        (d >= 1 && n <= fim_do_mes(a, m)).then_some((n, n))
    };
    match p[..] {
        [a] => ano_ok(a).map(|a| (inicio_do_mes(a, 1), fim_do_mes(a, 12))),
        [m, a] if a > 31 => Some((inicio_do_mes(ano_ok(a)?, mes_ok(m)?), fim_do_mes(a as i32, m))),
        [d, m] => dia(d, m, ano),
        [d, m, a] => dia(d, m, ano_ok(a)?),
        _ => None,
    }
}

/// Dias aceitos, com as pontas. Arquivo com data no futuro conta como de hoje.
fn faixa_dias(t: &str, (a, m, d): (i32, u32, u32)) -> Option<(i64, i64)> {
    let hoje = fs::days(a, m, d);
    match t {
        "hoje" => return Some((hoje, i64::MAX)),
        "ontem" => return Some((hoje - 1, hoje - 1)),
        "semana" => return Some((hoje - 6, i64::MAX)),
        "mes" => return Some((inicio_do_mes(a, m), i64::MAX)),
        "ano" => return Some((inicio_do_mes(a, 1), i64::MAX)),
        _ => {}
    }
    if let Some((x, y)) = t.split_once("..") {
        return Some((dias(x, a)?.0, dias(y, a)?.1)).filter(|(x, y)| x <= y);
    }
    let (op, v) = sinal(t);
    let (x, y) = dias(v, a)?;
    Some(match op {
        ">" => (y + 1, i64::MAX),
        ">=" => (x, i64::MAX),
        "<" => (i64::MIN, x - 1),
        "<=" => (i64::MIN, y),
        _ => (x, y),
    })
}

/// O valor arrumado, se este campo entende ele.
fn arruma(campo: Campo, v: &str, hoje: (i32, u32, u32)) -> Option<String> {
    let v = dobra(v);
    match campo {
        Campo::Tipo => {
            let v = v.trim_start_matches(['*', '.']);
            Some(match v {
                "imagens" | "foto" | "fotos" => "imagem",
                "videos" => "video",
                "musicas" | "audio" | "audios" => "musica",
                "documentos" => "documento",
                "compactados" => "compactado",
                "pastas" => "pasta",
                v => v,
            })
            .filter(|v| !v.is_empty() && v.chars().all(char::is_alphanumeric))
            .map(Into::into)
        }
        Campo::Data => {
            let v = if v == "7dias" { "semana".into() } else { v };
            faixa_dias(&v, hoje).map(|_| v)
        }
        Campo::Tamanho => faixa_bytes(&v).map(|_| v),
    }
}

/// O que foi digitado na busca: o nome procurado, os filtros e o primeiro que não deu
/// para entender. Um campo ainda sem valor (`tipo:`) não conta como nada.
pub(super) fn separa(texto: &str, hoje: (i32, u32, u32)) -> (String, Vec<Filtro>, Option<String>) {
    let (mut nome, mut filtros, mut ruim, mut achou) = (Vec::new(), Vec::new(), None, false);
    for t in texto.split_whitespace() {
        let campo = t.split_once(':').and_then(|(c, v)| {
            let c = match dobra(c).as_str() {
                "tipo" => Campo::Tipo,
                "data" => Campo::Data,
                "tamanho" => Campo::Tamanho,
                _ => return None,
            };
            Some((c, v))
        });
        let Some((c, v)) = campo else {
            nome.push(t);
            continue;
        };
        achou = true;
        // vários tipos: "tipo:pdf,docx" (nos tamanhos a vírgula é decimal)
        for v in if c == Campo::Tipo { v.split(',').collect() } else { vec![v] } {
            match arruma(c, v, hoje) {
                Some(v) => filtros.push((c, v)),
                None if v.is_empty() => {}
                None => {
                    ruim = ruim.or(Some(t.to_string()));
                    // no Linux o nome pode ter dois pontos
                    if cfg!(target_os = "linux") {
                        nome.push(t);
                    }
                }
            }
        }
    }
    (if achou { nome.join(" ") } else { texto.trim().to_string() }, filtros, ruim)
}

/// Liga o filtro. Tipos se somam; data e tamanho trocam o anterior.
fn liga(lista: &mut Vec<Filtro>, f: Filtro) {
    if f.0 != Campo::Tipo {
        lista.retain(|x| x.0 != f.0);
    }
    if !lista.contains(&f) {
        lista.push(f);
    }
}

fn rotulo(f: &Filtro) -> String {
    if let Some(p) = achar_pronto(f) {
        return p.nome.into();
    }
    match f.0 {
        Campo::Tipo => f.1.to_uppercase(),
        c => {
            let v = if c == Campo::Tamanho {
                let espaco = |t: &str| t.find(|c: char| c.is_ascii_alphabetic()).map_or(t.to_string(), |i| format!("{} {}", &t[..i], &t[i..]));
                f.1.split("..").map(espaco).collect::<Vec<_>>().join("..").to_uppercase()
            } else {
                f.1.clone()
            };
            match sinal(&v) {
                _ if v.contains("..") => v.replace("..", " a "),
                ("", v) if c == Campo::Data => v.into(),
                ("" | ">=", v) => format!("a partir de {v}"),
                ("<=", v) => format!("até {v}"),
                (op, v) => format!("{op} {v}"),
            }
        }
    }
}

/// A busca pronta para comparar com cada item.
#[derive(Clone, Debug, Default)]
pub(super) struct Busca {
    /// Em minúsculas.
    pub nome: String,
    tipos: Vec<String>,
    dias: Option<(i64, i64)>,
    bytes: Option<(u64, u64)>,
}

impl Busca {
    pub(super) fn nova(texto: &str, ligados: &[Filtro], hoje: (i32, u32, u32)) -> Busca {
        let (nome, digitados, _) = separa(texto, hoje);
        let mut todos = ligados.to_vec();
        digitados.into_iter().for_each(|f| liga(&mut todos, f));
        let mut b = Busca { nome: nome.to_lowercase(), ..Default::default() };
        for (c, v) in todos {
            match c {
                Campo::Tipo => b.tipos.push(v),
                Campo::Data => b.dias = faixa_dias(&v, hoje),
                Campo::Tamanho => b.bytes = faixa_bytes(&v),
            }
        }
        b
    }

    pub(super) fn so_nome(&self) -> bool {
        self.tipos.is_empty() && self.dias.is_none() && self.bytes.is_none()
    }

    pub(super) fn vazia(&self) -> bool {
        self.nome.is_empty() && self.so_nome()
    }

    pub(super) fn casa(&self, e: &Entry) -> bool {
        let tipo = |t: &String| match PRONTOS.iter().find(|p| p.campo == Campo::Tipo && p.valor == t) {
            Some(p) if p.valor == "pasta" => e.is_dir,
            Some(p) => !e.is_dir && p.exts.contains(&e.ext.as_str()),
            None => !e.is_dir && e.ext == *t,
        };
        (self.tipos.is_empty() || self.tipos.iter().any(tipo))
            && self.bytes.is_none_or(|(a, b)| !e.is_dir && (a..=b).contains(&e.size))
            && (self.nome.is_empty() || fs::casa_busca(&e.name.to_lowercase(), &self.nome))
            && self.dias.is_none_or(|(a, b)| fs::local_ymd(e.modified).is_some_and(|(y, m, d)| (a..=b).contains(&fs::days(y, m, d))))
    }
}

impl Explorer {
    pub(super) fn busca(&self) -> Busca {
        Busca::nova(&self.search, &self.filtros, hoje())
    }

    /// Dá para procurar nas subpastas sozinho: há filtro ou duas letras.
    pub(super) fn busca_basta(&self) -> bool {
        let b = self.busca();
        !b.so_nome() || b.nome.chars().count() >= 2
    }

    /// Os filtros digitados e completos viram etiquetas e saem do texto.
    pub(super) fn guarda_digitados(&mut self) {
        let (nome, novos, ruim) = separa(&self.search, hoje());
        if novos.is_empty() || ruim.is_some() {
            return;
        }
        novos.into_iter().for_each(|f| liga(&mut self.filtros, f));
        self.search = nome;
        if !self.search.is_empty() {
            self.search.push(' ');
        }
        self.caret = self.search.chars().count();
    }

    pub(super) fn abrir_filtros(&mut self, abrir: bool) {
        if abrir && self.look {
            self.set_look(false);
        }
        self.painel_filtros = abrir && self.path.is_some();
        self.invalidate();
    }

    pub(super) fn alternar_filtro(&mut self, i: u8) {
        let Some(p) = PRONTOS.get(i as usize) else { return };
        let f = (p.campo, p.valor.to_string());
        if let Some(k) = self.filtros.iter().position(|x| *x == f) {
            self.filtros.remove(k);
        } else {
            liga(&mut self.filtros, f);
        }
        self.filtros_mudaram();
    }

    pub(super) fn tirar_filtro(&mut self, i: u8) {
        if (i as usize) < self.filtros.len() {
            self.filtros.remove(i as usize);
            self.etiqueta_saiu = Some(std::time::Instant::now());
            self.filtros_mudaram();
        }
    }

    pub(super) fn limpar_filtros(&mut self) {
        self.filtros.clear();
        self.etiqueta_saiu = Some(std::time::Instant::now());
        self.filtros_mudaram();
    }

    /// Este clique é o segundo de um duplo clique que tirou uma etiqueta?
    pub(super) fn sobra_de_etiqueta(&self) -> bool {
        self.etiqueta_saiu.is_some_and(|t| t.elapsed().as_millis() < 500)
    }

    fn filtros_mudaram(&mut self) {
        self.scroll = 0.0;
        // procurando nas subpastas: procura de novo (um filtro a menos traz mais itens)
        let lista = self.deep.as_ref().is_some_and(|d| d.label.is_some()); // cesta, marcador
        if !lista && (self.subpastas || self.deep.is_some()) {
            if self.busca().vazia() {
                self.end_deep();
            } else {
                self.start_deep();
            }
        }
        self.resort();
        self.timer(T_PREVIEW, 140); // o item da prévia pode ter saído da lista
        self.invalidate();
    }

    /// "Nesta pasta" ou "Com subpastas".
    pub(super) fn procurar_em(&mut self, subpastas: bool) {
        self.subpastas = subpastas;
        if !subpastas {
            self.end_deep();
        } else if self.deep.is_none() {
            self.start_deep();
        }
        self.invalidate();
    }

    fn pilula(&mut self, r: Rect, raio: f32, cor: Color, ligado: bool, por_cima: bool) {
        let (s, p) = (self.s, &self.pal);
        if ligado {
            self.r.round_rect(r, raio, with_alpha(cor, 0.75));
            let d = Rect::new(r.x + s, r.y + s, r.w - 2.0 * s, r.h - 2.0 * s);
            self.r.round_rect(d, raio - s, p.raised);
            self.r.round_rect(d, raio - s, with_alpha(cor, if por_cima { 0.34 } else { 0.24 }));
        } else {
            self.r.round_rect(r, raio, with_alpha(p.fg, if por_cima { 0.13 } else { 0.06 }));
        }
    }

    /// Faixa acima da lista com os filtros ligados (clicar num deles o tira).
    pub(super) fn desenhar_etiquetas(&mut self, faixa: Rect, hits: &mut Vec<(Rect, Hit)>) {
        if faixa.h <= 0.0 {
            return;
        }
        let (s, fg, dim, accent) = (self.s, self.pal.fg, self.pal.dim, self.pal.accent);
        let (h, y) = (28.0 * s, faixa.y + (faixa.h - 28.0 * s) / 2.0);
        let mut fim = faixa.x + faixa.w - 12.0 * s;
        let ligados = self.filtros.clone();
        let nomes: Vec<(String, f32)> = ligados.iter().map(|f| {
            let t = rotulo(f);
            let w = self.r.text_width(&t, 12.0 * s, false) + 62.0 * s;
            (t, w)
        }).collect();
        let limpar_w = self.r.text_width("Limpar", 11.5 * s, false) + 20.0 * s;
        let todas: f32 = nomes.iter().map(|n| n.1 + 6.0 * s).sum::<f32>() + limpar_w;
        if self.deep.is_none() {
            let t = "Procurar nas subpastas";
            let w = self.r.text_width(t, 11.5 * s, true) + 20.0 * s;
            // as etiquetas vêm primeiro: isto também está no painel
            if faixa.x + 12.0 * s + todas < fim - w - 8.0 * s {
                let r = Rect::new(fim - w, y, w, h);
                if self.hover == Some(Hit::FiltroOnde(true)) {
                    self.r.round_rect(r, h / 2.0, with_alpha(accent, 0.16));
                }
                self.r.text(t, r, 11.5 * s, accent, Align::Center, true);
                hits.push((r, Hit::FiltroOnde(true)));
                fim = r.x - 8.0 * s;
            }
        }
        let mut x = faixa.x + 12.0 * s;
        for (i, (f, (nome, w))) in ligados.iter().zip(&nomes).enumerate() {
            let w = *w;
            let (icone, cor) = achar_pronto(f).map_or(visual(f.0), |p| (p.icone, p.cor));
            let resto = if i + 1 < ligados.len() { 40.0 * s } else { 0.0 }; // lugar do "+N"
            if x + w + resto > fim - limpar_w {
                let r = Rect::new(x, y, 34.0 * s, h);
                self.r.text(&format!("+{}", ligados.len() - i), r, 12.0 * s, dim, Align::Center, false);
                x += r.w;
                break;
            }
            let r = Rect::new(x, y, w, h);
            let hit = Hit::FiltroTira(i as u8);
            self.pilula(r, h / 2.0, cor, true, self.hover == Some(hit));
            self.r.icon(icone, Rect::new(r.x + 8.0 * s, r.y, 20.0 * s, h), 11.0 * s, cor);
            self.r.text(nome, Rect::new(r.x + 32.0 * s, r.y, w - 54.0 * s, h), 12.0 * s, fg, Align::Left, false);
            self.r.icon(G_CLOSE, Rect::new(r.x + w - 24.0 * s, r.y, 16.0 * s, h), 7.0 * s, if self.hover == Some(hit) { fg } else { dim });
            hits.push((r, hit));
            x += w + 6.0 * s;
        }
        let r = Rect::new(x, y, limpar_w, h);
        self.r.text("Limpar", r, 11.5 * s, if self.hover == Some(Hit::FiltroLimpa) { fg } else { dim }, Align::Center, false);
        hits.push((r, Hit::FiltroLimpa));
    }

    /// O painel, por cima da lista. `dir`: onde ele termina à direita (a prévia do Windows é
    /// outra janela e ficaria na frente dele).
    pub(super) fn desenhar_painel_filtros(&mut self, dir: f32, topo: f32, hits: &mut Vec<(Rect, Hit)>) -> Option<Rect> {
        if !self.painel_filtros {
            return None;
        }
        // janela baixa: encolhe em vez de cobrir a barra de cima
        let s = self.s * ((self.r.height as f32 - topo - 8.0 * self.s) / (360.0 * self.s)).clamp(0.7, 1.0);
        let (fg, dim, accent, raised, line) = (self.pal.fg, self.pal.dim, self.pal.accent, self.pal.raised, self.pal.line);
        let (pad, vao) = (16.0 * s, 6.0 * s);
        let (w, h) = (396.0 * s, 360.0 * s);
        let y0 = topo.min(self.r.height as f32 - h - 8.0 * s).max(0.0);
        let p = Rect::new((dir - w).max(8.0 * s), y0, w, h);
        self.r.shadow(&Shape { rect: p, top_r: 14.0 * s, bottom_r: 14.0 * s, ear_r: 0.0 }, 20.0 * s, 0.45);
        self.r.round_rect(Rect::new(p.x - 1.0, p.y - 1.0, p.w + 2.0, p.h + 2.0), 14.0 * s, line);
        self.r.round_rect(p, 13.0 * s, raised);
        hits.push((p, Hit::FiltroFundo));
        let (x, iw) = (p.x + pad, w - 2.0 * pad);
        let mut y = p.y + 12.0 * s;
        self.r.icon('\u{E71C}', Rect::new(x - 2.0 * s, y, 20.0 * s, 24.0 * s), 12.0 * s, accent);
        self.r.text("Filtros", Rect::new(x + 24.0 * s, y, 120.0 * s, 24.0 * s), 14.0 * s, fg, Align::Left, true);
        if !self.filtros.is_empty() {
            let r = Rect::new(x + iw - 62.0 * s, y, 62.0 * s, 24.0 * s);
            self.pilula(r, 12.0 * s, accent, false, self.hover == Some(Hit::FiltroLimpa));
            self.r.text("Limpar", r, 11.5 * s, fg, Align::Center, false);
            hits.push((r, Hit::FiltroLimpa));
        }
        y += 32.0 * s;
        // onde: dois botões colados, o ligado preenchido
        let trilho = Rect::new(x, y, iw, 32.0 * s);
        self.r.round_rect(trilho, 9.0 * s, with_alpha(fg, 0.06));
        let lista = self.deep.as_ref().is_some_and(|d| d.label.is_some());
        if lista {
            self.r.text("Filtrando esta lista", trilho, 12.0 * s, dim, Align::Center, false);
        }
        let fundo = self.subpastas || self.deep.is_some();
        for (k, t) in ["Nesta pasta", "Com subpastas"].into_iter().enumerate().filter(|_| !lista) {
            let r = Rect::new(x + 3.0 * s + k as f32 * (iw / 2.0 - 1.5 * s), y + 3.0 * s, iw / 2.0 - 4.5 * s, 26.0 * s);
            let (on, hit) = (fundo == (k == 1), Hit::FiltroOnde(k == 1));
            if on || self.hover == Some(hit) {
                self.r.round_rect(r, 7.0 * s, with_alpha(accent, if on { 0.34 } else { 0.10 }));
            }
            self.r.text(t, r, 12.0 * s, if on { fg } else { dim }, Align::Center, on);
            hits.push((r, hit));
        }
        y += 42.0 * s;
        for (campo, titulo, colunas, alt) in [(Campo::Tipo, "Tipo", 3, 38.0), (Campo::Data, "Modificado", 5, 30.0), (Campo::Tamanho, "Tamanho", 5, 30.0)] {
            self.r.text(titulo, Rect::new(x, y, iw, 18.0 * s), 11.0 * s, dim, Align::Left, true);
            y += 22.0 * s;
            let (cw, ch) = ((iw - vao * (colunas - 1) as f32) / colunas as f32, alt * s);
            let itens: Vec<usize> = (0..PRONTOS.len()).filter(|&i| PRONTOS[i].campo == campo).collect();
            for (n, &i) in itens.iter().enumerate() {
                let (q, hit) = (&PRONTOS[i], Hit::Filtro(i as u8));
                let r = Rect::new(x + (n % colunas) as f32 * (cw + vao), y + (n / colunas) as f32 * (ch + vao), cw, ch);
                let on = self.filtros.iter().any(|f| f.0 == q.campo && f.1 == q.valor);
                self.pilula(r, 9.0 * s, q.cor, on, self.hover == Some(hit));
                if campo == Campo::Tipo {
                    self.r.icon(q.icone, Rect::new(r.x + 8.0 * s, r.y, 22.0 * s, ch), 13.0 * s, q.cor);
                    self.r.text(q.nome, Rect::new(r.x + 34.0 * s, r.y, cw - 36.0 * s, ch), 11.5 * s, fg, Align::Left, false);
                } else {
                    self.r.text(q.nome, r, 11.5 * s, if on { fg } else { with_alpha(fg, 0.85) }, Align::Center, false);
                }
                hits.push((r, hit));
            }
            y += itens.len().div_ceil(colunas) as f32 * (ch + vao) + 6.0 * s;
        }
        self.r.text("Na busca também vale  tipo:pdf   tamanho:>50mb   data:2026", Rect::new(x, y, iw, 18.0 * s), 11.0 * s, dim, Align::Left, false);
        Some(p)
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    const HOJE: (i32, u32, u32) = (2027, 3, 1);

    fn item(nome: &str, size: u64, pasta: bool) -> Entry {
        let ext = nome.rsplit_once('.').map_or("", |x| x.1).to_string();
        Entry { name: nome.into(), path: nome.into(), is_dir: pasta, size, modified: fs::now_ft(), attrs: 0, ext, cloud: Cloud::None }
    }

    #[test]
    fn separa_nome_e_filtros() {
        let f = |c, v: &str| (c, v.to_string());
        assert_eq!(separa("  foto  praia ", HOJE), ("foto  praia".into(), vec![], None));
        assert_eq!(separa("praia Tipo:Imagens,.PDF tamanho:>1,5gb", HOJE), ("praia".into(), vec![f(Campo::Tipo, "imagem"), f(Campo::Tipo, "pdf"), f(Campo::Tamanho, ">1,5gb")], None));
        assert_eq!(separa("data:mês", HOJE), (String::new(), vec![f(Campo::Data, "mes")], None));
        // no meio de digitar não esvazia a lista; o que não existe é avisado
        assert_eq!(separa("tipo: a", HOJE), ("a".into(), vec![], None));
        assert_eq!(separa("data:29/2", HOJE).2, Some("data:29/2".into()), "2027 não é bissexto");
        assert_eq!(separa("data:amanhã", HOJE), (if cfg!(windows) { String::new() } else { "data:amanhã".into() }, vec![], Some("data:amanhã".into())));
        assert_eq!(separa("C:\\x", HOJE), ("C:\\x".into(), vec![], None));
    }

    #[test]
    fn faixas_de_tamanho_e_data() {
        let mb = 1u64 << 20;
        assert_eq!(faixa_bytes(">1mb"), Some((mb + 1, u64::MAX)));
        assert_eq!(faixa_bytes("<1mb"), Some((0, mb - 1)));
        assert_eq!(faixa_bytes("1,5mb..2mb"), Some((mb * 3 / 2, mb * 2)));
        for ruim in ["", ">", "<0", "1xb", "mb", "2mb..1mb", "1.2.3mb"] {
            assert_eq!(faixa_bytes(ruim), None, "{ruim}");
        }
        let d = |a, m, d| fs::days(a, m, d);
        assert_eq!(faixa_dias("ontem", HOJE), Some((d(2027, 2, 28), d(2027, 2, 28))));
        assert_eq!(faixa_dias("2026", HOJE), Some((d(2026, 1, 1), d(2026, 12, 31))));
        assert_eq!(faixa_dias("2/2028", HOJE), Some((d(2028, 2, 1), d(2028, 2, 29))));
        assert_eq!(faixa_dias("25/12", HOJE), Some((d(2027, 12, 25), d(2027, 12, 25))));
        assert_eq!(faixa_dias(">12/2026", HOJE), Some((d(2027, 1, 1), i64::MAX)));
        assert_eq!(faixa_dias("<=12/2026", HOJE), Some((i64::MIN, d(2026, 12, 31))));
        for ruim in ["", "29/2/2027", "0/1/2027", "1/13/2027", "12/", "99999999999", "+1/1"] {
            assert_eq!(faixa_dias(ruim, HOJE), None, "{ruim}");
        }
    }

    #[test]
    fn filtra_os_itens() {
        let t = crate::platform::local_time();
        let hoje = (t.wYear as i32, t.wMonth as u32, t.wDay as u32);
        let casa = |q: &str, e: &Entry| Busca::nova(q, &[], hoje).casa(e);
        let (foto, doc, pasta) = (item("Praia.jpg", 5 << 20, false), item("conta.pdf", 10, false), item("Praia", 0, true));
        assert!(casa("praia tipo:imagem tamanho:>1mb data:hoje", &foto));
        assert!(!casa("praia tipo:imagem", &pasta) && casa("praia tipo:pasta", &pasta));
        assert!(!casa("tamanho:<1mb", &pasta), "pasta não tem tamanho");
        assert!(casa("tipo:imagem,pdf", &doc) && !casa("tipo:imagem", &doc) && !casa("data:ontem", &doc));
        // ligados: tipos se somam, tamanho troca
        let mut l = vec![(Campo::Tamanho, ">1mb".to_string())];
        liga(&mut l, (Campo::Tamanho, "<1mb".into()));
        liga(&mut l, (Campo::Tipo, "pdf".into()));
        assert!(Busca::nova("", &l, hoje).casa(&doc) && l.len() == 2);
        assert!(Busca::nova("tipo:", &[], hoje).vazia());
    }

    #[test]
    fn nomes_das_etiquetas() {
        for (c, v, r) in [(Campo::Tipo, "imagem", "Imagens"), (Campo::Tipo, "rs", "RS"), (Campo::Tamanho, ">50mb", "> 50 MB"), (Campo::Tamanho, "2gb", "a partir de 2 GB"), (Campo::Tamanho, "1mb..2mb", "1 MB a 2 MB"), (Campo::Data, "12/2026", "12/2026"), (Campo::Data, "<2026", "< 2026")] {
            assert_eq!(rotulo(&(c, v.into())), r);
        }
    }
}
