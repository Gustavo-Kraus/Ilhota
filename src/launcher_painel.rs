//! Painel solto ao lado do lançador: com a busca vazia, os apps mais usados e os sugeridos;
//! com texto, a prévia do item selecionado. Dados, leitura em segundo plano e desenho.

use crate::explorer::{self, fs};
use crate::launcher::{Cmd, Item, Kind, State, Usage};
use crate::render::{with_alpha, Align, Color, Fill, Rect, Renderer, Shape};
use crate::ui::{Action, Theme};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

const VAO: f32 = 10.0;
const LARGURA: f32 = 290.0;
/// Quanto a janela cresce de cada lado para o painel caber (px lógicos).
pub const EXTRA: f32 = VAO + LARGURA;
const COLUNAS: usize = 3;
const USADOS: usize = 6;
const SUGERIDOS: usize = 3;
/// Lado do ícone grande (px lógicos).
pub const ICONE: f32 = 72.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lado {
    Esquerda,
    Direita,
}

/// Onde o painel cabe inteiro, com a ilha centrada em `centro` (px) numa tela de `esq` a `dir`.
pub fn lado_livre(centro: i32, esq: i32, dir: i32, s: f32) -> Option<Lado> {
    let alcance = ((crate::settings::PANEL_W / 2.0 + EXTRA) * s).ceil() as i32;
    if centro + alcance <= dir {
        Some(Lado::Direita)
    } else if centro - alcance >= esq {
        Some(Lado::Esquerda)
    } else {
        None
    }
}

pub fn retangulo(isl: Rect, lado: Lado, s: f32) -> Rect {
    let x = match lado {
        Lado::Direita => isl.x + isl.w + VAO * s,
        Lado::Esquerda => isl.x - EXTRA * s,
    };
    Rect::new(x, isl.y, LARGURA * s, isl.h)
}

pub fn forma(isl: &Shape, lado: Lado, s: f32) -> Shape {
    Shape { rect: retangulo(isl.rect, lado, s), top_r: isl.top_r, bottom_r: isl.bottom_r, ear_r: 0.0 }
}

