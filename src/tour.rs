//! Tour da primeira execução: cartões curtos (rostinho, título, uma frase) no painel da ilha.

use crate::config::Config;
use crate::render::{with_alpha, Align, Rect, Renderer};
use crate::ui::{Action, Theme};

/// Um cartão do tour. `tentar`: mostra o botão "Experimentar".
pub struct Passo {
    pub titulo: &'static str,
    pub texto: String,
    pub tentar: bool,
}

/// "Alt+Space" → "Alt+Espaço"; atalho vazio (desligado) vira um aviso.
fn tecla(h: &str) -> String {
    if h.trim().is_empty() {
        "O atalho (desligado nas configurações)".into()
    } else {
        h.replace("Space", "Espaço")
    }
}

/// Os cartões, na ordem. O da dock só entra se ela estiver ligada.
pub fn passos(cfg: &Config) -> Vec<Passo> {
    let mut v = vec![
        Passo { titulo: "Oi, eu sou a Ilhota", texto: "Clique em mim para abrir; arraste para mudar de lugar.".into(), tentar: false },
        Passo { titulo: "Lançador", texto: format!("{} abre a busca: apps, arquivos, contas e comandos.", tecla(&cfg.launcher_hotkey)), tentar: true },
        Passo { titulo: "Explorador", texto: format!("{} abre o explorador de arquivos, com abas.", tecla(&cfg.explorer_hotkey)), tentar: true },
    ];
    if cfg.dock {
        v.push(Passo { titulo: "Dock", texto: "A barra de apps fica embaixo da tela: clique para abrir.".into(), tentar: false });
    }
    v.push(Passo { titulo: "Configurações", texto: "Abra a ilha e toque na engrenagem. Para rever: digite tour no lançador.".into(), tentar: true });
    v
}

/// Próximo cartão; `None` = acabou (o tour termina).
pub fn seguinte(atual: usize, total: usize) -> Option<usize> {
    (atual + 1 < total).then_some(atual + 1)
}

#[allow(clippy::too_many_arguments)]
pub fn draw(r: &mut Renderer, t: &Theme, accent: [f32; 4], isl: Rect, a: f32, atual: usize, lista: &[Passo], hovered: Option<Action>, live: bool) -> Vec<(Rect, Action)> {
    let s = r.scale;
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let mut hits = Vec::new();
    let Some(p) = lista.get(atual) else { return hits };
    let cx = isl.x + isl.w / 2.0;

    // rostinho feliz, grande
    let rosto = crate::face::View { p: crate::face::Params::of(crate::face::Mood::Happy), blink: 0.0, look: 0.0, bob: 0.0, sky: crate::face::Sky::Clear };
    crate::ui::draw_face(r, t, cx, isl.y + 92.0 * s, s * 4.2, a, &rosto);

    r.text(p.titulo, Rect::new(isl.x, isl.y + 150.0 * s, isl.w, 30.0 * s), 21.0 * s, fg, Align::Center, true);
    r.text(&p.texto, Rect::new(isl.x + 24.0 * s, isl.y + 186.0 * s, isl.w - 48.0 * s, 24.0 * s), 13.5 * s, dim, Align::Center, false);

    // pontinhos de progresso
    let n = lista.len() as f32;
    for i in 0..lista.len() {
        let x = cx + (i as f32 - (n - 1.0) / 2.0) * 14.0 * s;
        r.circle(x, isl.y + 240.0 * s, 3.2 * s, if i == atual { with_alpha(accent, a) } else { with_alpha(t.track, a * 2.0) });
    }

    // botões: Pular · [Experimentar] · Próximo
    let ultimo = seguinte(atual, lista.len()).is_none();
    let mut botoes = vec![("Pular", Action::TourSkip, false)];
    if p.tentar {
        botoes.push(("Experimentar", Action::TourTry, false));
    }
    botoes.push((if ultimo { "Concluir" } else { "Próximo" }, Action::TourNext, true));
    let (bw, bh, gap) = (112.0 * s, 34.0 * s, 10.0 * s);
    let total = botoes.len() as f32 * bw + (botoes.len() as f32 - 1.0) * gap;
    for (i, (nome, act, destaque)) in botoes.into_iter().enumerate() {
        let rect = Rect::new(cx - total / 2.0 + i as f32 * (bw + gap), isl.y + 276.0 * s, bw, bh);
        let hot = hovered == Some(act);
        r.round_rect(rect, bh / 2.0, if destaque { with_alpha(accent, a * if hot { 1.0 } else { 0.9 }) } else { with_alpha(t.track, a * if hot { 2.4 } else { 1.5 }) });
        r.text(nome, rect, 12.5 * s, if destaque { [0.0, 0.0, 0.0, a] } else { fg }, Align::Center, destaque);
        if live {
            hits.push((rect, act));
        }
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avanca_ate_o_fim() {
        assert_eq!(seguinte(0, 5), Some(1));
        assert_eq!(seguinte(3, 5), Some(4));
        assert_eq!(seguinte(4, 5), None);
    }

    #[test]
    fn dock_so_entra_se_ligada() {
        let com = passos(&Config { dock: true, ..Config::default() });
        let sem = passos(&Config { dock: false, ..Config::default() });
        assert_eq!(com.len(), sem.len() + 1);
        assert!(com.iter().any(|p| p.titulo == "Dock") && !sem.iter().any(|p| p.titulo == "Dock"));
    }

    #[test]
    fn atalhos_no_texto() {
        let v = passos(&Config { launcher_hotkey: "Alt+Space".into(), explorer_hotkey: String::new(), ..Config::default() });
        assert!(v[1].texto.starts_with("Alt+Espaço"));
        assert!(v[2].texto.contains("desligado"));
    }
}
