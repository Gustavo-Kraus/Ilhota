//! As cores e a fonte das Páginas, tiradas do tema da ilha: do fundo e do texto dela saem
//! as superfícies e as bordas, claras ou escuras.

use crate::config::Config;
use crate::render::Color;
use crate::ui::Theme;

/// A tinta que os desenhos guardam no arquivo; na tela ela vira a cor do texto.
pub const TINTA: u32 = 0x1E1E1E;

#[derive(Clone, PartialEq, Debug)]
pub struct Pal {
    pub fundo: Color,
    /// Barra lateral, menus e painéis.
    pub barra: Color,
    pub sobre: Color,
    pub selecionado: Color,
    pub borda: Color,
    pub divisoria: Color,
    pub icone: Color,
    pub texto: Color,
    pub apagado: Color,
    pub destaque: Color,
    /// Botão ligado: o destaque misturado ao fundo.
    pub marcado: Color,
    pub vermelho: Color,
    pub fonte: String,
}

pub const fn rgb(c: u32) -> Color {
    [(c >> 16) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, 1.0]
}

/// `b` por cima de `a`, sempre opaco: a janela não é transparente como a ilha.
fn mix(a: Color, b: Color, t: f32) -> Color {
    let c = |i: usize| a[i] * (1.0 - t) + b[i] * t;
    [c(0), c(1), c(2), 1.0]
}

impl Pal {
    pub fn do_config(cfg: &Config) -> Pal {
        Pal::novo(&Theme::from(cfg), &cfg.font_family)
    }

    /// Um dos temas prontos da ilha, para os testes e as imagens de teste.
    pub fn de_fabrica(nome: &str) -> Pal {
        let t = crate::tema::de_fabrica(nome).unwrap_or_default();
        Pal::do_config(&t.into_iter().fold(Config::default(), |c, (k, v)| crate::settings::set(&c, k, v).unwrap_or(c)))
    }

    fn novo(t: &Theme, fonte: &str) -> Pal {
        let tom = |k| mix(t.bg, t.fg, k);
        Pal {
            fundo: tom(0.0),
            barra: tom(0.05),
            sobre: tom(0.09),
            selecionado: tom(0.14),
            borda: tom(0.17),
            divisoria: tom(0.23),
            icone: tom(0.65),
            texto: tom(1.0),
            apagado: mix(t.bg, t.dim, t.dim[3]),
            destaque: mix(t.bg, t.accent, t.accent[3]),
            marcado: mix(t.bg, t.accent, 0.25),
            vermelho: rgb(0xD44C47),
            fonte: fonte.into(),
        }
    }

    /// Folha branca com tinta preta: o PNG exportado não depende do tema.
    pub fn papel() -> Pal {
        let t = Theme { bg: rgb(0xFFFFFF), fg: rgb(TINTA), dim: rgb(0x9A9AA0), accent: crate::ui::COR_DESTAQUE_PADRAO, track: rgb(0xE6E6EA) };
        Pal::novo(&t, "Segoe UI Variable Text")
    }

    pub fn escuro(&self) -> bool {
        let f = self.fundo;
        0.299 * f[0] + 0.587 * f[1] + 0.114 * f[2] < 0.5
    }

    /// Cor guardada num desenho → cor na tela. No fundo escuro a claridade se inverte e o tom
    /// fica: o preenchimento pastel vira escuro e o texto claro por cima continua legível.
    pub fn no_quadro(&self, cor: u32) -> Color {
        let c = rgb(cor);
        if cor == TINTA {
            return self.texto;
        }
        if !self.escuro() {
            return c;
        }
        let d = 1.0 - c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        [c[0] + d, c[1] + d, c[2] + d, 1.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contraste(a: Color, b: Color) -> f32 {
        let l = |c: Color| {
            let v = |x: f32| if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) };
            0.2126 * v(c[0]) + 0.7152 * v(c[1]) + 0.0722 * v(c[2]) + 0.05
        };
        (l(a) / l(b)).max(l(b) / l(a))
    }

    #[test]
    fn cores_do_desenho_seguem_o_fundo() {
        let (retro, papel) = (Pal::de_fabrica("Retrô"), Pal::papel());
        assert_eq!(retro.fonte, "Consolas");
        // a tinta padrão vira o texto do tema; no papel nada muda
        assert_eq!(retro.no_quadro(TINTA), rgb(0x33FF66));
        for c in [TINTA, 0xFFC9C9, 0x1971C2] {
            assert_eq!(papel.no_quadro(c), rgb(c));
        }
        // fundo escuro: claridade invertida, mesmo tom
        let v = retro.no_quadro(0xFFC9C9);
        assert!(v[0] > v[1] && (v[1] - v[2]).abs() < 1e-5 && v[0] < 0.3, "{v:?}");
    }

    #[test]
    fn todo_tema_de_fabrica_fica_legivel() {
        for nome in crate::tema::nomes() {
            let p = Pal::de_fabrica(nome);
            assert_eq!(p.escuro(), nome != "Claro", "{nome}");
            for f in [p.fundo, p.barra, p.sobre, p.selecionado] {
                assert_eq!(f[3], 1.0);
                assert!(contraste(p.texto, f) > 7.0, "{nome}: texto {}", contraste(p.texto, f));
                assert!(contraste(p.apagado, f) > 3.0, "{nome}: apagado {}", contraste(p.apagado, f));
            }
            // texto dentro das formas pintadas, e traço colorido no fundo
            for f in [0xFFC9C9, 0xB2F2BB, 0xA5D8FF, 0xFFEC99] {
                assert!(contraste(p.texto, p.no_quadro(f)) > 4.5, "{nome} {f:06X}: {}", contraste(p.texto, p.no_quadro(f)));
            }
            for c in [0xE03131, 0x2F9E44, 0x1971C2, 0xF08C00] {
                assert!(contraste(p.no_quadro(c), p.fundo) > 2.0, "{nome} {c:06X}: {}", contraste(p.no_quadro(c), p.fundo));
            }
        }
    }
}