/// O que se lê do disco para a prévia (chega de outra thread).
#[derive(Clone, Debug, Default)]
pub struct Detalhe {
    pub target: String,
    pub onde: String,
    pub fatos: Vec<(String, String)>,
    /// Primeiras linhas do texto ou o que tem na pasta.
    pub linhas: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Painel {
    /// `None`: não cabe na tela, o lançador fica como era.
    pub lado: Option<Lado>,
    /// Pode mostrar o que você mais usa (opções "aprende" e "recentes" ligadas).
    pub aprende: bool,
    pub usados: Vec<Item>,
    pub sugeridos: Vec<Item>,
    /// Setas na lista com a busca vazia: mostra a prévia no lugar dos apps.
    pub ver: bool,
    /// App escolhido pelo teclado (→ entra no painel).
    pub foco: Option<usize>,
    pub detalhe: Detalhe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modo {
    Nada,
    Apps,
    Previa,
}

impl Painel {
    pub fn app(&self, i: usize) -> Option<&Item> {
        self.usados.iter().chain(&self.sugeridos).nth(i)
    }

    /// Mais usados e, depois deles, os abertos por último. `fora`: já aparecem na lista do meio.
    pub fn encher(&mut self, uso: &Usage, fora: &[String], agora: i64) {
        let (usados, sugeridos) = uso.apps(USADOS, SUGERIDOS, fora, agora);
        self.usados = usados.into_iter().map(|(t, u)| Item { kind: Kind::App, title: u.title.clone(), sub: String::new(), target: t.clone() }).collect();
        self.sugeridos = sugeridos.into_iter().map(|(t, u)| Item { kind: Kind::App, title: u.title.clone(), sub: quando(u.last, agora), target: t.clone() }).collect();
    }

}

/// Vizinho do app `i`: grade de `COLUNAS` (usados) em cima da lista (sugeridos). `None`: saiu pela esquerda.
fn vizinho(i: usize, usados: usize, sugeridos: usize, dx: i32, dy: i32) -> Option<usize> {
    let total = usados + sugeridos;
    if i >= total {
        return None;
    }
    if i >= usados {
        return match (dx, dy) {
            (-1, _) => None,
            (_, 1) => Some((i + 1).min(total - 1)),
            (_, -1) if i == usados => Some(if usados == 0 { i } else { (usados - 1) / COLUNAS * COLUNAS }),
            (_, -1) => Some(i - 1),
            _ => Some(i),
        };
    }
    match (dx, dy) {
        (-1, _) if i % COLUNAS == 0 => None,
        (-1, _) => Some(i - 1),
        (1, _) if i % COLUNAS < COLUNAS - 1 && i + 1 < usados => Some(i + 1),
        (_, -1) if i >= COLUNAS => Some(i - COLUNAS),
        (_, 1) if i / COLUNAS < (usados - 1) / COLUNAS => Some((i + COLUNAS).min(usados - 1)),
        (_, 1) if sugeridos > 0 => Some(usados),
        _ => Some(i),
    }
}

impl State {
    pub fn modo(&self) -> Modo {
        let p = &self.painel;
        if p.lado.is_none() || self.answer.is_some() {
            return Modo::Nada;
        }
        if (!self.query.trim().is_empty() || p.ver) && !self.results.is_empty() {
            return Modo::Previa;
        }
        if p.aprende { Modo::Apps } else { Modo::Nada }
    }

    /// O lado do painel, se ele está na tela agora.
    pub fn painel_lado(&self) -> Option<Lado> {
        self.painel.lado.filter(|_| self.modo() != Modo::Nada)
    }

    /// Seta no lançador. `true`: o painel usou; `false`: é da lista ou do cursor do texto.
    pub fn seta(&mut self, dx: i32, dy: i32) -> bool {
        if self.modo() == Modo::Nada {
            return false;
        }
        let p = &mut self.painel;
        if let Some(i) = p.foco {
            p.foco = vizinho(i, p.usados.len(), p.sugeridos.len(), dx, dy);
            return true;
        }
        if dx == 1 && self.query.is_empty() && !p.usados.is_empty() {
            p.ver = false;
            p.foco = Some(0);
            return true;
        }
        p.ver |= dy != 0;
        false
    }

    /// Clique num item da lista: ele passa a valer no lugar do app com foco no painel.
    pub fn escolher(&mut self, i: usize) {
        self.sel = i;
        self.painel.foco = None;
    }

    /// O que Enter e os atalhos pegam: o app com foco no painel ou o item da lista.
    pub fn item_atual(&self) -> Option<&Item> {
        match self.painel.foco.filter(|_| self.modo() == Modo::Apps) {
            Some(i) => self.painel.app(i),
            None => self.results.get(self.sel),
        }
    }
}

// ---------- leitura em segundo plano ----------

fn filetime(unix: i64) -> u64 {
    (unix.max(0) as u64) * 10_000_000 + 116_444_736_000_000_000
}

/// "hoje", "ontem", "esta semana"...
fn quando(unix: i64, agora: i64) -> String {
    match (fs::local_ymd(filetime(unix)), fs::local_ymd(filetime(agora))) {
        (Some(a), Some(b)) => fs::date_group(a, b).to_lowercase(),
        _ => String::new(),
    }
}

/// Chave do ícone grande de um programa.
pub fn chave_icone(target: &str) -> String {
    format!("lnch:g:{target}")
}

/// Chave da miniatura de um arquivo.
pub fn chave_mini(target: &str) -> String {
    format!("lnch:p:{target}")
}

/// Imagem que uma thread carregou para a janela.
#[cfg(windows)]
pub struct Imagem(isize);

#[cfg(windows)]
impl Imagem {
    fn carregar(p: &Path, px: i32, so_cache: bool) -> Option<Imagem> {
        explorer::shell::thumbnail(p, px, so_cache).map(|h| Imagem(h.0 as isize))
    }

    pub fn guardar(self, r: &mut Renderer, chave: &str) {
        r.add_hbitmap(chave, windows::Win32::Graphics::Gdi::HBITMAP(self.0 as _)); // solta o handle
        std::mem::forget(self);
    }
}

#[cfg(windows)]
impl Drop for Imagem {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::DeleteObject(windows::Win32::Graphics::Gdi::HBITMAP(self.0 as _));
        }
    }
}

