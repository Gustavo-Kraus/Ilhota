//! Ícones dos botões da própria Ilhota na dock, desenhados em código numa grade de 100×100: sem
//! fundo, na cor do texto da dock (branco; escuro no tema claro) e um só detalhe no azul da ilhota.

use super::Kind;
use crate::render::{with_alpha, Color, Rect, Renderer};

const AZUL: Color = [0.353, 0.784, 0.980, 1.0];

struct Folha<'a> {
    r: &'a mut Renderer,
    x: f32,
    y: f32,
    /// Pixels por unidade da grade.
    k: f32,
    a: f32,
}

impl Folha<'_> {
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.k, self.y + y * self.k)
    }

    fn caixa(&mut self, x: f32, y: f32, w: f32, h: f32, raio: f32, c: Color) {
        let (px, py) = self.p(x, y);
        self.r.round_rect(Rect::new(px, py, w * self.k, h * self.k), raio * self.k, with_alpha(c, self.a));
    }

    fn bola(&mut self, x: f32, y: f32, raio: f32, c: Color) {
        let (px, py) = self.p(x, y);
        self.r.circle(px, py, raio * self.k, with_alpha(c, self.a));
    }
}

/// Desenha o ícone de `kind` em `ir`, na cor `forma`, com os detalhes de dentro em `fundo` (a cor da
/// dock). `false` = esse botão não tem ícone aqui.
pub fn desenhar(r: &mut Renderer, kind: Kind, ir: Rect, alpha: f32, forma: Color, fundo: Color) -> bool {
    let forma = [forma[0], forma[1], forma[2], 1.0];
    // no tema vidro o fundo e o texto são brancos: o detalhe sumiria
    let fundo = if fundo[..3] == forma[..3] { [0.07, 0.07, 0.08, 1.0] } else { [fundo[0], fundo[1], fundo[2], 1.0] };
    let mut f = Folha { r, x: ir.x, y: ir.y, k: ir.w / 100.0, a: alpha };
    match kind {
        // lupa
        Kind::Start => {
            let (de, meio, ate) = (f.p(65.0, 65.0), f.p(74.0, 74.0), f.p(83.0, 83.0));
            f.r.stroke_curve(de, meio, ate, 13.0 * f.k, with_alpha(AZUL, f.a));
            f.bola(83.0, 83.0, 6.5, AZUL);
            let aro: Vec<_> = (0..64)
                .map(|i| {
                    let (s, c) = (i as f32 / 64.0 * std::f32::consts::TAU).sin_cos();
                    f.p(42.0 + 26.0 * c, 42.0 + 26.0 * s)
                })
                .collect();
            f.r.stroke_poly(&aro, true, 12.0 * f.k, with_alpha(forma, f.a), 0);
        }
        // folha
        Kind::Paginas => {
            f.caixa(20.0, 11.0, 60.0, 78.0, 13.0, forma);
            f.caixa(32.0, 30.0, 36.0, 8.0, 4.0, fundo);
            f.caixa(32.0, 46.0, 36.0, 8.0, 4.0, fundo);
            f.caixa(32.0, 62.0, 20.0, 8.0, 4.0, AZUL);
        }
        // paisagem
        Kind::Papeis => {
            f.caixa(9.0, 18.0, 82.0, 64.0, 14.0, forma);
            let morro = [f.p(25.0, 67.0), f.p(41.0, 47.0), f.p(57.0, 67.0)];
            // o traço por cima arredonda as pontas
            f.r.fill_poly(&morro, with_alpha(fundo, f.a));
            f.r.stroke_poly(&morro, true, 8.0 * f.k, with_alpha(fundo, f.a), 0);
            f.bola(69.0, 39.0, 8.5, AZUL);
        }
        // barras de uso
        Kind::Tasks => {
            f.caixa(16.0, 50.0, 17.0, 36.0, 8.5, forma);
            f.caixa(41.5, 14.0, 17.0, 72.0, 8.5, AZUL);
            f.caixa(67.0, 33.0, 17.0, 53.0, 8.5, forma);
        }
        _ => return false,
    }
    true
}
