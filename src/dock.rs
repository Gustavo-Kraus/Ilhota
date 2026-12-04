//! Dock da Ilhota: barra de apps flutuante embaixo, no centro, com cantos
//! arredondados, fundo translúcido e ícones que crescem perto do mouse.
//! Aqui fica a parte comum (conta do tamanho de cada ícone e o desenho); a
//! janela, os apps abertos e os cliques ficam em `dock_win.rs`.

use crate::config::Config;
use crate::render::{with_alpha, Align, Color, Fill, Rect, Renderer, Shape};

/// O que cada posição da dock é.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Botão da Ilhota (abre o lançador).
    Start,
    App,
    /// Divisória entre fixados e abertos.
    Sep,
}

#[derive(Clone, Debug)]
pub struct ViewItem {
    pub kind: Kind,
    pub name: String,
    /// Imagem já carregada no renderizador (`None` = desenha a inicial).
    pub icon: Option<String>,
    /// Quantas janelas abertas (pontinho embaixo).
    pub open: usize,
    /// Pulinho de "abrindo" (0..1 de altura).
    pub hop: f32,
}

/// Tamanhos em px (já com a escala do monitor).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub icon: f32,
    pub gap: f32,
    pub pad: f32,
    pub sep: f32,
    pub mag: f32,
    pub radius: f32,
    /// Distância da borda de baixo da janela até o fundo da dock.
    pub margin: f32,
    pub scale: f32,
}

impl Metrics {
    pub fn from(cfg: &Config, scale: f32) -> Metrics {
        let icon = cfg.dock_icon_size.clamp(24.0, 128.0) * scale;
        Metrics {
            icon,
            gap: (icon * 0.16).max(4.0 * scale),
            pad: (icon * 0.18).max(6.0 * scale),
            sep: 14.0 * scale,
            mag: if cfg.dock_magnify { cfg.dock_magnify_size.clamp(1.0, 2.5) } else { 1.0 },
            radius: cfg.dock_radius.clamp(0.0, 64.0) * scale,
            margin: cfg.dock_margin.clamp(0.0, 200.0) * scale,
            scale,
        }
    }

    /// Altura do fundo da dock.
    pub fn bar_h(&self) -> f32 {
        self.icon + self.pad * 2.0
    }

    /// Altura da janela: fundo + o quanto o ícone cresce + o nome em cima.
    pub fn window_h(&self) -> f32 {
        self.margin + self.bar_h() + self.icon * (self.mag - 1.0) + 34.0 * self.scale + 16.0 * self.scale
    }

    /// Largura da janela para `n` posições (com folga para crescer).
    pub fn window_w(&self, kinds: &[Kind]) -> f32 {
        let base: f32 = kinds.iter().map(|k| self.base_w(*k)).sum::<f32>() + self.gap * kinds.len().saturating_sub(1) as f32;
        base + self.pad * 2.0 + self.icon * (self.mag - 1.0) * 3.2 + 260.0 * self.scale
    }

    fn base_w(&self, k: Kind) -> f32 {
        if k == Kind::Sep { self.sep } else { self.icon }
    }
}

/// Quanto o ícone cresce pela distância até o mouse (1 = normal).
pub fn grow(dist: f32, icon: f32, mag: f32) -> f32 {
    let range = icon * 2.6;
    if mag <= 1.0 || dist >= range {
        return 1.0;
    }
    let k = (dist / range * std::f32::consts::FRAC_PI_2).cos();
    1.0 + (mag - 1.0) * k * k
}

/// Escala de cada posição com o mouse em `mouse_x` (posições sem lupa centradas em `center`).
pub fn targets(kinds: &[Kind], m: &Metrics, center: f32, mouse_x: Option<f32>) -> Vec<f32> {
    let total: f32 = kinds.iter().map(|k| m.base_w(*k)).sum::<f32>() + m.gap * kinds.len().saturating_sub(1) as f32;
    let mut x = center - total / 2.0;
    kinds
        .iter()
        .map(|k| {
            let w = m.base_w(*k);
            let cx = x + w / 2.0;
            x += w + m.gap;
            match (k, mouse_x) {
                (Kind::Sep, _) | (_, None) => 1.0,
                (_, Some(mx)) => grow((mx - cx).abs(), m.icon, m.mag),
            }
        })
        .collect()
}