#[cfg(target_os = "linux")]
pub struct Imagem(tiny_skia::Pixmap);

#[cfg(target_os = "linux")]
impl Imagem {
    fn carregar(p: &Path, px: i32, so_cache: bool) -> Option<Imagem> {
        explorer::miniaturas::carregar(p, px.max(16) as u32, so_cache).map(Imagem)
    }

    pub fn guardar(self, r: &mut Renderer, chave: &str) {
        r.add_pixmap(chave, self.0);
    }
}

pub enum Chegou {
    Detalhe(Detalhe),
    Imagem(String, Imagem),
}

/// Threads que leem detalhes, miniaturas e ícones; a janela recolhe com `chegaram`.
#[derive(Clone, Default)]
pub struct Leitor {
    fila: Arc<Mutex<Vec<Chegou>>>,
    ger: Arc<AtomicU64>,
}

impl Leitor {
    pub fn chegaram(&self) -> Vec<Chegou> {
        std::mem::take(&mut *self.fila.lock().unwrap())
    }

    /// O item mudou ou o lançador fechou: o que ainda não começou desiste.
    pub fn cancelar(&self) -> u64 {
        self.ger.fetch_add(1, Ordering::Relaxed) + 1
    }

    fn thread(&self, corpo: impl FnOnce(&dyn Fn(Chegou)) + Send + 'static, avisa: impl Fn() + Send + 'static) {
        let fila = self.fila.clone();
        let _ = std::thread::Builder::new().name("lancador-previa".into()).spawn(move || {
            #[cfg(windows)]
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
            }
            corpo(&|c| {
                fila.lock().unwrap().push(c);
                avisa();
            });
            #[cfg(windows)]
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        });
    }

    /// Lê um arquivo ou pasta. `seguro`: só os dados, sem mostrar o conteúdo.
    pub fn arquivo(&self, target: String, px: i32, seguro: bool, avisa: impl Fn() + Send + 'static) {
        let vez = self.cancelar();
        let ger = self.ger.clone();
        self.thread(
            move |manda| {
                // digitando rápido, só o último item vale a leitura
                std::thread::sleep(std::time::Duration::from_millis(60));
                let vale = || ger.load(Ordering::Relaxed) == vez;
                if !vale() {
                    return;
                }
                let (d, path, nuvem) = detalhar(&target, seguro);
                let mini = !seguro && d.linhas.is_empty();
                if !vale() {
                    return;
                }
                manda(Chegou::Detalhe(d));
                if mini && vale() {
                    if let Some(i) = Imagem::carregar(&path, px, nuvem).filter(|_| vale()) {
                        manda(Chegou::Imagem(chave_mini(&target), i));
                    }
                }
            },
            avisa,
        );
    }

    /// Ícones grandes dos programas (no Linux vêm do tema, na hora: `launcher_sys::poe_icone`).
    #[cfg(windows)]
    pub fn icones(&self, targets: Vec<String>, px: i32, avisa: impl Fn() + Send + 'static) {
        self.thread(
            move |manda| {
                for t in targets {
                    if let Some(i) = Imagem::carregar(Path::new(&t), px, false) {
                        manda(Chegou::Imagem(chave_icone(&t), i));
                    }
                }
            },
            avisa,
        );
    }
}

