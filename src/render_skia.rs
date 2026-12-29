//! Renderer do Linux: tiny-skia (desenho), cosmic-text (texto, com as fontes do
//! sistema) e os ícones SVG de `icones.rs`, pintados na cor pedida.
//! Mesma interface do `render_d2d.rs`: `ui.rs` desenha nos dois igual.

use super::{Align, Color, Fill, Rect, Shape, SPARK, SPARK_RAYS};
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use tiny_skia::{FillRule, GradientStop, Mask, Paint, Path, PathBuilder, Pattern, Pixmap, Point, RadialGradient, Shader, SpreadMode, Transform};

const K: f32 = 0.552_284_8; // quarto de círculo com cúbica

struct Art {
    id: u64,
    px: Pixmap,
    color: Option<Color>,
}

const TETO_LAYOUTS: usize = 150;
/// Bem mais que uma tela cheia de texto usa.
const TETO_GLIFOS: usize = 6000;

pub struct Renderer {
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pix: Pixmap,
    clips: Vec<Rect>,
    /// Máscara do recorte atual; só é montada quando uma forma cruza a borda dele.
    mask: Option<Mask>,
    mask_ok: bool,
    /// Rotação em vigor (`push_rotacao`).
    rot: Transform,
    fonts: Rc<RefCell<Fontes>>,
    family: Option<String>,
    /// Texto já diagramado: (texto, tamanho*10, estilo, largura de quebra) → buffer.
    /// Textos montados e o quadro em que cada um apareceu por último.
    layouts: HashMap<Chave, (Buffer, u32)>,
    quadro: u32,
    /// Passando disto, os que saíram da tela são soltos (cada um pesa de 4 a 18 KB).
    teto: usize,
    art: Option<Art>,
    /// Capa que já falhou ao decodificar: não tenta de novo a cada quadro.
    falhou: Option<u64>,
    images: HashMap<String, Pixmap>,
    markers: std::collections::HashSet<String>,
    icons: Icons,
    /// Ícones já tingidos: (glifo, tamanho, cor em bits) → pixmap.
    tintados: HashMap<(char, u32, [u32; 4]), Pixmap>,
    /// A última sombra, pronta: era quase todo o custo de um quadro da ilha parada.
    sombra: Option<([u32; 11], i32, i32, Pixmap)>,
}

/// (texto, tamanho*10, estilo, largura de quebra)
type Chave = (String, u32, u8, u32);
const NORMAL: u8 = 0;
const NEGRITO: u8 = 1;
const FIXA: u8 = 2;

/// Fontes do sistema e glifos prontos: um conjunto por thread, dividido entre as janelas.
struct Fontes {
    sis: FontSystem,
    glifos: SwashCache,
}

thread_local! {
    static FONTES: RefCell<std::rc::Weak<RefCell<Fontes>>> = const { RefCell::new(std::rc::Weak::new()) };
}

fn fontes() -> Rc<RefCell<Fontes>> {
    FONTES.with(|f| {
        if let Some(v) = f.borrow().upgrade() {
            return v;
        }
        let mut sis = FontSystem::new();
        // a de largura fixa que o sistema indica costuma ser uma Courier fininha: prefere as boas
        let tem = |n: &&str| sis.db().faces().any(|f| f.families.iter().any(|(x, _)| x == n));
        if let Some(n) = ["Hack", "Noto Sans Mono", "DejaVu Sans Mono", "Liberation Mono"].into_iter().find(tem) {
            sis.db_mut().set_monospace_family(n);
        }
        let v = Rc::new(RefCell::new(Fontes { sis, glifos: SwashCache::new() }));
        *f.borrow_mut() = Rc::downgrade(&v);
        v
    })
}

fn cruza(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    Rect::new(x, y, ((a.x + a.w).min(b.x + b.w) - x).max(0.0), ((a.y + a.h).min(b.y + b.h) - y).max(0.0))
}

/// Altura e inclinação da curva `pts` em `x`; `i` guarda o trecho atual e só avança.
fn no_x(pts: &[(f32, f32)], i: &mut usize, x: f32) -> (f32, f32) {
    while *i + 2 < pts.len() && pts[*i + 1].0 < x {
        *i += 1;
    }
    let (a, b) = (pts[*i], pts[(*i + 1).min(pts.len() - 1)]);
    let m = if b.0 > a.0 { (b.1 - a.1) / (b.0 - a.0) } else { 0.0 };
    (a.1 + (x.clamp(a.0, b.0.max(a.0)) - a.0) * m, m)
}

/// Põe a cor `c`, com cobertura `k` (0..1), sobre um pixel RGBA pré-multiplicado.
fn mistura(p: &mut [u8], c: Color, k: f32) {
    let a = c[3] * k.min(1.0);
    for (d, s) in p.iter_mut().zip([c[0], c[1], c[2], 1.0]) {
        *d = (s * a * 255.0 + *d as f32 * (1.0 - a)).round() as u8;
    }
}

/// Como uma forma fica em relação ao recorte.
#[derive(PartialEq)]
enum Corte {
    Fora,
    Dentro,
    Borda,
}

fn col(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba(c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0), c[3].clamp(0.0, 1.0)).unwrap_or(tiny_skia::Color::TRANSPARENT)
}

fn solid(c: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(col(c));
    p.anti_alias = true;
    p
}

/// Canto arredondado de A até B cujo "vértice" (encontro das tangentes) é V.
fn corner(pb: &mut PathBuilder, a: (f32, f32), b: (f32, f32), v: (f32, f32)) {
    let c1 = (a.0 + (v.0 - a.0) * K, a.1 + (v.1 - a.1) * K);
    let c2 = (b.0 + (v.0 - b.0) * K, b.1 + (v.1 - b.1) * K);
    pb.cubic_to(c1.0, c1.1, c2.0, c2.1, b.0, b.1);
}

fn round_rect_path(r: Rect, rad: f32) -> Option<Path> {
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let rad = rad.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
    if rad <= 0.01 {
        return Some(PathBuilder::from_rect(tiny_skia::Rect::from_xywh(r.x, r.y, r.w, r.h)?));
    }
    let (l, t, rt, b) = (r.x, r.y, r.x + r.w, r.y + r.h);
    let mut pb = PathBuilder::new();
    pb.move_to(l + rad, t);
    pb.line_to(rt - rad, t);
    corner(&mut pb, (rt - rad, t), (rt, t + rad), (rt, t));
    pb.line_to(rt, b - rad);
    corner(&mut pb, (rt, b - rad), (rt - rad, b), (rt, b));
    pb.line_to(l + rad, b);
    corner(&mut pb, (l + rad, b), (l, b - rad), (l, b));
    pb.line_to(l, t + rad);
    corner(&mut pb, (l, t + rad), (l + rad, t), (l, t));
    pb.close();
    pb.finish()
}

fn shape_path(sh: &Shape) -> Option<Path> {
    let r = sh.rect;
    if r.w <= 0.0 || r.h <= 0.0 {
        return None;
    }
    let (l, t, rt, b) = (r.x, r.y, r.x + r.w, r.y + r.h);
    let half = (r.w / 2.0).min(r.h / 2.0);
    let tr = sh.top_r.min(half).max(0.0);
    let br = sh.bottom_r.min(half).max(0.0);
    let er = sh.ear_r.min(r.h / 2.0).max(0.0);
    let mut pb = PathBuilder::new();
    if er > 0.0 {
        // topo mais largo, descendo em curva côncava até as laterais
        pb.move_to(l - er, t);
        pb.line_to(rt + er, t);
        corner(&mut pb, (rt + er, t), (rt, t + er), (rt, t));
    } else {
        pb.move_to(l + tr, t);
        pb.line_to(rt - tr, t);
        if tr > 0.0 {
            corner(&mut pb, (rt - tr, t), (rt, t + tr), (rt, t));
        }
    }
    pb.line_to(rt, b - br);
    if br > 0.0 {
        corner(&mut pb, (rt, b - br), (rt - br, b), (rt, b));
    }
    pb.line_to(l + br, b);
    if br > 0.0 {
        corner(&mut pb, (l + br, b), (l, b - br), (l, b));
    }
    if er > 0.0 {
        pb.line_to(l, t + er);
        corner(&mut pb, (l, t + er), (l - er, t), (l, t));
    } else {
        pb.line_to(l, t + tr);
        if tr > 0.0 {
            corner(&mut pb, (l, t + tr), (l + tr, t), (l, t));
        }
    }
    pb.close();
    pb.finish()
}