/// Retângulo de cada posição (já com o tamanho atual) e o fundo da dock.
pub fn layout(kinds: &[Kind], scales: &[f32], m: &Metrics, center: f32, bottom: f32) -> (Vec<Rect>, Rect) {
    let widths: Vec<f32> = kinds.iter().zip(scales).map(|(k, s)| if *k == Kind::Sep { m.sep } else { m.icon * s }).collect();
    let total: f32 = widths.iter().sum::<f32>() + m.gap * kinds.len().saturating_sub(1) as f32;
    let left = center - total / 2.0;
    let bar = Rect::new(left - m.pad, bottom - m.bar_h(), total + m.pad * 2.0, m.bar_h());
    let base_y = bottom - m.pad;
    let mut x = left;
    let rects = widths
        .iter()
        .zip(kinds)
        .map(|(w, k)| {
            let h = if *k == Kind::Sep { m.icon } else { *w };
            let r = Rect::new(x, base_y - h, *w, h);
            x += w + m.gap;
            r
        })
        .collect();
    (rects, bar)
}

/// Posição sob o mouse.
pub fn hit(rects: &[Rect], kinds: &[Kind], x: f32, y: f32, bar: &Rect) -> Option<usize> {
    rects.iter().zip(kinds).position(|(r, k)| *k != Kind::Sep && x >= r.x - 0.5 && x < r.x + r.w + 0.5 && y >= r.y.min(bar.y) && y < bar.y + bar.h)
}

/// Cor fixa (a partir do nome) para o ícone sem imagem.
fn tint(name: &str) -> Color {
    const COLS: [Color; 6] = [[0.36, 0.55, 0.98, 1.0], [0.27, 0.74, 0.56, 1.0], [0.95, 0.58, 0.27, 1.0], [0.86, 0.38, 0.58, 1.0], [0.58, 0.45, 0.92, 1.0], [0.25, 0.66, 0.86, 1.0]];
    let h = name.bytes().fold(5u32, |h, b| h.wrapping_mul(33).wrapping_add(b as u32));
    COLS[(h % COLS.len() as u32) as usize]
}

pub struct Paint<'a> {
    pub items: &'a [ViewItem],
    pub scales: &'a [f32],
    pub hover: Option<usize>,
    pub pressed: Option<usize>,
    pub bg: Color,
    pub fg: Color,
    pub accent: Color,
    pub opacity: f32,
    pub labels: bool,
    /// Deslocamento para baixo (esconder sozinha), em px.
    pub drop: f32,
}