/// Dados de um arquivo ou pasta, o caminho de verdade e se ele está só na nuvem.
fn detalhar(target: &str, seguro: bool) -> (Detalhe, PathBuf, bool) {
    let path = PathBuf::from(crate::launcher_sys::resolve(target));
    let mut d = Detalhe { target: target.into(), onde: path.parent().map(|p| p.display().to_string()).unwrap_or_default(), ..Default::default() };
    let Ok(md) = std::fs::metadata(&path) else {
        d.fatos.push(("Situação".into(), "não encontrado".into()));
        return (d, path, true);
    };
    #[cfg(windows)]
    let nuvem = {
        use std::os::windows::fs::MetadataExt;
        md.file_attributes() & (0x1000 | 0x40000 | 0x400000) != 0 // OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS
    };
    #[cfg(not(windows))]
    let nuvem = false;
    let modified = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| filetime(t.as_secs() as i64));
    if md.is_dir() {
        if let Ok(mut v) = fs::list(&path, &[]) {
            v.retain(|e| !e.hidden());
            fs::sort(&mut v, fs::SortKey::Name, false, &|_| String::new());
            d.fatos.push(("Dentro".into(), if v.len() == 1 { "1 item".into() } else { format!("{} itens", v.len()) }));
            if !seguro {
                d.linhas = v.into_iter().take(7).map(|e| e.name).collect();
            }
        }
    } else {
        d.fatos.push(("Tamanho".into(), fs::size_text(md.len())));
        if !seguro && !nuvem {
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let e = fs::Entry { name: path.file_name().unwrap_or_default().to_string_lossy().into(), path: path.clone(), is_dir: false, size: md.len(), modified, attrs: 0, ext, cloud: fs::Cloud::None };
            d.linhas = explorer::text_preview(&e).unwrap_or_default().into_iter().take(14).collect();
        }
    }
    if nuvem {
        d.fatos.push(("Situação".into(), "só na nuvem".into()));
    }
    d.fatos.push(("Modificado".into(), fs::date_text(modified)));
    (d, path, nuvem)
}

/// Uso de um programa, para a prévia dele.
pub fn detalhe_app(target: &str, uso: &Usage, agora: i64) -> Detalhe {
    let fatos = uso.items.get(target).map_or_else(Vec::new, |u| {
        let vezes = if u.count == 1 { "1 vez".to_string() } else { format!("{} vezes", u.count) };
        vec![("Aberto por aqui".into(), vezes), ("Última vez".into(), quando(u.last, agora))]
    });
    Detalhe { target: target.into(), fatos, ..Default::default() }
}

// ---------- desenho ----------

struct Pena {
    s: f32,
    fg: Color,
    dim: Color,
    acc: Color,
    trilho: Color,
    a: f32,
}

#[allow(clippy::too_many_arguments)]
pub fn desenhar(r: &mut Renderer, t: &Theme, accent: Color, bg: Color, isl: &Shape, a: f32, l: &State, hovered: Option<Action>, live: bool) -> Vec<(Rect, Action)> {
    let mut hits = Vec::new();
    let Some(lado) = l.painel_lado() else { return hits };
    let s = r.scale;
    let sh = forma(isl, lado, s);
    r.fill_shape(&sh, &Fill::Solid(with_alpha(bg, a)));
    let p = Pena { s, fg: with_alpha(t.fg, a), dim: with_alpha(t.dim, a), acc: with_alpha(accent, a), trilho: with_alpha(t.track, a), a };
    let c = sh.rect.inflate(-16.0 * s);
    r.push_clip(sh.rect);
    match l.modo() {
        Modo::Apps => apps(r, &p, c, &l.painel, hovered, &mut hits),
        Modo::Previa => previa(r, &p, c, l, hovered, &mut hits),
        Modo::Nada => {}
    }
    r.pop_clip();
    if !live {
        hits.clear();
    }
    hits
}

fn icone_app(r: &mut Renderer, p: &Pena, target: &str, rc: Rect) {
    let chave = chave_icone(target);
    if r.tem_bitmap(&chave) {
        r.draw_image(&chave, rc, p.a);
    } else {
        r.round_rect(rc, rc.w * 0.27, with_alpha(p.trilho, 1.6));
        r.icon('\u{E737}', rc, rc.w * 0.42, p.fg);
    }
}

