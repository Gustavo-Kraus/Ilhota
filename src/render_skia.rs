//! Renderer do Linux: tiny-skia (desenho), cosmic-text (texto, com as fontes do
//! sistema) e os ícones SVG do tema (Breeze no KDE), pintados na cor pedida.
//! Mesma interface do `render_d2d.rs`: `ui.rs` desenha nos dois igual.

use super::{vivid, Align, Color, Fill, Rect, Shape, SPARK};
use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Weight, Wrap};
use std::collections::HashMap;
use tiny_skia::{FillRule, GradientStop, Mask, Paint, Path, PathBuilder, Pattern, Pixmap, Point, RadialGradient, Shader, SpreadMode, Transform};

const K: f32 = 0.552_284_8; // quarto de círculo com cúbica

struct Art {
    id: u64,
    px: Pixmap,
    color: Option<Color>,
}

pub struct Renderer {
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pix: Pixmap,
    clips: Vec<Rect>,
    mask: Option<Mask>,
    fonts: FontSystem,
    glyphs: SwashCache,
    family: Option<String>,
    /// Texto já diagramado: (texto, tamanho*10, negrito, largura de quebra) → buffer.
    layouts: HashMap<(String, u32, bool, u32), Buffer>,
    art: Option<Art>,
    images: HashMap<String, Pixmap>,
    markers: std::collections::HashSet<String>,
    icons: Icons,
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
            clips: Vec::new(),
            mask: None,
            fonts: FontSystem::new(),
            glyphs: SwashCache::new(),
            family: None,
            layouts: HashMap::new(),
            art: None,
            images: HashMap::new(),
            markers: Default::default(),
            icons: Icons::default(),
        };
        r.set_font(font);
        Ok(r)
    }

    /// Fonte pedida, se existir; senão a sans-serif do sistema (Noto Sans no KDE).
    pub fn set_font(&mut self, font: &str) {
        // a pedida; senão a do Plasma (Noto Sans) e outras comuns; nunca a monoespaçada
        let db = self.fonts.db();
        // fonte variável (um arquivo só) não tem negrito de verdade aqui: prefere quem tem
        let is = |f: &cosmic_text::fontdb::FaceInfo, name: &str| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
        let name_of = |name: &str| db.faces().find(|f| is(f, name)).and_then(|f| f.families.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(n, _)| n.clone()));
        let has_bold = |name: &str| db.faces().any(|f| is(f, name) && f.weight.0 == 700);
        let list = [font, "Noto Sans", "Inter", "Cantarell", "DejaVu Sans", "Liberation Sans", "Arial", "Ubuntu"];
        self.family = list.iter().find(|n| has_bold(n)).or_else(|| list.iter().find(|n| name_of(n).is_some())).and_then(|n| name_of(n));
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
        Ok(())
    }

    pub fn begin(&mut self) {
        self.pix.fill(tiny_skia::Color::TRANSPARENT);
        self.clips.clear();
        self.mask = None;
    }

    /// Pixels em BGRA pré-multiplicado (o formato ARGB8888 do Wayland).
    pub fn copy_bgra(&self, out: &mut [u8]) {
        for (o, p) in out.chunks_exact_mut(4).zip(self.pix.data().chunks_exact(4)) {
            o[0] = p[2];
            o[1] = p[1];
            o[2] = p[0];
            o[3] = p[3];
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

    /// Alfa de um pixel (para saber onde a ilha recebe clique).
    pub fn alpha_at(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return 0;
        }
        self.pix.data()[((y * self.width + x) * 4 + 3) as usize]
    }

    // ---------- recorte ----------

    fn clip_rect(&self) -> Option<Rect> {
        let mut it = self.clips.iter();
        let first = *it.next()?;
        Some(it.fold(first, |a, b| {
            let x = a.x.max(b.x);
            let y = a.y.max(b.y);
            Rect::new(x, y, ((a.x + a.w).min(b.x + b.w) - x).max(0.0), ((a.y + a.h).min(b.y + b.h) - y).max(0.0))
        }))
    }

    fn rebuild_mask(&mut self) {
        self.mask = self.clip_rect().and_then(|c| {
            let mut m = Mask::new(self.pix.width(), self.pix.height())?;
            if let Some(p) = tiny_skia::Rect::from_xywh(c.x, c.y, c.w.max(0.01), c.h.max(0.01)).map(PathBuilder::from_rect) {
                m.fill_path(&p, FillRule::Winding, false, Transform::identity());
            }
            Some(m)
        });
    }

    pub fn push_clip(&mut self, r: Rect) {
        self.clips.push(r);
        self.rebuild_mask();
    }

    pub fn pop_clip(&mut self) {
        self.clips.pop();
        self.rebuild_mask();
    }

    fn fill(&mut self, path: &Path, paint: &Paint) {
        self.pix.fill_path(path, paint, FillRule::Winding, Transform::identity(), self.mask.as_ref());
    }

    // ---------- formas ----------

    pub fn fill_shape(&mut self, sh: &Shape, fill: &Fill) {
        let Some(path) = shape_path(sh) else { return };
        match fill {
            Fill::Solid(c) => self.fill(&path, &solid(*c)),
            Fill::Radial { cx, cy, rx, ry, inner, outer } => {
                let stops = vec![GradientStop::new(0.0, col(*inner)), GradientStop::new(1.0, col(*outer))];
                let tr = Transform::from_translate(*cx, *cy).pre_scale(1.0, ry / rx.max(0.01));
                if let Some(shader) = RadialGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, 0.0), rx.max(0.01), stops, SpreadMode::Pad, tr) {
                    let p = Paint { shader, anti_alias: true, ..Default::default() };
                    self.fill(&path, &p);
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
            self.fill(&path, &solid(c));
        }
    }

    /// Traço com pontas redondas ao longo da curva (a, controle c, b).
    pub fn stroke_curve(&mut self, a: (f32, f32), c: (f32, f32), b: (f32, f32), width: f32, colr: Color) {
        let mut pb = PathBuilder::new();
        pb.move_to(a.0, a.1);
        pb.quad_to(c.0, c.1, b.0, b.1);
        let Some(path) = pb.finish() else { return };
        let stroke = tiny_skia::Stroke { width, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
        self.pix.stroke_path(&path, &solid(colr), &stroke, Transform::identity(), self.mask.as_ref());
    }

    /// Sombra suave: camadas sobrepostas, cada uma um pouco maior e mais fraca.
    pub fn shadow(&mut self, sh: &Shape, size: f32, opacity: f32) {
        const N: usize = 12;
        for i in 0..N {
            let k = (i + 1) as f32 / N as f32;
            let d = size * k;
            let mut s = *sh;
            s.rect = sh.rect.inflate(d * 0.6);
            s.rect.y += size * 0.25;
            s.rect.h += d * 0.4;
            s.top_r += d * 0.6;
            s.bottom_r += d * 0.6;
            s.ear_r = 0.0;
            let a = opacity * (1.0 - k).powf(1.6) / N as f32 * 2.2;
            self.fill_shape(&s, &Fill::Solid([0.0, 0.0, 0.0, a]));
        }
    }

    pub fn round_rect(&mut self, r: Rect, radius: f32, c: Color) {
        if c[3] <= 0.0 {
            return;
        }
        if let Some(p) = round_rect_path(r, radius) {
            self.fill(&p, &solid(c));
        }
    }

    pub fn circle(&mut self, cx: f32, cy: f32, rad: f32, c: Color) {
        if c[3] <= 0.0 || rad <= 0.0 {
            return;
        }
        if let Some(p) = PathBuilder::from_circle(cx, cy, rad) {
            self.fill(&p, &solid(c));
        }
    }

    /// Faísca do Claude: raios afinando do centro, com comprimentos irregulares.
    pub fn spark(&mut self, cx: f32, cy: f32, rad: f32, rot: f32, c: Color) {
        const RAYS: [(f32, f32); 12] = [
            (0.0, 1.0), (31.0, 0.8), (59.0, 0.97), (91.0, 0.85), (121.0, 1.0), (151.0, 0.79),
            (181.0, 0.95), (211.0, 0.87), (240.0, 1.0), (271.0, 0.82), (301.0, 0.96), (331.0, 0.86),
        ];
        let wb = rad * 0.13;
        let wt = rad * 0.075;
        let mut tips = Vec::new();
        for (deg, len) in RAYS {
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
    fn layout(&mut self, s: &str, size: f32, bold: bool, wrap_w: Option<f32>) -> (String, u32, bool, u32) {
        let key = (s.to_string(), (size * 10.0) as u32, bold, wrap_w.map(|w| w as u32).unwrap_or(0));
        if !self.layouts.contains_key(&key) {
            if self.layouts.len() > 400 {
                self.layouts.clear();
            }
            let mut buf = Buffer::new(&mut self.fonts, Metrics::new(size, size * 1.3));
            buf.set_wrap(&mut self.fonts, if wrap_w.is_some() { Wrap::WordOrGlyph } else { Wrap::None });
            buf.set_size(&mut self.fonts, wrap_w, None);
            let fam = self.family.clone();
            let attrs = Attrs::new().family(match &fam {
                Some(f) => Family::Name(f.as_str()),
                None => Family::SansSerif,
            });
            let attrs = attrs.weight(if bold { Weight::BOLD } else { Weight::NORMAL });
            buf.set_text(&mut self.fonts, s, attrs, Shaping::Advanced);
            buf.shape_until_scroll(&mut self.fonts, false);
            self.layouts.insert(key.clone(), buf);
        }
        key
    }

    fn width_of(&mut self, s: &str, size: f32, bold: bool) -> f32 {
        let key = self.layout(s, size, bold, None);
        self.layouts[&key].layout_runs().map(|r| r.line_w).fold(0.0, f32::max)
    }

    pub fn text_width(&mut self, s: &str, size: f32, bold: bool) -> f32 {
        if s.is_empty() {
            return 0.0;
        }
        self.width_of(s, size, bold)
    }

    /// Desenha um buffer: cada linha alinhada dentro de `w` (se houver).
    fn draw_layout(&mut self, key: &(String, u32, bool, u32), x: f32, y: f32, w: Option<(f32, Align)>, c: Color, clip: Option<Rect>) {
        let clip = match (clip, self.clip_rect()) {
            (Some(a), Some(b)) => {
                let x0 = a.x.max(b.x);
                let y0 = a.y.max(b.y);
                Some(Rect::new(x0, y0, ((a.x + a.w).min(b.x + b.w) - x0).max(0.0), ((a.y + a.h).min(b.y + b.h) - y0).max(0.0)))
            }
            (a, b) => a.or(b),
        };
        let Some(buf) = self.layouts.get(key) else { return };
        let (pw, ph) = (self.pix.width() as i32, self.pix.height() as i32);
        let (cr, cg, cb) = ((c[0].clamp(0.0, 1.0) * 255.0) as u32, (c[1].clamp(0.0, 1.0) * 255.0) as u32, (c[2].clamp(0.0, 1.0) * 255.0) as u32);
        let ca = c[3].clamp(0.0, 1.0);
        let data = self.pix.data_mut();
        let fonts = &mut self.fonts;
        let cache = &mut self.glyphs;
        for run in buf.layout_runs() {
            let ox = match w {
                Some((w, Align::Center)) => x + (w - run.line_w) / 2.0,
                Some((w, Align::Right)) => x + w - run.line_w,
                _ => x,
            };
            for g in run.glyphs.iter() {
                let phys = g.physical((ox, y), 1.0);
                let base_y = run.line_y as i32;
                cache.with_pixels(fonts, phys.cache_key, cosmic_text::Color::rgb(255, 255, 255), |gx, gy, gc| {
                    let px = phys.x + gx;
                    let py = phys.y + base_y + gy;
                    if px < 0 || py < 0 || px >= pw || py >= ph {
                        return;
                    }
                    if let Some(cl) = clip {
                        if (px as f32) < cl.x || (py as f32) < cl.y || (px as f32) >= cl.x + cl.w || (py as f32) >= cl.y + cl.h {
                            return;
                        }
                    }
                    let a = (gc.a() as f32 * ca) as u32;
                    if a == 0 {
                        return;
                    }
                    let i = ((py * pw + px) * 4) as usize;
                    let inv = 255 - a;
                    data[i] = ((cr * a + data[i] as u32 * inv) / 255) as u8;
                    data[i + 1] = ((cg * a + data[i + 1] as u32 * inv) / 255) as u8;
                    data[i + 2] = ((cb * a + data[i + 2] as u32 * inv) / 255) as u8;
                    data[i + 3] = (a + data[i + 3] as u32 * inv / 255) as u8;
                });
            }
        }
    }

    /// Uma linha dentro de `r`, centrada na vertical; o que não cabe vira "…".
    pub fn text(&mut self, s: &str, r: Rect, size: f32, c: Color, align: Align, bold: bool) {
        if s.is_empty() || c[3] <= 0.0 || r.w <= 0.0 {
            return;
        }
        let mut shown = s.to_string();
        if self.width_of(s, size, bold) > r.w + 0.5 {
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
        let key = self.layout(&shown, size, bold, None);
        let lh = size * 1.3;
        self.draw_layout(&key, r.x, r.y + (r.h - lh) / 2.0, Some((r.w, align)), c, Some(r));
    }

    /// Texto sem corte por reticências (para o letreiro rolando, que usa clip).
    pub fn text_raw(&mut self, s: &str, x: f32, y: f32, h: f32, size: f32, c: Color, bold: bool) {
        if s.is_empty() || c[3] <= 0.0 {
            return;
        }
        let key = self.layout(s, size, bold, None);
        let lh = size * 1.3;
        self.draw_layout(&key, x, y + (h - lh) / 2.0, None, c, None);
    }

    /// Texto com quebra de linha dentro de `r` (centralizado na horizontal, a
    /// partir do topo); o que não cabe fica cortado.
    pub fn text_wrap(&mut self, s: &str, r: Rect, size: f32, c: Color, bold: bool) {
        if s.is_empty() || r.w <= 0.0 {
            return;
        }
        let key = self.layout(s, size, bold, Some(r.w));
        self.draw_layout(&key, r.x, r.y, Some((r.w, Align::Center)), c, Some(r));
    }

    pub fn text_wrap_left(&mut self, s: &str, r: Rect, size: f32, c: Color, bold: bool) {
        if s.is_empty() || r.w <= 0.0 {
            return;
        }
        let key = self.layout(s, size, bold, Some(r.w));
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
            // sem ícone no tema: um pontinho no lugar
            self.circle(r.x + r.w / 2.0, r.y + r.h / 2.0, size * 0.18, c);
            return;
        };
        let Some(mut tinted) = Pixmap::new(px, px) else { return };
        let (cr, cg, cb, ca) = (c[0].clamp(0.0, 1.0), c[1].clamp(0.0, 1.0), c[2].clamp(0.0, 1.0), c[3].clamp(0.0, 1.0));
        for (o, a) in tinted.data_mut().chunks_exact_mut(4).zip(alpha.iter()) {
            let a = *a as f32 / 255.0 * ca;
            o[0] = (cr * a * 255.0) as u8;
            o[1] = (cg * a * 255.0) as u8;
            o[2] = (cb * a * 255.0) as u8;
            o[3] = (a * 255.0) as u8;
        }
        let x = (r.x + (r.w - px as f32) / 2.0).round() as i32;
        let y = (r.y + (r.h - px as f32) / 2.0).round() as i32;
        self.pix.draw_pixmap(x, y, tinted.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), self.mask.as_ref());
    }

    // ---------- imagens (capa do álbum, ícones de programas) ----------

    fn ensure_art(&mut self, id: u64, bytes: &[u8]) {
        if self.art.as_ref().map(|a| a.id) == Some(id) {
            return;
        }
        self.art = decode(bytes).map(|px| {
            let color = dominant(&px);
            Art { id, px, color }
        });
    }

    pub fn art_color(&mut self, id: u64, bytes: &[u8]) -> Option<Color> {
        self.ensure_art(id, bytes);
        self.art.as_ref().and_then(|a| a.color)
    }

    pub fn image(&mut self, id: u64, bytes: &[u8], r: Rect, radius: f32, alpha: f32) {
        self.ensure_art(id, bytes);
        let Some(art) = self.art.as_ref() else { return };
        let (w, h) = (art.px.width() as f32, art.px.height() as f32);
        // cobre o retângulo mantendo a proporção (corte central)
        let s = (r.w / w).max(r.h / h);
        let ox = r.x + (r.w - w * s) / 2.0;
        let oy = r.y + (r.h - h * s) / 2.0;
        let shader: Shader = Pattern::new(art.px.as_ref(), SpreadMode::Pad, tiny_skia::FilterQuality::Bicubic, alpha.clamp(0.0, 1.0), Transform::from_row(s, 0.0, 0.0, s, ox, oy));
        let Some(path) = round_rect_path(r, radius) else { return };
        let p = Paint { shader, anti_alias: true, ..Default::default() };
        self.pix.fill_path(&path, &p, FillRule::Winding, Transform::identity(), self.mask.as_ref());
    }

    /// Capa redonda girada `angle` rad em volta do centro (disco de vinil).
    pub fn image_spin(&mut self, id: u64, bytes: &[u8], cx: f32, cy: f32, rad: f32, angle: f32, alpha: f32) {
        self.ensure_art(id, bytes);
        let Some(art) = self.art.as_ref() else { return };
        let (w, h) = (art.px.width() as f32, art.px.height() as f32);
        let s = rad * 2.0 / w.min(h).max(1.0);
        let (sn, cs) = angle.sin_cos();
        let tr = Transform::from_row(s * cs, s * sn, -s * sn, s * cs, cx - s * (cs * w / 2.0 - sn * h / 2.0), cy - s * (sn * w / 2.0 + cs * h / 2.0));
        let shader: Shader = Pattern::new(art.px.as_ref(), SpreadMode::Pad, tiny_skia::FilterQuality::Bicubic, alpha.clamp(0.0, 1.0), tr);
        let Some(path) = PathBuilder::from_circle(cx, cy, rad) else { return };
        let p = Paint { shader, anti_alias: true, ..Default::default() };
        self.pix.fill_path(&path, &p, FillRule::Winding, Transform::identity(), self.mask.as_ref());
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

    /// Guarda uma imagem (PNG/JPEG/SVG em bytes) com uma chave, para `draw_image`.
    pub fn add_image_bytes(&mut self, key: &str, bytes: &[u8], size: u32) -> bool {
        let px = decode(bytes).or_else(|| svg_pixmap(bytes, size));
        match px {
            Some(p) => {
                self.images.insert(key.to_string(), p);
                true
            }
            None => false,
        }
    }

    pub fn draw_image(&mut self, key: &str, r: Rect, alpha: f32) {
        let Some(img) = self.images.get(key) else { return };
        let (w, h) = (img.width() as f32, img.height() as f32);
        let k = (r.w / w).min(r.h / h);
        let (dw, dh) = (w * k, h * k);
        let tr = Transform::from_row(k, 0.0, 0.0, k, r.x + (r.w - dw) / 2.0, r.y + (r.h - dh) / 2.0);
        let paint = tiny_skia::PixmapPaint { opacity: alpha.clamp(0.0, 1.0), quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        self.pix.draw_pixmap(0, 0, img.as_ref(), &paint, tr, self.mask.as_ref());
    }

    /// A imagem de cabeça para baixo (reflexo), espelhada na linha de baixo de `r`.
    pub fn draw_image_flip(&mut self, key: &str, r: Rect, alpha: f32) {
        let Some(img) = self.images.get(key) else { return };
        let (w, h) = (img.width() as f32, img.height() as f32);
        let k = (r.w / w).min(r.h / h);
        let (dw, dh) = (w * k, h * k);
        let axis = r.y + r.h;
        let tr = Transform::from_row(k, 0.0, 0.0, k, r.x + (r.w - dw) / 2.0, r.y + (r.h - dh) / 2.0).post_concat(Transform::from_row(1.0, 0.0, 0.0, -1.0, 0.0, 2.0 * axis));
        let paint = tiny_skia::PixmapPaint { opacity: alpha.clamp(0.0, 1.0), quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
        self.pix.draw_pixmap(0, 0, img.as_ref(), &paint, tr, self.mask.as_ref());
    }
}

fn decode(bytes: &[u8]) -> Option<Pixmap> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    let mut px = Pixmap::new(w, h)?;
    for (o, p) in px.data_mut().chunks_exact_mut(4).zip(img.as_raw().chunks_exact(4)) {
        let a = p[3] as u32;
        o[0] = (p[0] as u32 * a / 255) as u8;
        o[1] = (p[1] as u32 * a / 255) as u8;
        o[2] = (p[2] as u32 * a / 255) as u8;
        o[3] = p[3];
    }
    Some(px)
}

fn svg_pixmap(bytes: &[u8], size: u32) -> Option<Pixmap> {
    let tree = resvg::usvg::Tree::from_data(bytes, &resvg::usvg::Options::default()).ok()?;
    let sz = tree.size();
    let mut px = Pixmap::new(size, size)?;
    let k = size as f32 / sz.width().max(sz.height());
    resvg::render(&tree, Transform::from_scale(k, k), &mut px.as_mut());
    Some(px)
}

/// Cor mais marcante da capa (pesando saturação), já "viva" para o fundo preto.
fn dominant(px: &Pixmap) -> Option<Color> {
    let (mut r, mut g, mut b, mut wt) = (0f32, 0f32, 0f32, 0f32);
    let (mut ar, mut ag, mut ab, mut n) = (0f32, 0f32, 0f32, 0f32);
    for p in px.data().chunks_exact(4 * 3) {
        let (pr, pg, pb) = (p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0);
        let mx = pr.max(pg).max(pb);
        let mn = pr.min(pg).min(pb);
        let sat = if mx > 0.0 { (mx - mn) / mx } else { 0.0 };
        ar += pr;
        ag += pg;
        ab += pb;
        n += 1.0;
        if mx < 0.15 || sat < 0.2 {
            continue;
        }
        let k = sat * sat * mx;
        r += pr * k;
        g += pg * k;
        b += pb * k;
        wt += k;
    }
    let base = if wt > 0.5 { [r / wt, g / wt, b / wt] } else if n > 0.0 { [ar / n, ag / n, ab / n] } else { return None };
    Some(vivid(base))
}

// ---------- ícones do tema ----------

/// Ícone do tema (freedesktop) para cada caractere da fonte de ícones do Windows.
fn icon_names(glyph: char) -> &'static [&'static str] {
    match glyph as u32 {
        0xE701 => &["network-wireless", "network-wireless-symbolic"],
        0xE702 => &["network-bluetooth", "bluetooth-active", "bluetooth"],
        0xE706 => &["brightness-high", "weather-clear", "display-brightness"],
        0xE708 => &["weather-clear-night"],
        0xE711 => &["window-close", "dialog-close"],
        0xE713 => &["configure", "settings-configure", "preferences-system"],
        0xE714 => &["camera-web", "camera-photo"],
        0xE717 => &["call-start", "phone"],
        0xE720 => &["audio-input-microphone", "mic-ready"],
        0xE721 => &["search", "edit-find"],
        0xE72E => &["object-locked", "system-lock-screen"],
        0xE73E => &["dialog-ok", "checkmark", "emblem-ok-symbolic"],
        0xE74F => &["audio-volume-muted"],
        0xE753 => &["weather-many-clouds", "weather-overcast"],
        0xE767 => &["audio-volume-high"],
        0xE768 => &["media-playback-start"],
        0xE769 => &["media-playback-pause"],
        0xE76B => &["go-previous", "arrow-left"],
        0xE76C => &["go-next", "arrow-right"],
        0xE774 => &["globe", "applications-internet", "internet-services"],
        0xE77F => &["edit-paste"],
        0xE783 => &["dialog-error"],
        0xE787 => &["view-calendar", "office-calendar", "view-calendar-day", "x-office-calendar", "calendar"],
        0xE7B8 => &["package", "folder-open"],
        0xE7BA => &["dialog-warning"],
        0xE7C3 => &["document-new", "text-x-generic"],
        0xE823 => &["view-history", "chronometer"],
        0xE839 => &["network-wired"],
        0xE83E => &["battery-full-charging", "battery-100-charging", "ac-adapter"],
        0xE83F => &["battery-080", "battery-good", "battery"],
        0xE892 => &["media-skip-backward"],
        0xE893 => &["media-skip-forward"],
        0xE895 => &["view-refresh"],
        0xE896 => &["download", "go-down"],
        0xE8A9 => &["view-grid", "view-list-icons"],
        0xE8B7 => &["folder"],
        0xE8C8 => &["edit-copy"],
        0xE8D2 => &["view-media-lyrics", "text-x-generic"],
        0xE8EA => &["smartphone", "phone"],
        0xE8EF => &["accessories-calculator"],
        0xE916 => &["chronometer", "alarm-symbolic", "player-time"],
        0xE943 => &["code-context", "text-x-script"],
        0xE946 => &["dialog-information"],
        0xE9D9 => &["office-chart-line", "view-statistics"],
        0xEA8F => &["notifications", "preferences-desktop-notification-bell"],
        0xEB51 | 0xEB52 => &["emblem-favorite", "rating"],
        0xEC4F => &["audio-x-generic", "view-media-track"],
        _ => &[],
    }
}

#[derive(Default)]
struct Icons {
    /// nome → arquivo SVG (montado na primeira vez).
    index: Option<HashMap<String, std::path::PathBuf>>,
    /// (caractere, px) → alfa.
    masks: HashMap<(char, u32), Option<Vec<u8>>>,
}

impl Icons {
    fn build_index() -> HashMap<String, std::path::PathBuf> {
        let mut idx: HashMap<String, (u8, std::path::PathBuf)> = HashMap::new();
        let mut roots = Vec::new();
        if let Some(h) = std::env::var_os("HOME") {
            roots.push(std::path::PathBuf::from(h).join(".local/share/icons"));
        }
        roots.push("/usr/share/icons".into());
        // tema escuro primeiro (a ilha é preta), depois os de reserva
        for (rank, theme) in ["breeze-dark", "breeze", "Adwaita", "hicolor"].iter().enumerate() {
            for root in &roots {
                walk(&root.join(theme), 0, &mut |p| {
                    let Some(name) = p.file_stem().and_then(|s| s.to_str()) else { return };
                    if p.extension().and_then(|e| e.to_str()) != Some("svg") {
                        return;
                    }
                    let s = p.to_string_lossy();
                    // tamanhos pequenos desenham melhor em 12-16 px
                    let size_rank = if s.contains("/16/") || s.contains("/16x16/") { 0 } else if s.contains("/22/") || s.contains("symbolic") { 1 } else { 2 };
                    let score = (rank as u8) * 4 + size_rank;
                    let key = name.trim_end_matches("-symbolic").to_string();
                    if idx.get(&key).is_none_or(|(sc, _)| score < *sc) {
                        idx.insert(key, (score, p.to_path_buf()));
                    }
                });
            }
        }
        idx.into_iter().map(|(k, (_, p))| (k, p)).collect()
    }

    fn mask(&mut self, glyph: char, px: u32) -> Option<&Vec<u8>> {
        if !self.masks.contains_key(&(glyph, px)) {
            let index = self.index.get_or_insert_with(Self::build_index);
            let m = icon_names(glyph).iter().find_map(|n| index.get(*n)).and_then(|p| std::fs::read(p).ok()).and_then(|b| svg_pixmap(&b, px)).map(|p| p.data().chunks_exact(4).map(|c| c[3]).collect());
            self.masks.insert((glyph, px), m);
        }
        self.masks.get(&(glyph, px)).and_then(|m| m.as_ref())
    }
}

fn walk(dir: &std::path::Path, depth: u32, f: &mut impl FnMut(&std::path::Path)) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() => walk(&p, depth + 1, f),
            Ok(_) => f(&p),
            Err(_) => {}
        }
    }
}
