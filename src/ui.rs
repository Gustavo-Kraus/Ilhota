//! Layout e desenho da ilha. Tudo em pixels físicos (lógico × escala).

use crate::config::{parse_color, Config, Mode};
use crate::media::NowPlaying;
use crate::render::{with_alpha, Align, Color, Rect, Renderer};
use crate::stats::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Prev,
    TogglePlay,
    Next,
}

pub struct Theme {
    pub bg: Color,
    pub fg: Color,
    pub dim: Color,
    pub accent: Color,
    pub track: Color,
}

impl Theme {
    pub fn from(cfg: &Config) -> Self {
        Self {
            bg: parse_color(&cfg.colors.background),
            fg: parse_color(&cfg.colors.foreground),
            dim: parse_color(&cfg.colors.secondary),
            accent: parse_color(&cfg.colors.accent),
            track: parse_color(&cfg.colors.track),
        }
    }
}

pub struct Frame<'a> {
    pub cfg: &'a Config,
    pub theme: &'a Theme,
    /// 0 = fechada, 1 = aberta (pode passar um pouco de 1 no efeito de mola).
    pub progress: f32,
    /// Modo auto-ocultar e ponteiro longe: desenha só a faixa invisível de toque.
    pub peek_only: bool,
    pub media: Option<&'a NowPlaying>,
    pub stats: &'a Snapshot,
    pub clock: (u16, u16, u16, u16, u16), // hora, minuto, dia, mês, dia da semana
    pub hovered: Option<Action>,
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Retângulo da ilha dentro da janela, para o progresso dado.
pub fn island_rect(cfg: &Config, s: f32, win_w: f32, p: f32) -> (Rect, f32) {
    let w = lerp(cfg.collapsed_width, cfg.expanded_width, p) * s;
    let h = lerp(cfg.collapsed_height, cfg.expanded_height, p) * s;
    let r = lerp(cfg.corner_radius, cfg.expanded_corner_radius, p.clamp(0.0, 1.0)) * s;
    let y = if cfg.mode == Mode::Island { cfg.offset_y * s } else { 0.0 };
    (Rect::new(((win_w - w) / 2.0).round(), y, w.round(), h.round()), r)
}

const WEEKDAYS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
const MONTHS: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];

const G_PREV: char = '\u{E892}';
const G_NEXT: char = '\u{E893}';
const G_PLAY: char = '\u{E768}';
const G_PAUSE: char = '\u{E769}';
const G_MUSIC: char = '\u{EC4F}';
const G_PLUG: char = '\u{E83E}';