fn apps(r: &mut Renderer, p: &Pena, c: Rect, pn: &Painel, hovered: Option<Action>, hits: &mut Vec<(Rect, Action)>) {
    let s = p.s;
    let titulo = |r: &mut Renderer, y: f32, t: &str| r.text(t, Rect::new(c.x + 8.0 * s, y, c.w - 16.0 * s, 18.0 * s), 11.0 * s, p.dim, Align::Left, true);
    let fundo = |r: &mut Renderer, rc: Rect, i: usize| {
        let foco = pn.foco == Some(i);
        if foco || hovered == Some(Action::LaunchApp(i as u8)) {
            r.round_rect(rc, 10.0 * s, with_alpha(p.trilho, if foco { 1.8 } else { 1.0 }));
        }
    };
    let mut y = c.y;
    titulo(r, y, "Mais usados");
    y += 24.0 * s;
    if pn.usados.is_empty() {
        r.text_wrap_left("Os programas que você abrir por aqui aparecem neste painel.", Rect::new(c.x + 8.0 * s, y, c.w - 16.0 * s, 60.0 * s), 12.0 * s, p.dim, false);
        return;
    }
    let (cw, ch, ic) = (c.w / COLUNAS as f32, 84.0 * s, 44.0 * s);
    for (i, it) in pn.usados.iter().enumerate() {
        let cel = Rect::new(c.x + (i % COLUNAS) as f32 * cw, y + (i / COLUNAS) as f32 * ch, cw, ch - 4.0 * s);
        let rc = Rect::new(cel.x + 2.0 * s, cel.y, cel.w - 4.0 * s, cel.h);
        fundo(r, rc, i);
        icone_app(r, p, &it.target, Rect::new(cel.x + (cw - ic) / 2.0, cel.y + 8.0 * s, ic, ic));
        r.text(&it.title, Rect::new(rc.x + 2.0 * s, cel.y + 57.0 * s, rc.w - 4.0 * s, 16.0 * s), 11.0 * s, p.fg, Align::Center, false);
        hits.push((rc, Action::LaunchApp(i as u8)));
    }
    if pn.sugeridos.is_empty() {
        return;
    }
    y += pn.usados.len().div_ceil(COLUNAS) as f32 * ch + 8.0 * s;
    titulo(r, y, "Sugeridos");
    y += 22.0 * s;
    for (k, it) in pn.sugeridos.iter().enumerate() {
        let i = pn.usados.len() + k;
        let rc = Rect::new(c.x, y + k as f32 * 36.0 * s, c.w, 34.0 * s);
        fundo(r, rc, i);
        let ic = 24.0 * s;
        icone_app(r, p, &it.target, Rect::new(rc.x + 8.0 * s, rc.y + 5.0 * s, ic, ic));
        let sub_w = (r.text_width(&it.sub, 11.0 * s, false) + 4.0 * s).min(rc.w * 0.42);
        let tx = rc.x + 42.0 * s;
        r.text(&it.title, Rect::new(tx, rc.y, rc.x + rc.w - 14.0 * s - sub_w - tx, rc.h), 13.0 * s, p.fg, Align::Left, false);
        r.text(&it.sub, Rect::new(rc.x + rc.w - 8.0 * s - sub_w, rc.y, sub_w, rc.h), 11.0 * s, p.dim, Align::Right, false);
        hits.push((rc, Action::LaunchApp(i as u8)));
    }
}

/// O que vai na caixa de cima da prévia.
#[derive(Debug, PartialEq)]
enum Corpo {
    Figura,
    Grande(String),
    Texto(String),
}

/// (título, linha de baixo, corpo, ações: texto, tecla e número da `LaunchDo`).
type Resumo = (String, String, Corpo, Vec<(&'static str, &'static str, u8)>);

