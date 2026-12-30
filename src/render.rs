//! Tipos do desenho (retângulos, formas, preenchimentos) e o `Renderer` de cada
//! sistema: Direct2D no Windows (`render_d2d.rs`), tiny-skia no Linux
//! (`render_skia.rs`). Os dois têm a mesma interface; `ui.rs` desenha nos dois.

#[cfg(windows)]
#[path = "render_d2d.rs"]
mod imp;
#[cfg(not(windows))]
#[path = "render_skia.rs"]
mod imp;
pub use imp::{Renderer, TextoLayout};
#[cfg(not(windows))]
pub use imp::{carregar_icone, premultiplica};
#[cfg(windows)]
pub use imp::salvar_png;

pub type Color = [f32; 4];

pub fn with_alpha(mut col: Color, a: f32) -> Color {
    col[3] *= a;
    col
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    pub fn inflate(&self, d: f32) -> Rect {
        Rect::new(self.x - d, self.y - d, self.w + d * 2.0, self.h + d * 2.0)
    }
}

/// Forma da ilha: retângulo com raios de cima/baixo e, no modo notch,
/// "orelhas" côncavas que ligam o topo à borda da tela.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub rect: Rect,
    pub top_r: f32,
    pub bottom_r: f32,
    pub ear_r: f32,
}

/// Caractere "falso" que `icon` desenha como a faísca do Claude.
pub const SPARK: char = '\u{F8FF}';

pub enum Fill {
    Solid(Color),
    /// Gradiente radial: cor no centro desbotando até `outer` na borda.
    Radial { cx: f32, cy: f32, rx: f32, ry: f32, inner: Color, outer: Color },
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Raios da faísca do Claude: (ângulo em graus, comprimento relativo).
pub(crate) const SPARK_RAYS: [(f32, f32); 12] = [
    (0.0, 1.0), (31.0, 0.8), (59.0, 0.97), (91.0, 0.85), (121.0, 1.0), (151.0, 0.79),
    (181.0, 0.95), (211.0, 0.87), (240.0, 1.0), (271.0, 0.82), (301.0, 0.96), (331.0, 0.86),
];

/// Camadas da sombra da ilha: (forma, alfa de cada camada), da mais forte à mais leve.
pub(crate) fn sombra_camadas(sh: &Shape, size: f32, opacity: f32) -> impl Iterator<Item = (Shape, f32)> {
    const N: usize = 12;
    let sh = *sh;
    (0..N).map(move |i| {
        let k = (i + 1) as f32 / N as f32;
        let d = size * k;
        let mut s = sh;
        s.rect = sh.rect.inflate(d * 0.6);
        // desce aos poucos: deslocada inteira, sobrava uma faixa dura embaixo da ilha
        s.rect.y += size * 0.25 * k;
        s.rect.h += d * 0.4;
        s.top_r += d * 0.6;
        s.bottom_r += d * 0.6;
        s.ear_r = 0.0;
        (s, opacity * (1.0 - k).powf(1.6) / N as f32 * 2.2)
    })
}

/// Cor predominante de uma capa (pixels RGB 0..1): média ponderada pela saturação, ignorando
/// pretos, brancos e cinzas; sem nada saturado, a média simples. Depois clareia para o fundo escuro.
pub(crate) fn dominante(pixels: impl Iterator<Item = [f32; 3]>) -> Option<Color> {
    let (mut r, mut g, mut b, mut wt) = (0f32, 0f32, 0f32, 0f32);
    let (mut ar, mut ag, mut ab, mut n) = (0f32, 0f32, 0f32, 0f32);
    for [pr, pg, pb] in pixels {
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

pub(crate) fn vivid([r, g, b]: [f32; 3]) -> Color {
    // HSV: garante saturação e brilho mínimos para ler bem sobre preto
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = mx - mn;
    let mut hue = if d == 0.0 {
        0.0
    } else if mx == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    hue *= 60.0;
    let sat = if mx > 0.0 { d / mx } else { 0.0 };
    let (s, v) = if sat < 0.12 { (sat, 0.9) } else { (sat.max(0.45), mx.max(0.88)) };
    let cc = v * s;
    let x = cc * (1.0 - ((hue / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - cc;
    let (r1, g1, b1) = match (hue / 60.0) as i32 {
        0 => (cc, x, 0.0),
        1 => (x, cc, 0.0),
        2 => (0.0, cc, x),
        3 => (0.0, x, cc),
        4 => (x, 0.0, cc),
        _ => (cc, 0.0, x),
    };
    [r1 + m, g1 + m, b1 + m, 1.0]
}

#[cfg(test)]
mod tests {
    use super::vivid;

    #[test]
    fn vivid_brightens_dark_red() {
        let c = vivid([0.4, 0.05, 0.05]);
        assert!(c[0] > 0.85 && c[1] < 0.6 && c[2] < 0.6, "{c:?}");
    }

    #[test]
    fn vivid_keeps_gray_neutral() {
        let c = vivid([0.3, 0.3, 0.3]);
        assert!((c[0] - c[1]).abs() < 0.01 && (c[1] - c[2]).abs() < 0.01);
    }
}
