//! Layout e desenho da ilha. Tudo em pixels físicos (lógico × escala).

use crate::config::{parse_color, Config, Mode};
use crate::media::NowPlaying;
use crate::render::{with_alpha, Align, Color, Fill, Rect, Renderer, Shape};
use crate::stats::Snapshot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Prev,
    TogglePlay,
    Next,
    /// Clique na barra de progresso; a posição vem do x do clique.
    Seek,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsdKind {
    Volume,
    Brightness,
}

pub struct Frame<'a> {
    pub cfg: &'a Config,
    pub theme: &'a Theme,
    /// 0 = fechada, 1 = aberta (pode passar um pouco de 1 no efeito de mola).
    pub progress: f32,
    /// 0 = largura sem música, 1 = largura com música (animado).
    pub media_mix: f32,
    /// Modo auto-ocultar e ponteiro longe: desenha só a faixa invisível de toque.
    pub peek_only: bool,
    pub media: Option<&'a NowPlaying>,
    pub stats: &'a Snapshot,
    pub clock: (u16, u16, u16, u16, u16), // hora, minuto, dia, mês, dia da semana
    pub hovered: Option<Action>,
    /// Deslocamento do título rolando (px); `None` = parado com reticências.
    pub marquee: Option<f32>,
    /// Pop-up de volume/brilho: 0 = oculto, 1 = visível (animado).
    pub osd: f32,
    pub osd_kind: OsdKind,
    pub osd_value: f32,
    pub osd_muted: bool,
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn has_media(cfg: &Config, m: Option<&NowPlaying>) -> bool {
    cfg.modules.media && m.is_some_and(|m| !m.title.is_empty() || m.art.is_some())
}

/// Forma da ilha dentro da janela, para o progresso dado.
pub fn island_shape(cfg: &Config, s: f32, win_w: f32, p: f32, media_mix: f32, osd: f32) -> Shape {
    let cw = lerp(cfg.collapsed_width, cfg.collapsed_media_width, media_mix);
    let cw = lerp(cw, cfg.osd_width.max(cw), osd.clamp(0.0, 1.0));
    let w = lerp(cw, cfg.expanded_width, p) * s;
    let h = lerp(cfg.collapsed_height, cfg.expanded_height, p) * s;
    let r = lerp(cfg.corner_radius, cfg.expanded_corner_radius, p.clamp(0.0, 1.0)) * s;
    let notch = cfg.mode == Mode::Notch;
    let y = if notch { 0.0 } else { cfg.offset_y * s };
    Shape {
        rect: Rect::new(((win_w - w) / 2.0).round(), y, w.round(), h.round()),
        top_r: if notch { 0.0 } else { r },
        bottom_r: r,
        ear_r: if notch { cfg.notch_ear_radius * s } else { 0.0 },
    }
}

/// Área do título na ilha fechada com música.
pub fn collapsed_title_box(isl: Rect, s: f32) -> Rect {
    let pad = (isl.h - 22.0 * s) / 2.0;
    let left = isl.x + pad + 22.0 * s + 10.0 * s;
    let right = isl.x + isl.w - pad - 15.0 * s - 12.0 * s;
    Rect::new(left, isl.y, (right - left).max(0.0), isl.h)
}

pub const COLLAPSED_TITLE_SIZE: f32 = 12.5;
pub const MARQUEE_GAP: f32 = 36.0;

const WEEKDAYS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
const MONTHS: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];

const G_PREV: char = '\u{E892}';
const G_NEXT: char = '\u{E893}';
const G_PLAY: char = '\u{E768}';
const G_PAUSE: char = '\u{E769}';
const G_MUSIC: char = '\u{EC4F}';
const G_PLUG: char = '\u{E83E}';
const G_VOLUME: char = '\u{E767}';
const G_MUTE: char = '\u{E74F}';
const G_BRIGHT: char = '\u{E706}';