fn resumo(it: &Item, busca: &str, d: Option<&Detalhe>) -> Resumo {
    let igual = |corpo, acao| (it.title.clone(), it.sub.clone(), corpo, vec![(acao, "Enter", 0)]);
    match &it.kind {
        Kind::App => (it.title.clone(), "Programa".into(), Corpo::Figura, vec![("Abrir", "Enter", 0)]),
        Kind::File | Kind::Folder => {
            let onde = d.map(|d| d.onde.clone()).filter(|o| !o.is_empty()).unwrap_or_else(|| it.sub.clone());
            (it.title.clone(), onde, Corpo::Figura, vec![("Abrir", "Enter", 0), ("Mostrar na pasta", "Ctrl+Enter", 1), ("Favorito", "Ctrl+D", 2)])
        }
        // aviso sem conteúdo ("Nenhum layout ainda"): nada para copiar
        Kind::Answer if it.target.is_empty() => (it.title.clone(), it.sub.clone(), Corpo::Figura, Vec::new()),
        Kind::Answer => {
            let t = it.title.trim_start_matches("= ").to_string();
            let corpo = if t.chars().count() <= 12 { Corpo::Grande(t) } else { Corpo::Texto(t) };
            (busca.trim().to_string(), it.sub.clone(), corpo, vec![("Copiar", "Enter", 0)])
        }
        Kind::Clip => ("Texto copiado".into(), format!("{} caracteres", it.target.chars().count()), Corpo::Texto(it.target.chars().take(600).collect()), vec![("Copiar de novo", "Enter", 0)]),
        Kind::Web => (it.title.clone(), "Abre no navegador".into(), Corpo::Figura, vec![("Pesquisar", "Enter", 0)]),
        Kind::Site => igual(Corpo::Figura, "Abrir"),
        Kind::Command(Cmd::Timer(m)) if *m > 0 => igual(Corpo::Grande(format!("{m:02}:00")), "Começar"),
        Kind::Command(_) => igual(Corpo::Figura, "Executar"),
    }
}