impl Renderer {
    pub fn new(width: i32, height: i32, scale: f32, font: &str) -> Result<Self, String> {
        let pix = Pixmap::new(width.max(1) as u32, height.max(1) as u32).ok_or("tamanho inválido")?;
        let mut r = Renderer {
            width,
            height,
            scale,
            pix,
            sombra: None,
            clips: Vec::new(),
            mask: None,
            mask_ok: false,
            rot: Transform::identity(),
            fonts: fontes(),
            family: None,
            layouts: HashMap::new(),
            quadro: 0,
            teto: TETO_LAYOUTS,
            art: None,
            falhou: None,
            images: HashMap::new(),
            markers: Default::default(),
            icons: Icons::default(),
            tintados: HashMap::new(),
        };
        r.set_font(font);
        Ok(r)
    }

    /// Fonte pedida, se existir; senão a sans-serif do sistema (Noto Sans no KDE).
    pub fn set_font(&mut self, font: &str) {
        // a pedida; senão a do Plasma (Noto Sans) e outras comuns; nunca a monoespaçada
        let fontes = self.fonts.borrow();
        let db = fontes.sis.db();
        // fonte variável (um arquivo só) não tem negrito de verdade aqui: prefere quem tem
        let is = |f: &cosmic_text::fontdb::FaceInfo, name: &str| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
        let name_of = |name: &str| db.faces().find(|f| is(f, name)).and_then(|f| f.families.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(n, _)| n.clone()));
        let has_bold = |name: &str| db.faces().any(|f| is(f, name) && f.weight.0 == 700);
        let list = [font, "Noto Sans", "Inter", "Cantarell", "DejaVu Sans", "Liberation Sans", "Arial", "Ubuntu"];
        self.family = list.iter().find(|n| has_bold(n)).or_else(|| list.iter().find(|n| name_of(n).is_some())).and_then(|n| name_of(n));
        drop(fontes);
        self.layouts.clear();
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
    }

    pub fn resize(&mut self, width: i32, height: i32) -> Result<(), String> {
        if width == self.width && height == self.height {
            return Ok(());
        }
        self.pix = Pixmap::new(width.max(1) as u32, height.max(1) as u32).ok_or("tamanho inválido")?;
        self.width = width;
        self.height = height;
        self.clips.clear();
        self.mask = None;
        self.mask_ok = false;
        self.rot = Transform::identity();
        Ok(())
    }

    /// Só as medidas: os pixels vêm emprestados da janela (`troca_tela`).
    pub fn mede(&mut self, w: i32, h: i32) -> (i32, i32) {
        // do jeito que a janela arredonda: tamanho lógico inteiro vezes a escala
        let px = |v: i32| ((v as f32 / self.scale).ceil() * self.scale).round() as i32;
        (self.width, self.height) = (px(w), px(h));
        (self.width, self.height)
    }

    /// Troca os pixels com `o` (os caches de texto e imagem ficam onde estão).
    pub fn troca_tela(&mut self, o: &mut Renderer) {
        std::mem::swap(&mut self.pix, &mut o.pix);
        self.mask_ok = false;
    }

    pub fn begin(&mut self) {
        self.solta_layouts();
        self.pix.fill(tiny_skia::Color::TRANSPARENT);
        self.clips.clear();
        self.mask = self.mask.take().filter(|m| (m.width(), m.height()) == (self.pix.width(), self.pix.height()));
        self.mask_ok = false;
        self.rot = Transform::identity();
    }

    /// Quadro novo: com o cache cheio, fica só o que apareceu nos últimos quadros. O teto
    /// acompanha o que a janela usa, para uma tela cheia de texto não refazer isto sempre.
    fn solta_layouts(&mut self) {
        self.quadro = self.quadro.wrapping_add(1);
        if self.layouts.len() > self.teto {
            let q = self.quadro;
            self.layouts.retain(|_, l| q.wrapping_sub(l.1) <= 30);
            self.teto = (self.layouts.len() * 2).max(TETO_LAYOUTS);
        }
        // a cosmic-text guarda cada letra em cada tamanho e fração de pixel, sem limite
        let glifos = &mut self.fonts.borrow_mut().glifos.image_cache;
        if glifos.len() > TETO_GLIFOS {
            *glifos = Default::default();
        }
    }

    /// Cópia dos pixels de `a`, para repor depois com `repoe`.
    pub fn recorte(&self, a: Rect) -> Option<(i32, i32, Pixmap)> {
        let (x, y) = (a.x.max(0.0) as i32, a.y.max(0.0) as i32);
        let (w, h) = (((a.x + a.w).ceil() as i32).min(self.width) - x, ((a.y + a.h).ceil() as i32).min(self.height) - y);
        Some((x, y, self.pix.clone_rect(tiny_skia::IntRect::from_xywh(x, y, u32::try_from(w).ok()?, u32::try_from(h).ok()?)?)?))
    }

    pub fn repoe(&mut self, (x, y, p): &(i32, i32, Pixmap)) {
        let paint = tiny_skia::PixmapPaint { blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
        self.pix.draw_pixmap(*x, *y, p.as_ref(), &paint, Transform::identity(), None);
    }

    /// Pixels em BGRA pré-multiplicado (o formato ARGB8888 do Wayland).
    pub fn copy_bgra(&self, out: &mut [u8]) {
        copia_bgra(self.pix.data(), out);
    }

    /// Como `copy_bgra`, mas só estas linhas têm desenho; as outras saem transparentes.
    pub fn copy_bgra_linhas(&self, out: &mut [u8], linhas: Option<(usize, usize)>) {
        let Some((y0, y1)) = linhas else { return self.copy_bgra(out) };
        let passo = self.pix.width() as usize * 4;
        out[..y0 * passo].fill(0);
        out[y1 * passo..].fill(0);
        copia_bgra(&self.pix.data()[y0 * passo..y1 * passo], &mut out[y0 * passo..y1 * passo]);
    }

    /// Apaga o que passa dos cantos redondos (janela sem barra do sistema).
    pub fn arredonda_cantos(&mut self, raio: f32) {
        let (w, h, n) = (self.pix.width() as usize, self.pix.height() as usize, raio.ceil() as usize);
        if w < 2 * n || h < 2 * n {
            return;
        }
        let data = self.pix.data_mut();
        for y in 0..n {
            for x in 0..n {
                let d = (raio - x as f32 - 0.5).hypot(raio - y as f32 - 0.5);
                let k = (raio - d + 0.5).clamp(0.0, 1.0);
                if k >= 1.0 {
                    continue;
                }
                for (px, py) in [(x, y), (w - 1 - x, y), (x, h - 1 - y), (w - 1 - x, h - 1 - y)] {
                    let i = (py * w + px) * 4;
                    for c in &mut data[i..i + 4] {
                        *c = (*c as f32 * k) as u8;
                    }
                }
            }
        }
    }

    /// O quadro inteiro mais transparente.
    pub fn opacidade(&mut self, k: f32) {
        if k < 1.0 {
            let k = (k.max(0.0) * 256.0) as u32;
            self.pix.data_mut().iter_mut().for_each(|c| *c = ((*c as u32 * k) >> 8) as u8);
        }
    }

    pub fn end_pixels(&mut self) -> Option<Vec<u8>> {
        let mut v = vec![0u8; self.pix.data().len()];
        self.copy_bgra(&mut v);
        Some(v)
    }

    pub fn save_png(&mut self, path: &str) -> Result<(), String> {
        self.pix.save_png(path).map_err(|e| e.to_string())
    }

    // ---------- recorte ----------

    fn clip_rect(&self) -> Option<Rect> {
        self.clips.iter().copied().reduce(cruza)
    }

    pub fn push_clip(&mut self, r: Rect) {
        self.clips.push(r);
        self.mask_ok = false;
    }

    pub fn pop_clip(&mut self) {
        self.clips.pop();
        self.mask_ok = false;
    }

    /// Prepara o recorte para uma forma que ocupa `b`. Só a que cruza a borda paga a
    /// máscara (um byte por pixel da janela); a de fora nem é desenhada.
    fn corte(&mut self, b: Option<tiny_skia::Rect>) -> Corte {
        let Some(c) = self.clip_rect() else { return Corte::Dentro };
        if let Some(b) = b {
            // 1 px de folga: a borda suavizada passa um pouco dos limites da forma
            if b.right() + 1.0 < c.x || b.left() - 1.0 > c.x + c.w || b.bottom() + 1.0 < c.y || b.top() - 1.0 > c.y + c.h || c.w <= 0.0 || c.h <= 0.0 {
                return Corte::Fora;
            }
            if b.left() - 1.0 >= c.x && b.top() - 1.0 >= c.y && b.right() + 1.0 <= c.x + c.w && b.bottom() + 1.0 <= c.y + c.h {
                return Corte::Dentro;
            }
        }
        if !self.mask_ok {
            let (w, h) = (self.pix.width(), self.pix.height());
            let mut m = self.mask.take().or_else(|| Mask::new(w, h));
            if let Some(m) = m.as_mut() {
                m.clear();
                // direto nos bytes: retângulo alinhado não precisa do preenchedor de formas
                let (x0, x1) = ((c.x.round().max(0.0) as usize).min(w as usize), ((c.x + c.w).round().max(0.0) as usize).min(w as usize));
                let (y0, y1) = ((c.y.round().max(0.0) as usize).min(h as usize), ((c.y + c.h).round().max(0.0) as usize).min(h as usize));
                let data = m.data_mut();
                for y in y0..y1 {
                    data[y * w as usize + x0..y * w as usize + x1.max(x0)].fill(255);
                }
            }
            self.mask = m;
            self.mask_ok = true;
        }
        Corte::Borda
    }

    fn pinta(&mut self, path: &Path, paint: &Paint) {
        let b = path.bounds().transform(self.rot);
        // o preenchimento não passa dos pixels que os limites tocam: o cartão que ocupa a área
        // inteira do recorte fica sem a máscara, que custa dez vezes mais
        let cabe = match (self.clip_rect(), b) {
            (Some(c), Some(b)) => b.left().floor() >= c.x.round() && b.top().floor() >= c.y.round() && b.right().ceil() <= (c.x + c.w).round() && b.bottom().ceil() <= (c.y + c.h).round(),
            _ => false,
        };
        let corte = if cabe { Corte::Dentro } else { self.corte(b) };
        if corte != Corte::Fora {
            let m = if corte == Corte::Borda { self.mask.as_ref() } else { None };
            self.pix.fill_path(path, paint, FillRule::Winding, self.rot, m);
        }
    }

    fn carimba(&mut self, img: &Pixmap, x: i32, y: i32, paint: &tiny_skia::PixmapPaint, tr: Transform) {
        let tr = tr.post_concat(self.rot);
        let b = tiny_skia::Rect::from_xywh(x as f32, y as f32, img.width() as f32, img.height() as f32).and_then(|r| r.transform(tr));
        let corte = self.corte(b);
        if corte != Corte::Fora {
            let m = if corte == Corte::Borda { self.mask.as_ref() } else { None };
            self.pix.draw_pixmap(x, y, img.as_ref(), paint, tr, m);
        }
    }

    /// Fundo opaco (janela comum).
    pub fn fill(&mut self, c: Color) {
        self.pix.fill(col(c));
    }

    /// Gira o que for pintado de `angulo` rad (horário) em torno de `centro`, até `pop_rotacao`.
    pub fn push_rotacao(&mut self, centro: (f32, f32), angulo: f32) {
        if angulo != 0.0 {
            self.rot = Transform::from_rotate_at(angulo.to_degrees(), centro.0, centro.1);
        }
    }

    pub fn pop_rotacao(&mut self) {
        self.rot = Transform::identity();
    }

    // ---------- formas ----------

    pub fn fill_shape(&mut self, sh: &Shape, fill: &Fill) {
        let Some(path) = shape_path(sh) else { return };
        match fill {
            Fill::Solid(c) => self.pinta(&path, &solid(*c)),
            Fill::Radial { cx, cy, rx, ry, inner, outer } => {
                let stops = vec![GradientStop::new(0.0, col(*inner)), GradientStop::new(1.0, col(*outer))];
                let tr = Transform::from_translate(*cx, *cy).pre_scale(1.0, ry / rx.max(0.01));
                if let Some(shader) = RadialGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, 0.0), rx.max(0.01), stops, SpreadMode::Pad, tr) {
                    let p = Paint { shader, anti_alias: true, ..Default::default() };
                    self.pinta(&path, &p);
                }
            }
        }
    }

    pub fn fill_poly(&mut self, pts: &[(f32, f32)], c: Color) {
        if pts.len() < 3 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            pb.line_to(p.0, p.1);
        }
        pb.close();
        if let Some(path) = pb.finish() {
            self.pinta(&path, &solid(c));
        }
    }

    /// Traço com pontas redondas ao longo da curva (a, controle c, b).
    pub fn stroke_curve(&mut self, a: (f32, f32), c: (f32, f32), b: (f32, f32), width: f32, colr: Color) {
        let mut pb = PathBuilder::new();
        pb.move_to(a.0, a.1);
        pb.quad_to(c.0, c.1, b.0, b.1);
        let Some(path) = pb.finish() else { return };
        let stroke = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
        self.risca(&path, &solid(colr), &stroke);
    }

    fn risca(&mut self, path: &Path, paint: &Paint, stroke: &tiny_skia::Stroke) {
        let b = path.bounds().outset(stroke.width, stroke.width).and_then(|b| b.transform(self.rot));
        let corte = self.corte(b);
        if corte != Corte::Fora {
            let m = if corte == Corte::Borda { self.mask.as_ref() } else { None };
            self.pix.stroke_path(path, paint, stroke, self.rot, m);
        }
    }

    /// Linha por vários pontos, com pontas e juntas redondas; `traco`: 0 contínuo,
    /// 1 tracejado, 2 pontilhado. Onde ela se cruza, o alfa não soma.
    pub fn stroke_poly(&mut self, pts: &[(f32, f32)], fechado: bool, largura: f32, cor: Color, traco: u8) {
        if pts.len() < 2 {
            // um toque da caneta ainda marca um ponto
            if let Some(&(x, y)) = pts.first() {
                self.circle(x, y, largura / 2.0, cor);
            }
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            pb.line_to(p.0, p.1);
        }
        if fechado {
            pb.close();
        }
        let Some(path) = pb.finish() else { return };
        let dash = match traco {
            1 => tiny_skia::StrokeDash::new(vec![largura * 3.0, largura * 2.5], 0.0),
            2 => tiny_skia::StrokeDash::new(vec![0.01, largura * 2.0], 0.0),
            _ => None,
        };
        let stroke = tiny_skia::Stroke { width: largura, line_cap: tiny_skia::LineCap::Round, line_join: tiny_skia::LineJoin::Round, dash, ..Default::default() };
        self.risca(&path, &solid(cor), &stroke);
    }

    /// Colunas da tela que a curva `pts` (x crescente) cruza, dentro do recorte: (x0, x1, y0, y1).
    fn janela_da_curva(&self, pts: &[(f32, f32)]) -> Option<(usize, usize, usize, usize)> {
        let (w, h) = (self.pix.width() as f32, self.pix.height() as f32);
        let c = self.clip_rect().unwrap_or(Rect::new(0.0, 0.0, w, h));
        let (a, b) = (pts.first()?.0, pts.last()?.0);
        let lim = |v: f32, max: f32| v.clamp(0.0, max) as usize;
        let r = (lim(a.floor().max(c.x.round()), w), lim(b.ceil().min((c.x + c.w).round()), w), lim(c.y.round(), h), lim((c.y + c.h).round(), h));
        (r.0 < r.1 && r.2 < r.3).then_some(r)
    }

    /// Pinta o que fica entre a curva `pts` (x crescente) e a linha `base`. Faz o que o
    /// `fill_poly` faria, coluna a coluna: num gráfico grande custa um vigésimo.
    pub fn sob_curva(&mut self, pts: &[(f32, f32)], base: f32, c: Color) {
        let Some((x0, x1, y0, y1)) = self.janela_da_curva(pts) else { return };
        let y1 = y1.min(base.round().max(0.0) as usize);
        let (larg, mut i) = (self.pix.width() as usize, 0);
        let dados = self.pix.data_mut();
        // primeira linha toda coberta de cada coluna
        let mut cheia = vec![0u32; x1 - x0];
        for x in x0..x1 {
            let topos: [f32; 4] = std::array::from_fn(|s| no_x(pts, &mut i, x as f32 + (s as f32 + 0.5) / 4.0).0);
            let (min, max) = topos.iter().fold((f32::MAX, f32::MIN), |(a, b), t| (a.min(*t), b.max(*t)));
            let fim = (max.ceil().max(0.0) as usize).clamp(y0, y1.max(y0));
            cheia[x - x0] = fim as u32;
            for y in (min.floor().max(0.0) as usize).max(y0)..fim {
                let k = topos.iter().map(|t| (y as f32 + 1.0 - t).clamp(0.0, 1.0)).sum::<f32>() / 4.0;
                mistura(&mut dados[(y * larg + x) * 4..][..4], c, k);
            }
        }
        let a = (c[3] * 255.0).round() as u32;
        let cor = [c[0], c[1], c[2], 1.0].map(|v| (v * a as f32).round() as u32);
        let primeira = cheia.iter().min().map_or(y1, |v| *v as usize);
        for y in primeira..y1 {
            let linha = &mut dados[(y * larg + x0) * 4..(y * larg + x1) * 4];
            for (p, f) in linha.chunks_exact_mut(4).zip(&cheia) {
                if *f <= y as u32 {
                    for (d, s) in p.iter_mut().zip(cor) {
                        *d = (s + (*d as u32 * (255 - a) + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    /// Traço de um gráfico: `stroke_poly` para uma curva de x crescente, coluna a coluna.
    pub fn risca_curva(&mut self, pts: &[(f32, f32)], largura: f32, c: Color, tracejada: bool) {
        let Some((x0, x1, y0, y1)) = self.janela_da_curva(pts) else { return };
        let (larg, meia, mut i, mut andado, mut visto) = (self.pix.width() as usize, largura / 2.0, 0, 0.0, 0);
        let fim = pts[pts.len() - 1].0;
        let dados = self.pix.data_mut();
        for x in x0..x1 {
            let mut faixas = [(0.0f32, 0.0f32); 4];
            for (s, f) in faixas.iter_mut().enumerate() {
                let px = x as f32 + (s as f32 + 0.5) / 4.0;
                if px < pts[0].0 || px > fim {
                    continue;
                }
                let (y, m) = no_x(pts, &mut i, px);
                let esticada = (1.0 + m * m).sqrt();
                if tracejada {
                    while visto < i {
                        andado += (pts[visto + 1].0 - pts[visto].0).hypot(pts[visto + 1].1 - pts[visto].1);
                        visto += 1;
                    }
                    if (andado + (px - pts[i].0) * esticada) % (largura * 5.5) > largura * 3.5 {
                        continue;
                    }
                }
                // na subida íngreme a faixa é alta, mas não passa dos picos vizinhos
                let perto = &pts[i.saturating_sub(1)..(i + 3).min(pts.len())];
                let (min, max) = perto.iter().fold((f32::MAX, f32::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
                *f = ((y - meia * esticada).max(min - meia), (y + meia * esticada).min(max + meia));
            }
            let vivas = || faixas.iter().filter(|f| f.1 > f.0);
            let (min, max) = vivas().fold((f32::MAX, 0.0f32), |(a, b), f| (a.min(f.0), b.max(f.1)));
            for y in (min.max(0.0) as usize).max(y0)..(max.ceil() as usize).min(y1) {
                let k = vivas().map(|f| (f.1.min(y as f32 + 1.0) - f.0.max(y as f32)).max(0.0)).sum::<f32>() / 4.0;
                mistura(&mut dados[(y * larg + x) * 4..][..4], c, k);
            }
        }
    }

    /// Sombra suave: camadas sobrepostas, cada uma um pouco maior e mais fraca.
    pub fn shadow(&mut self, sh: &Shape, size: f32, opacity: f32) {
        let (q, w, h) = (sh.rect, self.pix.width(), self.pix.height());
        let f = [q.x, q.y, q.w, q.h, sh.top_r, sh.bottom_r, sh.ear_r, size, opacity].map(f32::to_bits);
        let chave = [f[0], f[1], f[2], f[3], f[4], f[5], f[6], f[7], f[8], w, h];
        if self.sombra.as_ref().is_none_or(|s| s.0 != chave) {
            // tudo que as camadas alcançam, dentro da tela
            let (x0, y0) = ((q.x - size).max(0.0).floor(), (q.y - size).max(0.0).floor());
            let (x1, y1) = ((q.x + q.w + size).min(w as f32).ceil(), (q.y + q.h + size * 1.5).min(h as f32).ceil());
            let Some(mut px) = Pixmap::new((x1 - x0).max(0.0) as u32, (y1 - y0).max(0.0) as u32) else { return };
            for (s, a) in super::sombra_camadas(sh, size, opacity) {
                // camadas quase transparentes: o serrilhado não aparece e sai bem mais rápido
                let p = Paint { anti_alias: false, ..solid([0.0, 0.0, 0.0, a]) };
                if let Some(path) = shape_path(&s) {
                    px.fill_path(&path, &p, FillRule::Winding, Transform::from_translate(-x0, -y0), None);
                }
            }
            self.sombra = Some((chave, x0 as i32, y0 as i32, px));
        }
        if let Some(s) = self.sombra.take() {
            self.carimba(&s.3, s.1, s.2, &tiny_skia::PixmapPaint::default(), Transform::identity());
            self.sombra = Some(s);
        }
    }

    pub fn round_rect(&mut self, r: Rect, radius: f32, c: Color) {
        if c[3] <= 0.0 {
            return;
        }
        // retângulo reto (linhas, fundos): recorta na conta, sem máscara
        let r = match self.clip_rect() {
            Some(cl) if radius <= 0.01 && self.rot.is_identity() => cruza(r, cl),
            _ => r,
        };
        if let Some(p) = round_rect_path(r, radius) {
            if radius <= 0.01 && self.rot.is_identity() {
                self.pix.fill_path(&p, &solid(c), FillRule::Winding, Transform::identity(), None);
                return;
            }
            self.pinta(&p, &solid(c));
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, rad: f32, c: Color) {
        if c[3] <= 0.0 || rad <= 0.0 {
            return;
        }
        if let Some(p) = PathBuilder::from_circle(cx, cy, rad) {
            self.pinta(&p, &solid(c));
        }
    }

    /// Faísca do Claude: raios afinando do centro, com comprimentos irregulares.
    pub fn spark(&mut self, cx: f32, cy: f32, rad: f32, rot: f32, c: Color) {
        let wb = rad * 0.13;
        let wt = rad * 0.075;
        let mut tips = Vec::new();
        for (deg, len) in SPARK_RAYS {
            let a = deg.to_radians() + rot;
            let (dx, dy) = (a.cos(), a.sin());
            let (nx, ny) = (-dy, dx);
            let l = rad * len - wt;
            let p = |d: f32, w: f32| (cx + dx * d + nx * w, cy + dy * d + ny * w);
            self.fill_poly(&[p(0.0, wb), p(l, wt), p(l, -wt), p(0.0, -wb)], c);
            tips.push((cx + dx * l, cy + dy * l));
        }
        for (x, y) in tips {
            self.circle(x, y, wt, c);
        }
        self.circle(cx, cy, wb * 1.25, c);
    }

    pub fn hline(&mut self, x: f32, y: f32, w: f32, c: Color) {
        self.round_rect(Rect::new(x, y, w, 1.0), 0.0, c);
    }

    pub fn vline(&mut self, x: f32, y: f32, h: f32, c: Color) {
        self.round_rect(Rect::new(x, y, 1.0, h), 0.0, c);
    }

    // ---------- texto ----------

    /// Diagrama (com cache) e devolve a chave.
    fn layout(&mut self, s: &str, size: f32, estilo: u8, wrap_w: Option<f32>) -> Chave {
        let key = (s.to_string(), (size * 10.0) as u32, estilo, wrap_w.map(|w| w as u32).unwrap_or(0));
        if let Some(l) = self.layouts.get_mut(&key) {
            l.1 = self.quadro;
        } else {
            let fam = self.family.clone();
            let familia = match &fam {
                _ if estilo == FIXA => Family::Monospace,
                Some(f) => Family::Name(f.as_str()),
                None => Family::SansSerif,
            };
            let buf = diagrama(&mut self.fonts.borrow_mut().sis, s, size, estilo == NEGRITO, familia, wrap_w, false);
            self.layouts.insert(key.clone(), (buf, self.quadro));
        }
        key
    }

    fn width_of(&mut self, s: &str, size: f32, bold: bool) -> f32 {
        let key = self.layout(s, size, bold as u8, None);
        self.layouts[&key].0.layout_runs().map(|r| r.line_w).fold(0.0, f32::max)
    }

    pub fn text_width(&mut self, s: &str, size: f32, bold: bool) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        self.width_of(s, size, bold)
    }

    /// Desenha um buffer: cada linha alinhada dentro de `w` (se houver).
    fn draw_layout(&mut self, key: &Chave, x: f32, y: f32, w: Option<(f32, Align)>, c: Color, clip: Option<Rect>) {
        let clip = match (clip, self.clip_rect()) {
            (Some(a), Some(b)) => Some(cruza(a, b)),
            (a, b) => a.or(b),
        };
        let Some((buf, _)) = self.layouts.get(key) else { return };
        letras(&mut self.pix, &mut self.fonts.borrow_mut(), self.rot, buf, x, y, w, c, clip);
    }

    /// Texto em fonte de largura fixa.
    pub fn text_mono(&mut self, s: &str, r: Rect, size: f32, c: Color, align: Align) {
        if s.is_empty() || c[3] <= 0.0 {
            return;
        }
        let mut key = self.layout(s, size, FIXA, None);
        let larg = self.layouts[&key].0.layout_runs().map(|r| r.line_w).fold(0.0, f32::max);
        if larg > r.w + 0.5 {
            // todas as letras têm a mesma largura: dá para contar quantas cabem com as reticências
            let n = (r.w / larg * s.chars().count() as f32) as usize;
            key = self.layout(&(s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"), size, FIXA, None);
        }
        self.draw_layout(&key, r.x, r.y + (r.h - size * 1.3) / 2.0, Some((r.w, align)), c, Some(r));
    }

    /// Uma linha dentro de `r`, centrada na vertical; o que não cabe vira "…".
    pub fn text(&mut self, s: &str, r: Rect, size: f32, c: Color, align: Align, bold: bool) {
        if s.is_empty() || c[3] <= 0.0 || r.w <= 0.0 {
            return;
        }
        let mut shown = s.to_string();
        let larg = self.width_of(s, size, bold);
        // passou por pouco (fonte mais larga que a do Windows): encolhe em vez de cortar
        let size = if larg > r.w + 0.5 && larg <= r.w * 1.15 { size * (r.w / larg) * 0.995 } else { size };
        if larg > r.w * 1.15 {
            // corta por caractere até caber com as reticências
            let chars: Vec<char> = s.chars().collect();
            let (mut lo, mut hi) = (0usize, chars.len());
            while lo < hi {
                let mid = (lo + hi + 1) / 2;
                let t: String = chars[..mid].iter().collect::<String>().trim_end().to_string() + "…";
                if self.width_of(&t, size, bold) <= r.w {
                    lo = mid;
                } else {
                    hi = mid - 1;
                }
            }
            shown = chars[..lo].iter().collect::<String>().trim_end().to_string() + "…";
        }
        let key = self.layout(&shown, size, bold as u8, None);
        let lh = size * 1.3;
        self.draw_layout(&key, r.x, r.y + (r.h - lh) / 2.0, Some((r.w, align)), c, Some(r));
    }

    /// Texto sem corte por reticências (para o letreiro rolando, que usa clip).
    pub fn text_raw(&mut self, s: &str, x: f32, y: f32, h: f32, size: f32, c: Color, bold: bool) {
        if s.is_empty() || c[3] <= 0.0 {
            return;
        }
        let key = self.layout(s, size, bold as u8, None);
        let lh = size * 1.3;
        self.draw_layout(&key, x, y + (h - lh) / 2.0, None, c, None);
    }

    /// Texto com quebra de linha dentro de `r` (centralizado na horizontal, a
    /// partir do topo); o que não cabe fica cortado.
    pub fn text_wrap(&mut self, s: &str, r: Rect, size: f32, c: Color, bold: bool) {
        if s.is_empty() || r.w <= 0.0 {
            return;
        }
        let key = self.layout(s, size, bold as u8, Some(r.w));
        self.draw_layout(&key, r.x, r.y, Some((r.w, Align::Center)), c, Some(r));
    }

    pub fn text_wrap_left(&mut self, s: &str, r: Rect, size: f32, c: Color, bold: bool) {
        if s.is_empty() || r.w <= 0.0 {
            return;
        }
        let key = self.layout(s, size, bold as u8, Some(r.w));
        self.draw_layout(&key, r.x, r.y, Some((r.w, Align::Left)), c, Some(r));
    }

    // ---------- ícones ----------

    pub fn icon(&mut self, glyph: char, r: Rect, size: f32, c: Color) {
        if glyph == SPARK {
            self.spark(r.x + r.w / 2.0, r.y + r.h / 2.0, size * 0.62, 0.0, c);
            return;
        }
        if c[3] <= 0.0 {
            return;
        }
        let px = (size * 1.1).round().max(8.0) as u32;
        let Some(alpha) = self.icons.mask(glyph, px) else {
            // sem desenho: um pontinho no lugar
            self.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, size * 0.18, c);
            return;
        };
        // a tinta só muda com o glifo, o tamanho ou a cor: não refaz a cada quadro
        let chave = (glyph, px, c.map(f32::to_bits));
        if !self.tintados.contains_key(&chave) {
            let Some(mut tinted) = Pixmap::new(px, px) else { return };
            let (cr, cg, cb, ca) = (c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0), c[3].clamp(0.0, 1.0));
            for (o, a) in tinted.data_mut().chunks_exact_mut(4).zip(alpha.iter()) {
                let a = *a as f32 / 255.0 * ca;
                o[0] = (cr * a * 255.0) as u8;
                o[1] = (cg * a * 255.0) as u8;
                o[2] = (cb * a * 255.0) as u8;
                o[3] = (a * 255.0) as u8;
            }
            if self.tintados.len() > 300 {
                self.tintados.clear();
            }
            self.tintados.insert(chave, tinted);
        }
        let Some(tinted) = self.tintados.remove(&chave) else { return };
        let x = (r.x + (r.w - px as f32) / 2.0).round() as i32;
        let y = (r.y + (r.h - px as f32) / 2.0).round() as i32;
        self.carimba(&tinted, x, y, &tiny_skia::PixmapPaint::default(), Transform::identity());
        self.tintados.insert(chave, tinted);
    }

    // ---------- imagens (capa do álbum, ícones de programas) ----------

    fn ensure_art(&mut self, id: u64, bytes: &[u8]) {
        if self.art.as_ref().map(|a| a.id) == Some(id) {
            return;
        }
        if self.falhou == Some(id) {
            self.art = None;
            return;
        }
        self.art = decode(bytes).map(|px| {
            let color = dominant(&px);
            Art { id, px, color }
        });
        if self.art.is_none() {
            self.falhou = Some(id);
        }
    }

    pub fn art_color(&mut self, id: u64, bytes: &[u8]) -> Option<Color> {
        self.ensure_art(id, bytes);
        self.art.as_ref().and_then(|a| a.color)
    }

    pub fn image(&mut self, id: u64, bytes: &[u8], r: Rect, radius: f32, alpha: f32) {
        self.ensure_art(id, bytes);
        let Some(art) = self.art.take() else { return };
        let (w, h) = (art.px.width() as f32, art.px.height() as f32);
        // cobre o retângulo mantendo a proporção (corte central)
        let s = (r.w / w).max(r.h / h);
        let ox = r.x + (r.w - w * s) / 2.0;
        let oy = r.y + (r.h - h * s) / 2.0;
        let shader: Shader = Pattern::new(art.px.as_ref(), SpreadMode::Pad, tiny_skia::FilterQuality::Bicubic, alpha.clamp(0.0, 1.0), Transform::from_row(s, 0.0, 0.0, s, ox, oy));
        let Some(path) = round_rect_path(r, radius) else {
            self.art = Some(art);
            return;
        };
        let p = Paint { shader, anti_alias: true, ..Default::default() };
        self.pinta(&path, &p);
        self.art = Some(art);
    }

    /// Capa redonda girada `angle` rad em volta do centro (disco de vinil).
    pub fn image_spin(&mut self, id: u64, bytes: &[u8], cx: f32, cy: f32, rad: f32, angle: f32, alpha: f32) {
        self.ensure_art(id, bytes);
        let Some(art) = self.art.take() else { return };
        let (w, h) = (art.px.width() as f32, art.px.height() as f32);
        let s = rad * 2.0 / w.min(h).max(1.0);
        let (sn, cs) = angle.sin_cos();
        let tr = Transform::from_row(s * cs, s * sn, -s * sn, s * cs, cx - s * (cs * w / 2.0 - sn * h / 2.0), cy - s * (sn * w / 2.0 + cs * h / 2.0));
        let shader: Shader = Pattern::new(art.px.as_ref(), SpreadMode::Pad, tiny_skia::FilterQuality::Bicubic, alpha.clamp(0.0, 1.0), tr);
        let Some(path) = PathBuilder::from_circle(cx, cy, rad) else {
            self.art = Some(art);
            return;
        };
        let p = Paint { shader, anti_alias: true, ..Default::default() };
        self.pinta(&path, &p);
        self.art = Some(art);
    }

    pub fn clear_image(&mut self) {
        self.art = None;
    }

    pub fn has_image(&self, key: &str) -> bool {
        self.images.contains_key(key) || self.markers.contains(key)
    }

    pub fn add_marker(&mut self, key: &str) {
        self.markers.insert(key.to_string());
    }

    pub fn remove_prefix(&mut self, prefix: &str) {
        self.images.retain(|k, _| !k.starts_with(prefix));
        self.markers.retain(|k| !k.starts_with(prefix));
    }

    pub fn draw_image(&mut self, key: &str, r: Rect, alpha: f32) {
        self.imagem(key, r, alpha, false);
    }

    /// A imagem de cabeça para baixo (reflexo), espelhada na linha de baixo de `r`.
    pub fn draw_image_flip(&mut self, key: &str, r: Rect, alpha: f32) {
        self.imagem(key, r, alpha, true);
    }

    fn imagem(&mut self, key: &str, r: Rect, alpha: f32, espelho: bool) {
        // sai do mapa enquanto desenha (o recorte precisa do `self` inteiro) e volta
        let Some((nome, img)) = self.images.remove_entry(key) else { return };
        let (w, h) = (img.width() as f32, img.height() as f32);
        let k = (r.w / w).min(r.h / h);
        let (x, y) = (r.x + (r.w - w * k) / 2.0, r.y + (r.h - h * k) / 2.0);
        let mut paint = tiny_skia::PixmapPaint { opacity: alpha.clamp(0.0, 1.0), quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        if !espelho && (k - 1.0).abs() < 0.02 && self.rot.is_identity() {
            // já no tamanho certo: copia, sem interpolar
            paint.quality = tiny_skia::FilterQuality::Nearest;
            self.carimba(&img, x.round() as i32, y.round() as i32, &paint, Transform::identity());
        } else {
            let mut tr = Transform::from_row(k, 0.0, 0.0, k, x, y);
            if espelho {
                tr = tr.post_concat(Transform::from_row(1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * (r.y + r.h)));
            }
            self.carimba(&img, 0, 0, &paint, tr);
        }
        self.images.insert(nome, img);
    }

    /// Largura e altura da imagem guardada em `key`.
    pub fn tamanho_imagem(&self, key: &str) -> Option<(f32, f32)> {
        self.images.get(key).map(|p| (p.width() as f32, p.height() as f32))
    }

    pub fn add_pixmap(&mut self, key: &str, px: Pixmap) {
        self.markers.remove(key);
        self.images.insert(key.to_string(), px);
    }

    pub fn remove_image(&mut self, key: &str) {
        self.images.remove(key);
        self.markers.remove(key);
    }

    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    pub fn clear_images(&mut self) {
        self.images.clear();
        self.markers.clear();
    }

    /// A chave tem bitmap (e não só o marcador de "não deu").
    pub fn tem_bitmap(&self, key: &str) -> bool {
        self.images.contains_key(key)
    }

    /// Guarda uma imagem RGBA comum (alfa não multiplicado) em `key`.
    pub fn add_rgba(&mut self, key: &str, w: u32, h: u32, rgba: &[u8]) -> bool {
        let Some(px) = premultiplica(w, h, rgba) else { return false };
        self.markers.remove(key);
        self.images.insert(key.to_string(), px);
        true
    }

    /// Ícone de um arquivo SVG ou PNG, já no tamanho `px`.
    pub fn add_icone(&mut self, key: &str, path: &std::path::Path, px: u32) -> bool {
        let Some(img) = carregar_icone(path, px) else { return false };
        self.add_pixmap(key, img);
        true
    }

    /// Lê um arquivo de imagem, reduz o que passar de `LADO_CACHE` e guarda em `key`.
    /// Devolve o tamanho original; `None`: grande demais, ilegível ou não é imagem.
    pub fn add_arquivo(&mut self, key: &str, path: &std::path::Path) -> Option<(u32, u32)> {
        let (px, tam) = ler_imagem(path, LADO_CACHE)?;
        self.markers.remove(key);
        self.images.insert(key.to_string(), px);
        Some(tam)
    }
}

pub const BYTES_MAX_IMAGEM: u64 = 20 * 1024 * 1024;
const PIXELS_MAX_IMAGEM: u64 = 40_000_000;
const LADO_CACHE: u32 = 2048;

/// Ícone SVG ou PNG no tamanho `px` (de qualquer thread).
pub fn carregar_icone(path: &std::path::Path, px: u32) -> Option<Pixmap> {
    let b = std::fs::read(path).ok()?;
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg") || e.eq_ignore_ascii_case("svgz")) {
        return svg_pixmap(&b, px);
    }
    let i = image::load_from_memory(&b).ok()?;
    let i = if i.width().max(i.height()) > px { i.resize(px, px, image::imageops::FilterType::CatmullRom) } else { i };
    premultiplica(i.width(), i.height(), i.to_rgba8().as_raw())
}

pub fn premultiplica(w: u32, h: u32, rgba: &[u8]) -> Option<Pixmap> {
    let mut px = Pixmap::new(w, h)?;
    if rgba.len() != px.data().len() {
        return None;
    }
    for (o, p) in px.data_mut().chunks_exact_mut(4).zip(rgba.chunks_exact(4)) {
        let a = p[3] as u32;
        o[0] = (p[0] as u32 * a / 255) as u8;
        o[1] = (p[1] as u32 * a / 255) as u8;
        o[2] = (p[2] as u32 * a / 255) as u8;
        o[3] = p[3];
    }
    Some(px)
}

/// Decodifica com limites (um cabeçalho absurdo não pode alocar gigabytes) e reduz para `lado`.
fn ler_imagem(path: &std::path::Path, lado: u32) -> Option<(Pixmap, (u32, u32))> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > BYTES_MAX_IMAGEM {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format().ok()?.into_dimensions().ok()?;
    if w == 0 || h == 0 || w > 16_384 || h > 16_384 || u64::from(w) * u64::from(h) > PIXELS_MAX_IMAGEM {
        return None;
    }
    let img = image::load_from_memory(&bytes).ok()?;
    let img = if w.max(h) > lado { img.thumbnail(lado, lado) } else { img };
    Some((premultiplica(img.width(), img.height(), img.to_rgba8().as_raw())?, (w, h)))
}

fn copia_bgra(de: &[u8], para: &mut [u8]) {
    // em u32 o compilador vetoriza: troca vermelho e azul, mantém verde e alfa
    for (o, p) in para.chunks_exact_mut(4).zip(de.chunks_exact(4)) {
        let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        o.copy_from_slice(&((v & 0xff00_ff00) | ((v >> 16) & 0xff) | ((v & 0xff) << 16)).to_le_bytes());
    }
}

// ---------- texto ----------

fn diagrama(sis: &mut FontSystem, s: &str, size: f32, negrito: bool, familia: Family, quebra: Option<f32>, centro: bool) -> Buffer {
    // o desenho foi medido com a Segoe UI, que é mais estreita: assim os textos cabem igual
    // (a altura da linha continua a do desenho)
    let altura = size * 1.3;
    let size = if familia == Family::Name("Noto Sans") { size * 0.93 } else { size };
    let mut buf = Buffer::new(sis, Metrics::new(size, altura));
    buf.set_wrap(sis, if quebra.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
    buf.set_size(sis, quebra, None);
    let attrs = Attrs::new().family(familia).weight(if negrito { Weight::BOLD } else { Weight::NORMAL });
    buf.set_text(sis, s, attrs, Shaping::Advanced);
    if centro {
        for l in &mut buf.lines {
            l.set_align(Some(cosmic_text::Align::Center));
        }
    }
    buf.shape_until_scroll(sis, false);
    buf
}

/// Pinta as letras direto nos pixels; com rotação, numa imagem à parte que é girada.
#[allow(clippy::too_many_arguments)]
fn letras(pix: &mut Pixmap, f: &mut Fontes, rot: Transform, buf: &Buffer, x: f32, y: f32, w: Option<(f32, Align)>, c: Color, clip: Option<Rect>) {
    if !rot.is_identity() {
        let (lw, lh) = buf.layout_runs().fold((0f32, 0f32), |(a, b), r| (a.max(r.line_w), b.max(r.line_top + r.line_height)));
        let lw = w.map_or(lw, |(w, _)| w.max(lw));
        let Some(mut tmp) = Pixmap::new(lw.ceil().max(1.0) as u32 + 4, lh.ceil().max(1.0) as u32 + 4) else { return };
        letras(&mut tmp, f, Transform::identity(), buf, 2.0, 2.0, w, c, None);
        let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        pix.draw_pixmap(0, 0, tmp.as_ref(), &paint, Transform::from_translate(x - 2.0, y - 2.0).post_concat(rot), None);
        return;
    }
    let (pw, ph) = (pix.width() as i32, pix.height() as i32);
    // limites em pixels inteiros: a conta por ponto vira só comparação de inteiros
    let cl = clip.map_or(Rect::new(0.0, 0.0, pw as f32, ph as f32), |c| cruza(c, Rect::new(0.0, 0.0, pw as f32, ph as f32)));
    let (x0, y0, x1, y1) = (cl.x.ceil() as i32, cl.y.ceil() as i32, (cl.x + cl.w).ceil() as i32, (cl.y + cl.h).ceil() as i32);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let (cr, cg, cb) = ((c[0].clamp(0.0, 1.0) * 255.0) as u32, (c[1].clamp(0.0, 1.0) * 255.0) as u32, (c[2].clamp(0.0, 1.0) * 255.0) as u32);
    let ca = c[3].clamp(0.0, 1.0);
    let data = pix.data_mut();
    let branco = cosmic_text::Color::rgb(255, 255, 255);
    for run in buf.layout_runs() {
        // linha inteira fora do recorte: pula sem olhar as letras
        if y + run.line_top > y1 as f32 || y + run.line_top + run.line_height * 1.3 < y0 as f32 {
            continue;
        }
        let ox = match w {
            Some((w, Align::Center)) => x + (w - run.line_w) / 2.0,
            Some((w, Align::Right)) => x + w - run.line_w,
            _ => x,
        };
        for g in run.glyphs.iter() {
            let phys = g.physical((ox, y), 1.0);
            let base_y = run.line_y as i32;
            f.glifos.with_pixels(&mut f.sis, phys.cache_key, branco, |gx, gy, gc| {
                let px = phys.x + gx;
                let py = phys.y + base_y + gy;
                if px < x0 || py < y0 || px >= x1 || py >= y1 {
                    return;
                }
                let a = (gc.a() as f32 * ca) as u32;
                if a == 0 {
                    return;
                }
                // letra colorida (emoji) traz a cor dela; a comum vem branca e recebe a nossa
                let (r, gr, b) = if gc.r() & gc.g() & gc.b() == 255 { (cr, cg, cb) } else { (gc.r() as u32, gc.g() as u32, gc.b() as u32) };
                let i = ((py * pw + px) * 4) as usize;
                let inv = 255 - a;
                data[i] = ((r * a + data[i] as u32 * inv) / 255) as u8;
                data[i + 1] = ((gr * a + data[i + 1] as u32 * inv) / 255) as u8;
                data[i + 2] = ((b * a + data[i + 2] as u32 * inv) / 255) as u8;
                data[i + 3] = (a + data[i + 3] as u32 * inv / 255) as u8;
            });
        }
    }
}

// ---------- texto com cursor e seleção (editor de Páginas) ----------

/// Texto já quebrado em linhas. Coordenadas relativas à origem do desenho; índices em chars.
pub struct TextoLayout {
    buf: Buffer,
    /// (parágrafo, byte) de cada char, mais a do fim.
    pos: Vec<(usize, usize)>,
    tamanho: f32,
}

impl Renderer {
    pub fn layout_texto(&mut self, s: &str, largura: f32, tamanho: f32, negrito: bool) -> Option<TextoLayout> {
        let fam = self.family.clone();
        self.texto_layout(s, largura, tamanho, negrito, fam.as_deref(), false)
    }

    /// Como `layout_texto`, mas com outra família e, se pedido, cada linha centralizada em `largura`.
    pub fn layout_texto_fonte(&mut self, s: &str, largura: f32, tamanho: f32, fonte: &str, centralizado: bool) -> Option<TextoLayout> {
        let fam = {
            let f = self.fonts.borrow();
            let db = f.sis.db();
            match fonte {
                _ if db.faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(fonte))) => Some(fonte.to_string()),
                // a do código só existe no Windows: vale a de largura fixa daqui
                "Consolas" => Some(db.family_name(&Family::Monospace).to_string()),
                _ => self.family.clone(),
            }
        };
        self.texto_layout(s, largura, tamanho, false, fam.as_deref(), centralizado)
    }

    fn texto_layout(&mut self, s: &str, largura: f32, tamanho: f32, negrito: bool, fam: Option<&str>, centro: bool) -> Option<TextoLayout> {
        let familia = fam.map_or(Family::SansSerif, Family::Name);
        let buf = diagrama(&mut self.fonts.borrow_mut().sis, s, tamanho, negrito, familia, Some(largura.max(1.0)), centro);
        let mut pos = Vec::with_capacity(s.len() + 1);
        let (mut par, mut byte) = (0, 0);
        for c in s.chars() {
            pos.push((par, byte));
            if c == '\n' {
                (par, byte) = (par + 1, 0);
            } else {
                byte += c.len_utf8();
            }
        }
        pos.push((par, byte));
        Some(TextoLayout { buf, pos, tamanho })
    }

    pub fn desenhar_layout(&mut self, t: &TextoLayout, x: f32, y: f32, cor: Color) {
        let clip = self.clip_rect();
        letras(&mut self.pix, &mut self.fonts.borrow_mut(), self.rot, &t.buf, x, y, None, cor, clip);
    }
}

/// x de um byte dentro da linha (no meio de uma ligadura, na proporção).
fn x_do_byte(run: &cosmic_text::LayoutRun, byte: usize) -> f32 {
    for g in run.glyphs {
        if byte < g.end {
            return g.x + g.w * (byte.saturating_sub(g.start)) as f32 / (g.end - g.start).max(1) as f32;
        }
    }
    run.glyphs.last().map_or(0.0, |g| g.x + g.w)
}

impl TextoLayout {
    /// Largura da linha mais comprida.
    pub fn largura(&self) -> f32 {
        self.buf.layout_runs().map(|r| r.line_w).fold(0.0, f32::max)
    }

    /// Texto vazio mede uma linha.
    pub fn altura(&self) -> f32 {
        self.buf.layout_runs().map(|r| r.line_top + r.line_height).fold(self.tamanho * 1.3, f32::max)
    }

    /// Posição do cursor mais próxima do ponto; `true` = pegou a borda de trás do
    /// char anterior (passe a `cursor`: na quebra, as duas bordas têm o mesmo índice).
    pub fn indice_em(&self, x: f32, y: f32) -> (usize, bool) {
        let mut linha = None;
        for r in self.buf.layout_runs() {
            let fim = y < r.line_top + r.line_height;
            linha = Some(r);
            if fim {
                break;
            }
        }
        let Some(r) = linha else { return (0, false) };
        let (byte, depois) = match r.glyphs.iter().find(|g| x < g.x + g.w) {
            // "fi" pode ser um desenho só para duas letras: vale a borda de letra mais perto
            Some(g) => {
                let ini = self.pos.partition_point(|&p| p < (r.line_i, g.start));
                let perto = self.pos[ini..].iter().take_while(|p| p.0 == r.line_i && p.1 <= g.end).min_by(|a, b| (x_do_byte(&r, a.1) - x).abs().total_cmp(&(x_do_byte(&r, b.1) - x).abs()));
                let b = perto.map_or(g.start, |p| p.1);
                (b, b == g.end)
            }
            None => r.glyphs.last().map_or((0, false), |g| (g.end, true)),
        };
        (self.pos.partition_point(|&p| p < (r.line_i, byte)).min(self.pos.len() - 1), depois)
    }

    /// Onde desenhar o cursor na posição `i` (largura zero). `depois` o prende ao
    /// char anterior (fim da linha quebrada) em vez do começo do seguinte.
    pub fn cursor(&self, i: usize, depois: bool) -> Rect {
        let (par, byte) = self.pos[i.min(self.pos.len() - 1)];
        let depois = depois && byte > 0;
        let mut achado: Option<Rect> = None;
        for r in self.buf.layout_runs().filter(|r| r.line_i == par) {
            let ini = r.glyphs.first().map_or(0, |g| g.start);
            // a primeira linha que termina no byte (depois) ou a última que começa até ele
            if achado.is_some() && (ini > byte || (depois && ini >= byte)) {
                break;
            }
            achado = Some(Rect::new(x_do_byte(&r, byte), r.line_top, 0.0, r.line_height));
        }
        achado.unwrap_or(Rect::new(0.0, 0.0, 0.0, self.tamanho * 1.3))
    }

    /// Um retângulo por linha de `de..ate`.
    pub fn selecao(&self, de: usize, ate: usize) -> Vec<Rect> {
        let fim = self.pos.len() - 1;
        let (a, b) = (self.pos[de.min(fim)], self.pos[ate.min(fim)]);
        if a >= b {
            return Vec::new();
        }
        let mut v = Vec::new();
        for r in self.buf.layout_runs() {
            let (ini, fim) = (r.glyphs.first().map_or(0, |g| g.start), r.glyphs.last().map_or(0, |g| g.end));
            let (p0, p1) = ((r.line_i, ini).max(a), (r.line_i, fim).min(b));
            if p0 < p1 {
                let (x0, x1) = (x_do_byte(&r, p0.1), x_do_byte(&r, p1.1));
                v.push(Rect::new(x0, r.line_top, x1 - x0, r.line_height));
            } else if ini == fim && (r.line_i, 0) >= a && (r.line_i, 0) < b {
                // linha em branco no meio da seleção: um toquinho, para dar para ver
                v.push(Rect::new(0.0, r.line_top, self.tamanho * 0.3, r.line_height));
            }
        }
        v
    }
}

fn decode(bytes: &[u8]) -> Option<Pixmap> {
    // reduz antes de copiar: capa grande ficava com dezenas de MB e um laço enorme na UI thread
    let img = image::load_from_memory(bytes).ok()?.thumbnail(256, 256).to_rgba8();
    premultiplica(img.width(), img.height(), img.as_raw())
}

fn svg_pixmap(bytes: &[u8], size: u32) -> Option<Pixmap> {
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()).ok()?;
    let sz = tree.size();
    let mut px = Pixmap::new(size, size)?;
    let k = size as f32 / sz.width().max(sz.height());
    resvg::render(&tree, Transform::from_scale(k, k), &mut px.as_mut());
    Some(px)
}

/// Cor predominante da capa (RGBA, pré-multiplicado: os canais RGB já vêm nessa ordem).
fn dominant(px: &Pixmap) -> Option<Color> {
    // todos os pixels (antes era 1 de cada 3)
    super::dominante(px.data().chunks_exact(4).map(|p| [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0]))
}

// ---------- ícones ----------

/// (caractere, px) → alfa.
#[derive(Default)]
struct Icons(HashMap<(char, u32), Option<Vec<u8>>>);

impl Icons {
    fn mask(&mut self, glyph: char, px: u32) -> Option<&Vec<u8>> {
        self.0.entry((glyph, px)).or_insert_with(|| svg_pixmap(crate::icones::svg(glyph)?.as_bytes(), px).map(|p| p.data().chunks_exact(4).map(|c| c[3]).collect())).as_ref()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn sombra_guardada_igual_a_das_camadas() {
        let mut r = Renderer::new(400, 200, 1.25, "").unwrap();
        let sh = Shape { rect: Rect::new(100.3, 8.0, 200.0, 44.0), top_r: 22.0, bottom_r: 22.0, ear_r: 0.0 };
        r.begin();
        for (s, a) in super::super::sombra_camadas(&sh, 20.0, 0.5) {
            r.fill_shape(&s, &Fill::Solid([0.0, 0.0, 0.0, a]));
        }
        let certo = r.pix.data().to_vec();
        for _ in 0..2 {
            r.begin();
            r.shadow(&sh, 20.0, 0.5);
            let pior = certo.iter().zip(r.pix.data()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(pior <= 12, "diferença {pior}");
        }
        // mudou a forma: não pode reaproveitar a de antes
        r.begin();
        r.shadow(&Shape { rect: Rect::new(20.0, 8.0, 60.0, 44.0), ..sh }, 20.0, 0.5);
        assert!(r.pix.pixel(250, 30).unwrap().alpha() == 0 && r.pix.pixel(50, 30).unwrap().alpha() > 0);
    }

    fn r() -> Renderer {
        Renderer::new(200, 100, 1.0, "Noto Sans").unwrap()
    }

    #[test]
    fn curva_igual_ao_preenchedor_de_formas() {
        let pts: Vec<(f32, f32)> = (0..37).map(|i| (10.0 + i as f32 * 5.0, 50.0 + (i as f32 * 0.4).sin() * 30.0)).collect();
        let c = [0.3, 0.8, 0.9, 0.5];
        let (mut a, mut b) = (r(), r());
        for x in [&mut a, &mut b] {
            x.fill([0.1, 0.1, 0.1, 1.0]);
            x.push_clip(Rect::new(20.0, 0.0, 150.0, 90.0));
        }
        let mut area = pts.clone();
        area.extend([(190.0, 95.0), (10.0, 95.0)]);
        a.fill_poly(&area, c);
        a.stroke_poly(&pts, false, 2.0, c, 0);
        b.sob_curva(&pts, 95.0, c);
        b.risca_curva(&pts, 2.0, c, false);
        let dif: Vec<u8> = a.pix.data().iter().zip(b.pix.data()).map(|(a, b)| a.abs_diff(*b)).collect();
        assert!(dif.iter().filter(|d| **d > 24).count() < 40, "{}", dif.iter().filter(|d| **d > 24).count());
        // fora do recorte ninguém pinta; ponta sem coluna nenhuma não quebra
        b.sob_curva(&[(500.0, 1.0), (600.0, 2.0)], 95.0, c);
        b.risca_curva(&[(5.0, 5.0)], 2.0, c, true);
        assert_eq!(a.pix.data()[..80], b.pix.data()[..80]);
    }

    #[test]
    fn cursor_vai_e_volta_em_texto_quebrado() {
        let mut r = r();
        let texto = "Olá, ação número três\n\nfim da página";
        let t = r.layout_texto(texto, 90.0, 14.0, false).unwrap();
        let n = texto.chars().count();
        assert!(t.altura() > 14.0 * 1.3 * 3.5, "quebrou em várias linhas");
        for i in 0..=n {
            let c = t.cursor(i, false);
            let (volta, _) = t.indice_em(c.x + 0.01, c.y + c.h / 2.0);
            assert_eq!(volta, i, "cursor {i} em {:?}", (c.x, c.y));
        }
        assert!(t.selecao(0, n).len() >= 4);
        assert!(t.selecao(3, 3).is_empty());
    }

    #[test]
    fn texto_vazio_tem_uma_linha() {
        let t = r().layout_texto("", 90.0, 14.0, false).unwrap();
        assert!((t.altura() - 14.0 * 1.3).abs() < 1.0);
        assert_eq!(t.indice_em(50.0, 5.0).0, 0);
    }

    #[test]
    fn recorte_segura_formas_e_textos() {
        let mut r = r();
        r.begin();
        r.push_clip(Rect::new(20.0, 20.0, 40.0, 40.0));
        r.round_rect(Rect::new(0.0, 0.0, 200.0, 100.0), 12.0, [1.0; 4]);
        r.round_rect(Rect::new(0.0, 0.0, 200.0, 100.0), 0.0, [1.0; 4]);
        r.text("MMMMMMMMMMMMMMMMMMM", Rect::new(0.0, 0.0, 200.0, 100.0), 30.0, [1.0; 4], Align::Left, true);
        r.pop_clip();
        let px = r.end_pixels().unwrap();
        for y in 0..100 {
            for x in 0..200 {
                let dentro = (20..60).contains(&x) && (20..60).contains(&y);
                assert_eq!(px[(y * 200 + x) * 4 + 3] > 0, dentro, "pixel {x},{y}");
            }
        }
    }

    #[test]
    fn cache_de_textos_solta_o_que_saiu_da_tela() {
        let mut r = Renderer::new(300, 60, 1.0, "").unwrap();
        for i in 0..2000 {
            r.begin();
            r.text_width("fixo", 12.0, false);
            r.text_width(&format!("{i}%"), 12.0, false);
        }
        assert!(r.layouts.len() <= TETO_LAYOUTS + 2, "{}", r.layouts.len());
        // uma tela com muito texto guarda todos entre um quadro e outro
        for _ in 0..5 {
            r.begin();
            (0..600).for_each(|i| drop(r.text_width(&format!("linha {i}"), 12.0, false)));
        }
        r.begin();
        assert!(r.layouts.len() >= 600);
    }

    #[test]
    fn cache_de_letras_tem_limite() {
        let mut r = Renderer::new(400, 60, 1.0, "").unwrap();
        #[cfg(target_env = "gnu")]
        let uso = || unsafe { libc::mallinfo2().uordblks } / 1024;
        #[cfg(target_env = "gnu")]
        let antes = uso();
        let mut maior = 0;
        for i in 0..1200 {
            r.begin();
            r.text("abcdefghijklmnopqrstuvwxyz", Rect::new(i as f32 * 0.13, 0.0, 400.0, 60.0), 9.0 + (i % 150) as f32 * 0.1, [1.0; 4], Align::Left, false);
            maior = maior.max(r.fonts.borrow().glifos.image_cache.len());
        }
        #[cfg(target_env = "gnu")]
        eprintln!("letras: {maior} no máximo, {} KB a mais", uso() as i64 - antes as i64);
        assert!(maior > 1000 && maior <= TETO_GLIFOS + 100, "{maior}");
    }
}