fn mmss(secs: f64) -> String {
    let t = secs.max(0.0) as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

/// Desenha um quadro e devolve as áreas clicáveis.
pub fn draw(r: &mut Renderer, f: &Frame) -> Vec<(Rect, Action)> {
    let s = r.scale;
    let cfg = f.cfg;
    let t = f.theme;
    let mut hits = Vec::new();

    if f.peek_only {
        // alfa mínimo: invisível, mas ainda recebe o ponteiro
        let w = cfg.collapsed_width * s;
        r.round_rect(Rect::new((r.width as f32 - w) / 2.0, 0.0, w, 4.0 * s), 0.0, [0.0, 0.0, 0.0, 1.0 / 255.0]);
        return hits;
    }

    let media = f.media.filter(|m| has_media(cfg, Some(m)));
    let art_col = media.and_then(|m| m.art.as_ref().and_then(|b| r.art_color(m.art_id, b)));
    let accent = match art_col {
        Some(c) if cfg.accent_from_art => c,
        _ => t.accent,
    };

    let shape = island_shape(cfg, s, r.width as f32, f.progress, f.media_mix, f.osd);
    let isl = shape.rect;
    r.fill_shape(&shape, &Fill::Solid(t.bg));

    let p = f.progress.clamp(0.0, 1.0);
    let a_closed = (1.0 - p * 2.5).clamp(0.0, 1.0);
    let osd = f.osd.clamp(0.0, 1.0);
    let a_small = a_closed * (1.0 - osd);
    let a_osd = a_closed * osd;
    let a_big = ((p - 0.55) / 0.45).clamp(0.0, 1.0);

    // brilho com a cor da capa, vindo do canto da capa
    if cfg.art_glow && p > 0.0 {
        if let Some(col) = art_col {
            let strength = cfg.art_glow_strength.clamp(0.0, 1.0) * p;
            let cx = isl.x + 18.0 * s + 48.0 * s;
            let cy = isl.y + 18.0 * s + 48.0 * s;
            r.fill_shape(&shape, &Fill::Radial { cx, cy, rx: isl.w * 0.8, ry: isl.h * 1.2, inner: with_alpha(col, strength), outer: with_alpha(col, 0.0) });
        }
    }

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

                // título: rolando (com clip) ou parado com reticências
                let tb = collapsed_title_box(isl, s);
                let fg = with_alpha(t.fg, a_small * f.media_mix.clamp(0.0, 1.0));
                let size = COLLAPSED_TITLE_SIZE * s;
                let label = if m.artist.is_empty() { m.title.clone() } else { format!("{} · {}", m.title, m.artist) };
                if tb.w > 8.0 * s {
                    match f.marquee {
                        Some(off) => {
                            let tw = r.text_width(&label, size, true);
                            r.push_clip(tb);
                            r.text_raw(&label, tb.x - off, tb.y, tb.h, size, fg, true);
                            r.text_raw(&label, tb.x - off + tw + MARQUEE_GAP * s, tb.y, tb.h, size, fg, true);
                            r.pop_clip();
                        }
                        None => r.text(&label, tb, size, fg, Align::Left, true),
                    }
                }

                // três barrinhas estáticas: altas tocando, baixas pausado
                let heights: [f32; 3] = if m.playing { [10.0, 16.0, 7.0] } else { [4.0, 4.0, 4.0] };
                let bw = 3.0 * s;
                let gap = 3.0 * s;
                let x0 = isl.x + isl.w - pad - (bw * 3.0 + gap * 2.0) - 2.0 * s;
                for (i, bh) in heights.iter().enumerate() {
                    let bh = bh * s;
                    let x = x0 + i as f32 * (bw + gap);
                    r.round_rect(Rect::new(x, isl.y + (h - bh) / 2.0, bw, bh), bw / 2.0, with_alpha(accent, a_small));
                }
            }
            None if cfg.modules.clock => {
                let (hh, mm, ..) = f.clock;
                r.text(&format!("{hh:02}:{mm:02}"), isl, 13.0 * s, with_alpha(t.fg, a_small), Align::Center, true);
            }
            None => {}
        }
    }

    // ---------- pop-up de volume / brilho ----------
    if a_osd > 0.0 {
        let h = isl.h;
        let pad = 12.0 * s;
        let glyph = match (f.osd_kind, f.osd_muted) {
            (OsdKind::Volume, true) => G_MUTE,
            (OsdKind::Volume, false) => G_VOLUME,
            (OsdKind::Brightness, _) => G_BRIGHT,
        };
        let fg = with_alpha(t.fg, a_osd);
        r.icon(glyph, Rect::new(isl.x + pad, isl.y, 20.0 * s, h), 14.0 * s, fg);
        let pct_w = 36.0 * s;
        let val = if f.osd_muted { 0.0 } else { f.osd_value.clamp(0.0, 1.0) };
        r.text(&format!("{:.0}", val * 100.0), Rect::new(isl.x + isl.w - pad - pct_w, isl.y, pct_w, h), 12.5 * s, fg, Align::Right, true);
        let bx = isl.x + pad + 20.0 * s + 10.0 * s;
        let bw = (isl.x + isl.w - pad - pct_w - 8.0 * s) - bx;
        let bh = 5.0 * s;
        let by = isl.y + (h - bh) / 2.0;
        if bw > bh {
            r.round_rect(Rect::new(bx, by, bw, bh), bh / 2.0, with_alpha(t.track, a_osd));
            if val > 0.0 {
                r.round_rect(Rect::new(bx, by, (bw * val).max(bh), bh), bh / 2.0, with_alpha(if f.osd_muted { t.dim } else { accent }, a_osd));
            }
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
                let side = body.h.min(96.0 * s);
                let art = Rect::new(body.x, body.y, side, side);
                if let Some(bytes) = &m.art {
                    r.image(m.art_id, bytes, art, 14.0 * s, a_big);
                } else {
                    r.round_rect(art, 14.0 * s, with_alpha(t.track, a_big));
                    r.icon(G_MUSIC, art, 28.0 * s, fg);
                }
                let tx = art.x + side + 14.0 * s;
                let tw = body.x + body.w - tx;
                r.text(&m.title, Rect::new(tx, body.y, tw, 22.0 * s), 15.0 * s, fg, Align::Left, true);
                r.text(&m.artist, Rect::new(tx, body.y + 22.0 * s, tw, 18.0 * s), 12.5 * s, dim, Align::Left, false);

                // progresso: 1:23 ━━━━━━──── 3:45
                if cfg.modules.progress && m.duration > 0.0 {
                    let py = body.y + 46.0 * s;
                    let ph = 14.0 * s;
                    let lw = 34.0 * s;
                    let pos = m.position_now();
                    r.text(&mmss(pos), Rect::new(tx, py, lw, ph), 10.5 * s, dim, Align::Left, false);
                    r.text(&mmss(m.duration), Rect::new(tx + tw - lw, py, lw, ph), 10.5 * s, dim, Align::Right, false);
                    let bar = Rect::new(tx + lw + 4.0 * s, py, tw - lw * 2.0 - 8.0 * s, ph);
                    let hot = f.hovered == Some(Action::Seek);
                    let bh = if hot { 6.0 } else { 4.0 } * s;
                    let by = bar.y + (bar.h - bh) / 2.0;
                    r.round_rect(Rect::new(bar.x, by, bar.w, bh), bh / 2.0, with_alpha(t.track, a_big));
                    let frac = (pos / m.duration).clamp(0.0, 1.0) as f32;
                    r.round_rect(Rect::new(bar.x, by, (bar.w * frac).max(bh), bh), bh / 2.0, with_alpha(accent, a_big));
                    if hot {
                        r.circle(bar.x + bar.w * frac, by + bh / 2.0, 6.0 * s, fg);
                    }
                    if a_big > 0.9 {
                        hits.push((bar.inflate(3.0 * s), Action::Seek));
                    }
                }

                let bsz = 34.0 * s;
                let by = body.y + side - bsz;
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
                    x = meter(r, t, accent, a_big, x, fy, fh, label, val);
                    x += 14.0 * s;
                }
            }
            if cfg.modules.battery {
                if let Some(b) = f.stats.battery {
                    let txt = format!("{}%", b.percent);
                    if b.charging {
                        r.icon(G_PLUG, Rect::new(x, fy, 14.0 * s, fh), 11.0 * s, with_alpha(accent, a_big));
                        x += 16.0 * s;
                    } else {
                        r.text("BAT", Rect::new(x, fy, 28.0 * s, fh), 11.0 * s, dim, Align::Left, true);
                        x += 28.0 * s;
                    }
                    r.text(&txt, Rect::new(x, fy, 40.0 * s, fh), 11.5 * s, fg, Align::Left, false);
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

#[allow(clippy::too_many_arguments)]
fn meter(r: &mut Renderer, t: &Theme, accent: Color, a: f32, x: f32, y: f32, h: f32, label: &str, val: f32) -> f32 {
    let s = r.scale;
    r.text(label, Rect::new(x, y, 30.0 * s, h), 11.0 * s, with_alpha(t.dim, a), Align::Left, true);
    let bx = x + 30.0 * s;
    let bw = 44.0 * s;
    let bh = 5.0 * s;
    let by = y + (h - bh) / 2.0;
    r.round_rect(Rect::new(bx, by, bw, bh), bh / 2.0, with_alpha(t.track, a));
    let fill = (bw * val.clamp(0.0, 1.0)).max(bh);
    let col = if val > 0.85 { [1.0, 0.36, 0.33, 1.0] } else { accent };
    r.round_rect(Rect::new(bx, by, fill, bh), bh / 2.0, with_alpha(col, a));
    let tx = bx + bw + 6.0 * s;
    r.text(&format!("{:.0}%", val * 100.0), Rect::new(tx, y, 36.0 * s, h), 11.5 * s, with_alpha(t.fg, a), Align::Left, false);
    tx + 36.0 * s
}