fn previa(r: &mut Renderer, p: &Pena, c: Rect, l: &State, hovered: Option<Action>, hits: &mut Vec<(Rect, Action)>) {
    let s = p.s;
    let Some(it) = l.results.get(l.sel) else { return };
    let d = Some(&l.painel.detalhe).filter(|d| !d.target.is_empty() && d.target == it.target);
    let (titulo, onde, corpo, acoes) = resumo(it, &l.query, d);
    let caixa = Rect::new(c.x, c.y, c.w, 188.0 * s);
    r.round_rect(caixa, 14.0 * s, with_alpha(p.trilho, 0.75));
    let dentro = caixa.inflate(-14.0 * s);
    match corpo {
        Corpo::Grande(t) => r.text(&t, dentro, 34.0 * s, p.fg, Align::Center, true),
        Corpo::Texto(t) => r.text_wrap_left(&t, dentro, 13.0 * s, p.fg, false),
        Corpo::Figura => {
            let linhas = d.map_or(&[][..], |d| &d.linhas[..]);
            let mini = chave_mini(&it.target);
            let lado = ICONE * s;
            let meio = Rect::new(caixa.x + (caixa.w - lado) / 2.0, caixa.y + (caixa.h - lado) / 2.0, lado, lado);
            if !linhas.is_empty() {
                let pasta = it.kind == Kind::Folder;
                let (lh, tam) = if pasta { (22.0 * s, 12.0 * s) } else { (14.0 * s, 10.5 * s) };
                for (i, t) in linhas.iter().enumerate() {
                    let rc = Rect::new(dentro.x, dentro.y + i as f32 * lh, dentro.w, lh);
                    if rc.y + rc.h > dentro.y + dentro.h + s {
                        break;
                    }
                    if pasta {
                        r.text(t, rc, tam, p.fg, Align::Left, false);
                    } else {
                        r.text_mono(t, rc, tam, p.fg, Align::Left);
                    }
                }
            } else if it.kind == Kind::App {
                icone_app(r, p, &it.target, meio);
            } else if !it.target.is_empty() && r.tem_bitmap(&mini) {
                r.draw_image(&mini, caixa.inflate(-10.0 * s), p.a);
            } else {
                r.icon(crate::ui::launcher_glyph(&it.kind), meio, 40.0 * s, p.fg);
            }
        }
    }
    let mut y = caixa.y + caixa.h + 12.0 * s;
    r.text(&titulo, Rect::new(c.x + 2.0 * s, y, c.w - 4.0 * s, 20.0 * s), 15.0 * s, p.fg, Align::Left, true);
    y += 21.0 * s;
    r.text(&onde, Rect::new(c.x + 2.0 * s, y, c.w - 4.0 * s, 16.0 * s), 11.0 * s, p.dim, Align::Left, false);
    y += 26.0 * s;
    for (k, v) in d.map_or(&[][..], |d| &d.fatos[..]) {
        let rc = Rect::new(c.x + 2.0 * s, y, c.w - 4.0 * s, 16.0 * s);
        r.text(k, rc, 11.0 * s, p.dim, Align::Left, false);
        r.text(v, rc, 11.0 * s, p.fg, Align::Right, false);
        y += 20.0 * s;
    }
    let ah = 30.0 * s;
    let topo = c.y + c.h - acoes.len() as f32 * ah;
    for (i, (texto, tecla, n)) in acoes.into_iter().enumerate() {
        let rc = Rect::new(c.x, topo + i as f32 * ah, c.w, 28.0 * s);
        let act = Action::LaunchDo(n);
        let (tinta, fraca) = if i == 0 {
            r.round_rect(rc, 8.0 * s, p.acc);
            ([0.0, 0.0, 0.0, p.a], [0.0, 0.0, 0.0, p.a * 0.75])
        } else {
            if hovered == Some(act) {
                r.round_rect(rc, 8.0 * s, p.trilho);
            }
            (p.fg, p.dim)
        };
        let t = Rect::new(rc.x + 10.0 * s, rc.y, rc.w - 20.0 * s, rc.h);
        r.text(texto, t, 12.0 * s, tinta, Align::Left, i == 0);
        r.text(tecla, t, 10.5 * s, fraca, Align::Right, false);
        hits.push((rc, act));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::Use;

    #[test]
    fn cabe_de_que_lado() {
        use Lado::*;
        // 1920 a 100% e a 150%: cabe à direita com a ilha no meio
        assert_eq!(lado_livre(960, 0, 1920, 1.0), Some(Direita));
        assert_eq!(lado_livre(960, 0, 1920, 1.5), Some(Direita));
        // ilha encostada na direita: vai para a esquerda
        assert_eq!(lado_livre(1600, 0, 1920, 1.0), Some(Esquerda));
        // 1920 a 175%: não cabe de nenhum lado
        assert_eq!(lado_livre(960, 0, 1920, 1.75), None);
        // monitor que não começa no zero
        assert_eq!(lado_livre(-960, -1920, 0, 1.0), Some(Direita));
        let isl = Rect::new(400.0, 8.0, 640.0, 470.0);
        assert_eq!(retangulo(isl, Direita, 1.0), Rect::new(1050.0, 8.0, 290.0, 470.0));
        assert_eq!(retangulo(isl, Esquerda, 1.0), Rect::new(100.0, 8.0, 290.0, 470.0));
    }

    #[test]
    fn usados_e_sugeridos() {
        let agora = 1_800_000_000;
        let mut uso = Usage::default();
        for i in 0..12u32 {
            uso.items.insert(format!("a{i}"), Use { title: format!("App {i}"), kind: 0, count: 20 - i, last: agora - 100 * (12 - i as i64) });
        }
        uso.items.insert("doc".into(), Use { title: "doc.pdf".into(), kind: 1, count: 30, last: agora });
        let mut p = Painel::default();
        p.encher(&uso, &["a11".into()], agora);
        let nomes = |v: &[Item]| v.iter().map(|i| i.target.clone()).collect::<Vec<_>>();
        assert_eq!(nomes(&p.usados), ["a0", "a1", "a2", "a3", "a4", "a5"]); // só programas
        assert_eq!(nomes(&p.sugeridos), ["a10", "a9", "a8"]); // os mais recentes, sem o que já está no meio
        assert_eq!(p.app(6).unwrap().target, "a10");
        assert!(p.app(9).is_none());
    }

    #[test]
    fn setas_no_painel() {
        // 0 1 2 / 3 4 / sugeridos 5 6
        let v = |i, dx, dy| vizinho(i, 5, 2, dx, dy);
        assert_eq!(v(0, -1, 0), None);
        assert_eq!(v(0, 1, 0), Some(1));
        assert_eq!(v(2, 1, 0), Some(2));
        assert_eq!(v(2, 0, 1), Some(4));
        assert_eq!(v(4, 1, 0), Some(4));
        assert_eq!(v(4, 0, 1), Some(5));
        assert_eq!(v(5, 0, -1), Some(3));
        assert_eq!(v(6, 0, 1), Some(6));
        assert_eq!(v(6, -1, 0), None);
        assert_eq!(vizinho(1, 2, 0, 0, 1), Some(1));
    }

    #[test]
    fn modo_e_item_atual() {
        let app = |t: &str| Item { kind: Kind::App, title: t.into(), sub: String::new(), target: t.into() };
        let mut l = State { results: vec![app("lista")], ..Default::default() };
        assert_eq!(l.modo(), Modo::Nada); // não cabe
        l.painel = Painel { lado: Some(Lado::Direita), aprende: true, usados: vec![app("usado")], ..Default::default() };
        assert_eq!(l.modo(), Modo::Apps);
        assert_eq!(l.item_atual().unwrap().target, "lista");
        assert!(!l.seta(-1, 0));
        assert!(l.seta(1, 0)); // → entra no painel, ← volta
        assert_eq!(l.item_atual().unwrap().target, "usado");
        assert!(l.seta(-1, 0));
        assert_eq!(l.item_atual().unwrap().target, "lista");
        assert!(!l.seta(0, 1)); // ↓ é da lista e mostra a prévia dela
        assert_eq!(l.modo(), Modo::Previa);
        assert!(l.seta(1, 0)); // → volta aos apps
        assert_eq!(l.modo(), Modo::Apps);
        l.escolher(0);
        assert_eq!(l.item_atual().unwrap().target, "lista"); // clique na lista vence o foco
        l.painel.foco = Some(0);
        l.query = "li".into();
        assert_eq!(l.modo(), Modo::Previa);
        assert_eq!(l.item_atual().unwrap().target, "lista"); // o foco antigo não vale na busca
        l.query.clear();
        l.painel.aprende = false;
        assert_eq!(l.modo(), Modo::Nada);
    }

    /// Lê de verdade o ícone de um programa da Loja/menu Iniciar e a miniatura de uma imagem.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn leitura_ao_vivo() {
        let leitor = Leitor::default();
        let (tx, rx) = std::sync::mpsc::channel();
        let app = r"shell:AppsFolder\Microsoft.Windows.Explorer".to_string();
        let img = concat!(env!("CARGO_MANIFEST_DIR"), r"\docs\imagens\lancador.png").to_string();
        let t = tx.clone();
        leitor.icones(vec![app.clone()], 72, move || t.send(()).unwrap());
        leitor.arquivo(img.clone(), 258, false, move || tx.send(()).unwrap());
        for _ in 0..3 {
            rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        }
        let mut chaves: Vec<String> = leitor.chegaram().into_iter().map(|c| match c {
            Chegou::Detalhe(d) => format!("detalhe {}", d.fatos.len()),
            Chegou::Imagem(k, _) => k,
        }).collect();
        chaves.sort();
        assert_eq!(chaves, ["detalhe 2".to_string(), chave_icone(&app), chave_mini(&img)]);
    }

    #[test]
    fn detalhes_do_disco() {
        let dir = std::env::temp_dir().join(format!("ilhota-previa-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("nota.txt"), "um\ndois").unwrap();
        let (d, _, _) = detalhar(&dir.join("nota.txt").display().to_string(), false);
        assert_eq!(d.linhas, ["um", "dois"]);
        assert_eq!(d.fatos[0], ("Tamanho".to_string(), "7 bytes".to_string()));
        let (d, _, _) = detalhar(&dir.display().to_string(), false);
        assert_eq!(d.linhas, ["nota.txt"]);
        // modo seguro: os dados sim, o conteúdo não
        assert!(detalhar(&dir.join("nota.txt").display().to_string(), true).0.linhas.is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(detalhar(&dir.display().to_string(), false).0.fatos[0].1, "não encontrado");
    }
}