/// Desenha a dock numa janela `w`×`h`. Devolve os retângulos de cada posição e o fundo.
pub fn draw(r: &mut Renderer, m: &Metrics, p: &Paint, w: f32, h: f32, center: f32) -> (Vec<Rect>, Rect) {
    let kinds: Vec<Kind> = p.items.iter().map(|i| i.kind).collect();
    let bottom = h - m.margin + p.drop;
    let (rects, bar) = layout(&kinds, p.scales, m, center, bottom);
    let s = m.scale;
    let _ = w;
    // fundo: sombra suave + vidro escuro no estilo da ilha
    let shape = Shape { rect: bar, top_r: m.radius, bottom_r: m.radius, ear_r: 0.0 };
    r.shadow(&shape, 14.0 * s, 0.32);
    r.fill_shape(&shape, &Fill::Solid([p.bg[0], p.bg[1], p.bg[2], p.opacity]));
    // brilho fino em cima
    r.round_rect(Rect::new(bar.x + m.radius * 0.6, bar.y + 0.5 * s, (bar.w - m.radius * 1.2).max(0.0), 1.0 * s), 0.5 * s, [1.0, 1.0, 1.0, 0.10]);

    for (i, (it, rc)) in p.items.iter().zip(&rects).enumerate() {
        match it.kind {
            Kind::Sep => {
                let x = rc.x + rc.w / 2.0;
                r.round_rect(Rect::new(x - 0.6 * s, bar.y + m.pad * 0.9, 1.2 * s, bar.h - m.pad * 1.8), 0.6 * s, with_alpha(p.fg, 0.22));
            }
            Kind::Start | Kind::App => {
                let press = if p.pressed == Some(i) { 0.92 } else { 1.0 };
                let hop = it.hop * m.icon * 0.45;
                let sz = rc.w * press;
                let ir = Rect::new(rc.x + (rc.w - sz) / 2.0, rc.y + (rc.h - sz) - hop, sz, sz);
                if it.kind == Kind::Start && it.icon.as_deref().is_some_and(|k| r.has_image(k)) {
                    r.draw_image(it.icon.as_deref().unwrap_or(""), ir, 1.0);
                } else if it.kind == Kind::Start {
                    // botão da Ilhota: pílula com a ilha dentro
                    r.round_rect(ir, sz * 0.26, [0.10, 0.10, 0.12, 1.0]);
                    let pill = Rect::new(ir.x + sz * 0.2, ir.y + sz * 0.4, sz * 0.6, sz * 0.2);
                    r.round_rect(pill, pill.h / 2.0, p.accent);
                    r.circle(pill.x + pill.w - pill.h * 0.5, pill.y + pill.h / 2.0, pill.h * 0.28, [0.0, 0.0, 0.0, 0.6]);
                } else {
                    match it.icon.as_deref() {
                        Some(key) if r.has_image(key) => r.draw_image(key, ir, 1.0),
                        _ => {
                            r.round_rect(ir, sz * 0.24, tint(&it.name));
                            let ini: String = it.name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
                            r.text(&ini, ir, sz * 0.46, [1.0, 1.0, 1.0, 1.0], Align::Center, true);
                        }
                    }
                }
                if it.open > 0 {
                    let dy = bar.y + bar.h - m.pad * 0.42;
                    r.circle(rc.x + rc.w / 2.0, dy, 2.0 * s, with_alpha(p.fg, 0.85));
                }
            }
        }
    }

    // nome do app em cima do ícone (como a ilha: pílula escura)
    if let Some(i) = p.hover.filter(|_| p.labels) {
        if let (Some(it), Some(rc)) = (p.items.get(i), rects.get(i)) {
            let name = if it.kind == Kind::Start { "Ilhota" } else { it.name.as_str() };
            let fs = 12.5 * s;
            let tw = r.text_width(name, fs, true) + 24.0 * s;
            let lh = 26.0 * s;
            let cx = rc.x + rc.w / 2.0;
            let lr = Rect::new(cx - tw / 2.0, rc.y - lh - 10.0 * s - it.hop * m.icon * 0.45, tw, lh);
            r.round_rect(lr, lh / 2.0, [p.bg[0], p.bg[1], p.bg[2], 0.92]);
            r.text(name, lr, fs, p.fg, Align::Center, true);
        }
    }
    (rects, bar)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m() -> Metrics {
        Metrics { icon: 48.0, gap: 8.0, pad: 8.0, sep: 14.0, mag: 1.6, radius: 18.0, margin: 8.0, scale: 1.0 }
    }

    #[test]
    fn magnifies_near_mouse() {
        assert_eq!(grow(0.0, 48.0, 1.6), 1.6);
        assert_eq!(grow(500.0, 48.0, 1.6), 1.0);
        assert!(grow(30.0, 48.0, 1.6) > grow(60.0, 48.0, 1.6));
        assert_eq!(grow(0.0, 48.0, 1.0), 1.0);
        let kinds = [Kind::Start, Kind::App, Kind::Sep, Kind::App, Kind::App];
        let m = m();
        // sem mouse: tudo normal
        assert!(targets(&kinds, &m, 500.0, None).iter().all(|s| *s == 1.0));
        // mouse em cima do 2º app: ele é o maior, o vizinho cresce menos, a divisória não
        let (rects, _) = layout(&kinds, &[1.0; 5], &m, 500.0, 100.0);
        let mx = rects[1].x + rects[1].w / 2.0;
        let t = targets(&kinds, &m, 500.0, Some(mx));
        assert!((t[1] - 1.6).abs() < 1e-4);
        assert!(t[0] > 1.0 && t[0] < t[1]);
        assert_eq!(t[2], 1.0);
        // com lupa o fundo fica mais largo e continua centrado
        let (_, bar0) = layout(&kinds, &[1.0; 5], &m, 500.0, 100.0);
        let (r1, bar1) = layout(&kinds, &t, &m, 500.0, 100.0);
        assert!(bar1.w > bar0.w);
        assert!(((bar1.x + bar1.w / 2.0) - 500.0).abs() < 0.01);
        // ícones crescem para cima, a base fica no lugar
        assert!((r1[1].y + r1[1].h - (r1[0].y + r1[0].h)).abs() < 0.01);
        assert!(r1[1].h > r1[3].h);
        // clique acha o ícone e ignora a divisória
        assert_eq!(hit(&r1, &kinds, r1[3].x + 2.0, bar1.y + 5.0, &bar1), Some(3));
        assert_eq!(hit(&r1, &kinds, r1[2].x + 2.0, bar1.y + 5.0, &bar1), None);
        assert!(m.window_h() > m.bar_h() * 1.5);
    }
}