/// Desenha um quadro e devolve as áreas clicáveis.
pub fn draw(r: &mut Renderer, f: &Frame) -> Vec<(Rect, Action)> {
    let s = r.scale;
    let cfg = f.cfg;
    let t = f.theme;
    let mut hits = Vec::new();

    if f.peek_only {
        // alfa mínimo: invisível, mas ainda recebe o ponteiro
        let w = cfg.collapsed_width * s;
        r.round_rect(Rect::new((r.width as f32 - w) / 2.0, 0.0, w, 4.0 * s), 0.0, 0.0, [0.0, 0.0, 0.0, 1.0 / 255.0]);
        return hits;
    }

    let (isl, rad) = island_rect(cfg, s, r.width as f32, f.progress);
    let top_r = if cfg.mode == Mode::Notch { 0.0 } else { rad };
    r.round_rect(isl, top_r, rad, t.bg);

    let p = f.progress.clamp(0.0, 1.0);
    let a_small = (1.0 - p * 2.5).clamp(0.0, 1.0);
    let a_big = ((p - 0.55) / 0.45).clamp(0.0, 1.0);
    let media = f.media.filter(|_| cfg.modules.media).filter(|m| !m.title.is_empty() || m.art.is_some());

    // ---------- fechada ----------
    if a_small > 0.0 {
        let h = isl.h;
        let pad = (h - 22.0 * s) / 2.0;
        match media {
            Some(m) => {
                let art = Rect::new(isl.x + pad, isl.y + pad, 22.0 * s, 22.0 * s);
                if let Some(bytes) = &m.art {
                    r.image(m.art_id, bytes, art, 6.0 * s, a_small);
                } else {
                    r.icon(G_MUSIC, art, 13.0 * s, with_alpha(t.fg, a_small));
                }
                // três barrinhas estáticas: altas tocando, baixas pausado
                let heights: [f32; 3] = if m.playing { [10.0, 16.0, 7.0] } else { [4.0, 4.0, 4.0] };
                let bw = 3.0 * s;
                let gap = 3.0 * s;
                let x0 = isl.x + isl.w - pad - (bw * 3.0 + gap * 2.0) - 2.0 * s;
                for (i, bh) in heights.iter().enumerate() {
                    let bh = bh * s;
                    let x = x0 + i as f32 * (bw + gap);
                    r.round_rect(Rect::new(x, isl.y + (h - bh) / 2.0, bw, bh), bw / 2.0, bw / 2.0, with_alpha(t.accent, a_small));
                }
            }
            None if cfg.modules.clock => {
                let (hh, mm, ..) = f.clock;
                r.text(&format!("{hh:02}:{mm:02}"), isl, 13.0 * s, with_alpha(t.fg, a_small), Align::Center, true);
            }
            None => {}
        }
    }

    // ---------- aberta ----------
    if a_big > 0.0 {
        let pad = 18.0 * s;
        let fg = with_alpha(t.fg, a_big);
        let dim = with_alpha(t.dim, a_big);
        let footer_h = if cfg.modules.system || cfg.modules.battery || cfg.modules.clock { 30.0 * s } else { 0.0 };
        let body = Rect::new(isl.x + pad, isl.y + pad, isl.w - pad * 2.0, isl.h - pad * 2.0 - footer_h);

        match media {
            Some(m) => {
                let side = body.h.min(84.0 * s);
                let art = Rect::new(body.x, body.y, side, side);
                if let Some(bytes) = &m.art {
                    r.image(m.art_id, bytes, art, 14.0 * s, a_big);
                } else {
                    r.round_rect(art, 14.0 * s, 14.0 * s, with_alpha(t.track, a_big));
                    r.icon(G_MUSIC, art, 28.0 * s, fg);
                }
                let tx = art.x + side + 14.0 * s;
                let tw = body.x + body.w - tx;
                r.text(&m.title, Rect::new(tx, body.y, tw, 22.0 * s), 15.0 * s, fg, Align::Left, true);
                r.text(&m.artist, Rect::new(tx, body.y + 22.0 * s, tw, 18.0 * s), 12.5 * s, dim, Align::Left, false);

                let by = body.y + side - 34.0 * s;
                let bsz = 34.0 * s;
                let center = tx + tw / 2.0;
                let btns = [
                    (Action::Prev, G_PREV, center - bsz * 1.6),
                    (Action::TogglePlay, if m.playing { G_PAUSE } else { G_PLAY }, center),
                    (Action::Next, G_NEXT, center + bsz * 1.6),
                ];
                for (act, glyph, cx) in btns {
                    let br = Rect::new(cx - bsz / 2.0, by, bsz, bsz);
                    if f.hovered == Some(act) {
                        r.circle(cx, by + bsz / 2.0, bsz / 2.0, with_alpha(t.track, a_big));
                    }
                    let gs = if act == Action::TogglePlay { 20.0 } else { 15.0 } * s;
                    r.icon(glyph, br, gs, fg);
                    if a_big > 0.9 {
                        hits.push((br, act));
                    }
                }
            }
            None => {
                let (hh, mm, d, mo, wd) = f.clock;
                r.text(&format!("{hh:02}:{mm:02}"), Rect::new(body.x, body.y, body.w, body.h * 0.62), 40.0 * s, fg, Align::Center, true);
                let date = format!("{}, {} de {}", WEEKDAYS[wd as usize % 7], d, MONTHS[(mo as usize + 11) % 12]);
                r.text(&date, Rect::new(body.x, body.y + body.h * 0.62, body.w, body.h * 0.38), 13.0 * s, dim, Align::Center, false);
            }
        }

        // rodapé: CPU, RAM, bateria, hora
        if footer_h > 0.0 {
            let fy = isl.y + isl.h - pad - footer_h + 8.0 * s;
            let fh = footer_h - 8.0 * s;
            let mut x = body.x;
            if cfg.modules.system {
                for (label, val) in [("CPU", f.stats.cpu), ("RAM", f.stats.ram)] {
                    x = meter(r, t, a_big, x, fy, fh, label, val);
                    x += 14.0 * s;
                }
            }
            if cfg.modules.battery {
                if let Some(b) = f.stats.battery {
                    let txt = format!("{}%", b.percent);
                    let w = 40.0 * s;
                    if b.charging {
                        r.icon(G_PLUG, Rect::new(x, fy, 14.0 * s, fh), 11.0 * s, with_alpha(t.accent, a_big));
                        x += 16.0 * s;
                    } else {
                        r.text("BAT", Rect::new(x, fy, 28.0 * s, fh), 11.0 * s, dim, Align::Left, true);
                        x += 28.0 * s;
                    }
                    r.text(&txt, Rect::new(x, fy, w, fh), 11.5 * s, fg, Align::Left, false);
                }
            }
            if cfg.modules.clock && media.is_some() {
                let (hh, mm, ..) = f.clock;
                let w = 60.0 * s;
                r.text(&format!("{hh:02}:{mm:02}"), Rect::new(body.x + body.w - w, fy, w, fh), 12.0 * s, fg, Align::Right, true);
            }
        }
    }

    hits
}

fn meter(r: &mut Renderer, t: &Theme, a: f32, x: f32, y: f32, h: f32, label: &str, val: f32) -> f32 {
    let s = r.scale;
    r.text(label, Rect::new(x, y, 30.0 * s, h), 11.0 * s, with_alpha(t.dim, a), Align::Left, true);
    let bx = x + 30.0 * s;
    let bw = 44.0 * s;
    let bh = 5.0 * s;
    let by = y + (h - bh) / 2.0;
    r.round_rect(Rect::new(bx, by, bw, bh), bh / 2.0, bh / 2.0, with_alpha(t.track, a));
    let fill = (bw * val.clamp(0.0, 1.0)).max(bh);
    let col = if val > 0.85 { [1.0, 0.36, 0.33, 1.0] } else { t.accent };
    r.round_rect(Rect::new(bx, by, fill, bh), bh / 2.0, bh / 2.0, with_alpha(col, a));
    let tx = bx + bw + 6.0 * s;
    r.text(&format!("{:.0}%", val * 100.0), Rect::new(tx, y, 36.0 * s, h), 11.5 * s, with_alpha(t.fg, a), Align::Left, false);
    tx + 36.0 * s
}
