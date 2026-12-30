//! Dock da Ilhota: barra de apps flutuante embaixo, no centro, com cantos
//! arredondados, fundo translúcido e ícones que crescem perto do mouse.
//! Aqui fica a parte comum (conta do tamanho de cada ícone e o desenho); a
//! janela, os apps abertos e os cliques ficam em `dock_win.rs` (Windows) e `dock_linux/` (KDE Plasma).

use crate::config::Config;
use crate::render::{with_alpha, Align, Color, Fill, Rect, Renderer, Shape};
use std::path::{Path, PathBuf};

/// O que cada posição da dock é.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Botão da Ilhota (abre o lançador).
    Start,
    /// Botão do explorador de arquivos da Ilhota.
    Files,
    App,
    /// Divisória entre fixados e abertos.
    Sep,
    /// Lixeira (soltar arquivos manda para ela).
    Trash,
    /// Botão das Páginas.
    Paginas,
    /// Botão dos Papéis de parede.
    Papeis,
    /// Botão da bandeja (seta para cima).
    Tray,
    /// Botão do gerenciador de tarefas.
    Tasks,
    /// Bateria do notebook (no Windows ela fica no relógio).
    #[cfg_attr(windows, allow(dead_code))]
    Battery,
    /// Relógio (e bateria).
    Clock,
    /// Espaço vazio entre fixados (o usuário põe).
    Space,
    /// Mostrar a área de trabalho (tira fina no fim).
    Desktop,
}

#[derive(Clone, Debug)]
pub struct ViewItem {
    pub kind: Kind,
    pub name: String,
    /// Imagem já carregada no renderizador (`None` = desenha a inicial).
    pub icon: Option<String>,
    /// Quantas janelas abertas (pontinho embaixo).
    pub open: usize,
    /// Pulinho de "abrindo" / "olha aqui" (0..1 de altura).
    pub hop: f32,
    /// 0..1: entrando (cresce do nada) ou saindo (encolhe até sumir).
    pub appear: f32,
    /// É o app com a janela em primeiro plano.
    pub focused: bool,
    /// Notificações pendentes (bolinha vermelha).
    pub badge: u32,
    /// Barrinha embaixo do ícone: `Some(None)` = andando sem total.
    pub progress: Option<Option<f32>>,
    /// Capa da música no lugar do ícone, girada este ângulo (rad).
    pub cover: Option<f32>,
    /// Grupo: ícones dos apps dentro (2×2).
    pub minis: Vec<String>,
    /// Texto do relógio ("18:42\nqui, 4 dez").
    pub text: String,
    /// Peso do app (CPU/memória) 0..1; 0 = sem anel.
    pub load: f32,
    /// Janela não responde.
    pub hung: bool,
    /// Usando microfone (1) e/ou câmera (2).
    pub privacy: u8,
    /// Pilha: miniatura do arquivo mais novo.
    pub overlay: Option<String>,
    /// Deixa o lugar do ícone vazio (quem chama desenha depois).
    pub oculto: bool,
}

impl ViewItem {
    pub fn new(kind: Kind, name: &str, icon: Option<String>) -> ViewItem {
        ViewItem { kind, name: name.to_string(), icon, open: 0, hop: 0.0, appear: 1.0, focused: false, badge: 0, progress: None, cover: None, minis: Vec::new(), text: String::new(), load: 0.0, hung: false, privacy: 0, overlay: None, oculto: false }
    }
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
        self.margin + self.bar_h() + self.icon * (self.mag - 1.0) + 46.0 * self.scale + 16.0 * self.scale
    }

    /// Largura da janela para `n` posições (com folga para crescer).
    pub fn window_w(&self, kinds: &[Kind]) -> f32 {
        let base: f32 = kinds.iter().map(|k| self.base_w(*k)).sum::<f32>() + self.gap * kinds.len().saturating_sub(1) as f32;
        base + self.pad * 2.0 + self.icon * (self.mag - 1.0) * 3.2 + 260.0 * self.scale
    }

    pub fn base_w(&self, k: Kind) -> f32 {
        match k {
            Kind::Sep => self.sep,
            Kind::Clock => self.icon * 1.75,
            Kind::Battery => self.icon * 1.3,
            Kind::Tray => self.icon * 0.5,
            Kind::Tasks | Kind::Paginas | Kind::Papeis => self.icon * 0.6,
            Kind::Space => self.icon * 0.5,
            Kind::Desktop => self.icon * 0.28,
            _ => self.icon,
        }
    }

    /// Menor (`k` < 1) para caber na tela.
    pub fn shrink(&self, k: f32) -> Metrics {
        let k = k.clamp(0.4, 1.0);
        Metrics { icon: self.icon * k, gap: self.gap * k, pad: self.pad * k, ..*self }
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
                (Kind::Sep | Kind::Clock | Kind::Battery | Kind::Tray | Kind::Tasks | Kind::Paginas | Kind::Papeis | Kind::Space | Kind::Desktop, _) | (_, None) => 1.0,
                (_, Some(mx)) => grow((mx - cx).abs(), m.icon, m.mag),
            }
        })
        .collect()
}

/// Retângulo de cada posição (já com o tamanho atual) e o fundo da dock.
/// `scales` já inclui o `appear` (entrando/saindo); `appear` encolhe também o espaço entre eles.
pub fn layout(kinds: &[Kind], scales: &[f32], m: &Metrics, center: f32, bottom: f32) -> (Vec<Rect>, Rect) {
    layout_a(kinds, scales, &vec![1.0; kinds.len()], m, center, bottom)
}

pub fn layout_a(kinds: &[Kind], scales: &[f32], appear: &[f32], m: &Metrics, center: f32, bottom: f32) -> (Vec<Rect>, Rect) {
    let a = |i: usize| appear.get(i).copied().unwrap_or(1.0).clamp(0.0, 1.0);
    let widths: Vec<f32> = kinds
        .iter()
        .zip(scales)
        .enumerate()
        .map(|(i, (k, s))| match k {
            Kind::Sep => m.sep * a(i),
            Kind::Clock | Kind::Battery | Kind::Tray | Kind::Tasks | Kind::Paginas | Kind::Papeis | Kind::Space | Kind::Desktop => m.base_w(*k) * a(i),
            _ => m.icon * s,
        })
        .collect();
    // a mesma folga que o laço de posições usa: entre um item e o próximo (a do último não conta)
    let n_gap: f32 = (0..kinds.len().saturating_sub(1)).map(a).sum();
    let total: f32 = widths.iter().sum::<f32>() + m.gap * n_gap;
    let left = center - total / 2.0;
    let bar = Rect::new(left - m.pad, bottom - m.bar_h(), total + m.pad * 2.0, m.bar_h());
    let base_y = bottom - m.pad;
    let mut x = left;
    let rects = widths
        .iter()
        .zip(kinds)
        .enumerate()
        .map(|(i, (w, k))| {
            let h = if matches!(k, Kind::Sep | Kind::Clock | Kind::Battery | Kind::Tray | Kind::Tasks | Kind::Paginas | Kind::Papeis | Kind::Space | Kind::Desktop) { m.icon } else { *w };
            let r = Rect::new(x, base_y - h, *w, h);
            x += w + m.gap * a(i);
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
    /// Brilho da linha fina em cima (o tema vidro usa mais).
    pub highlight: f32,
    pub labels: bool,
    /// Deslocamento para baixo (esconder sozinha), em px.
    pub drop: f32,
    /// Capa da música (id, bytes) para o ícone com `cover`.
    pub art: Option<(u64, &'a [u8])>,
    /// Arrastando a posição `i` com o mouse em (x, y); `true` = fora (vai desafixar).
    pub drag: Option<(usize, f32, f32, bool)>,
    /// Arquivo sendo arrastado em cima desta posição.
    pub file_over: Option<usize>,
    /// Segundos correndo (barra sem total anda).
    pub phase: f32,
    /// Reflexo dos ícones na base.
    pub reflect: bool,
    /// Mini player em cima da posição `i`: (i, tocando, música).
    pub player: Option<(usize, bool, &'a str)>,
}

/// Mini player em cima do ícone: a pílula e os botões ⏮ ⏯ ⏭.
pub fn player_rects(rc: Rect, s: f32, win_w: f32) -> (Rect, [Rect; 3]) {
    let bw = 34.0 * s;
    let title = 150.0 * s;
    let h = 38.0 * s;
    let w = title + bw * 3.0 + 18.0 * s;
    let x = (rc.x + rc.w / 2.0 - w / 2.0).clamp(4.0 * s, (win_w - w - 4.0 * s).max(4.0 * s));
    let y = rc.y - h - 10.0 * s;
    let pill = Rect::new(x, y, w, h);
    let bx = x + title + 10.0 * s;
    let b = |i: f32| Rect::new(bx + i * bw, y + (h - bw) / 2.0, bw, bw);
    (pill, [b(0.0), b(1.0), b(2.0)])
}

const RED: Color = [0.93, 0.26, 0.24, 1.0];

/// Um ícone (botão, app, capa) dentro de `ir`.
pub fn draw_icon(r: &mut Renderer, p: &Paint, it: &ViewItem, ir: Rect, alpha: f32) {
    let sz = ir.w;
    if sz < 1.0 || alpha <= 0.01 {
        return;
    }
    if it.kind == Kind::Files {
        draw_files_logo(r, ir, alpha);
        return;
    }
    if it.kind == Kind::Start {
        if it.icon.as_deref().is_some_and(|k| r.has_image(k)) {
            r.draw_image(it.icon.as_deref().unwrap_or(""), ir, alpha);
        } else {
            // botão da Ilhota: pílula com a ilha dentro
            r.round_rect(ir, sz * 0.26, [0.10, 0.10, 0.12, alpha]);
            let pill = Rect::new(ir.x + sz * 0.2, ir.y + sz * 0.4, sz * 0.6, sz * 0.2);
            r.round_rect(pill, pill.h / 2.0, with_alpha(p.accent, alpha));
            r.circle(pill.x + pill.w - pill.h * 0.5, pill.y + pill.h / 2.0, pill.h * 0.28, [0.0, 0.0, 0.0, 0.6 * alpha]);
        }
        return;
    }
    if !it.minis.is_empty() {
        // grupo: quadradinho com até 4 ícones dentro
        r.round_rect(ir, sz * 0.24, with_alpha(p.fg, 0.16 * alpha));
        let g = sz * 0.08;
        let cell = (sz - g * 3.0) / 2.0;
        for (k, key) in it.minis.iter().take(4).enumerate() {
            let cr = Rect::new(ir.x + g + (k % 2) as f32 * (cell + g), ir.y + g + (k / 2) as f32 * (cell + g), cell, cell);
            if r.has_image(key) {
                r.draw_image(key, cr, alpha);
            } else {
                r.round_rect(cr, cell * 0.25, with_alpha(tint(key), alpha));
            }
        }
        return;
    }
    let has_icon = it.icon.as_deref().is_some_and(|k| r.has_image(k));
    match (it.cover, p.art) {
        (Some(angle), Some((id, bytes))) => {
            // disco: capa redonda girando, furinho no meio, o ícone do app pequeno no canto
            let (cx, cy) = (ir.x + sz / 2.0, ir.y + sz / 2.0);
            r.circle(cx, cy, sz * 0.5, [0.0, 0.0, 0.0, 0.35 * alpha]);
            r.image_spin(id, bytes, cx, cy, sz * 0.48, angle, alpha);
            r.circle(cx, cy, sz * 0.12, [0.0, 0.0, 0.0, 0.45 * alpha]);
            r.circle(cx, cy, sz * 0.055, [0.92, 0.92, 0.94, 0.9 * alpha]);
            if has_icon {
                let k = sz * 0.42;
                r.draw_image(it.icon.as_deref().unwrap_or(""), Rect::new(ir.x + sz - k * 0.92, ir.y + sz - k * 0.92, k, k), alpha);
            }
        }
        _ if has_icon => r.draw_image(it.icon.as_deref().unwrap_or(""), ir, alpha),
        _ => {
            r.round_rect(ir, sz * 0.24, with_alpha(tint(&it.name), alpha));
            let ini: String = it.name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "?".into());
            r.text(&ini, ir, sz * 0.46, [1.0, 1.0, 1.0, alpha], Align::Center, true);
        }
    }
    // pilha: o arquivo mais novo por cima da pasta
    if let Some(k) = it.overlay.as_deref().filter(|k| r.has_image(k)) {
        let o = sz * 0.56;
        let or = Rect::new(ir.x + sz - o - sz * 0.02, ir.y + sz - o - sz * 0.04, o, o);
        let b = (sz * 0.035).max(1.0);
        r.round_rect(Rect::new(or.x - b, or.y - b, or.w + b * 2.0, or.h + b * 2.0), sz * 0.08, [1.0, 1.0, 1.0, 0.95 * alpha]);
        r.draw_image(k, or, alpha);
    }
    // não responde: apagado com um aviso amarelo
    if it.hung {
        r.round_rect(ir, sz * 0.24, [0.15, 0.15, 0.17, 0.55 * alpha]);
        let rad = sz * 0.16;
        let (cx, cy) = (ir.x + sz / 2.0, ir.y + sz / 2.0);
        r.circle(cx, cy, rad, [0.98, 0.78, 0.22, alpha]);
        r.text("!", Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0), rad * 1.4, [0.1, 0.1, 0.1, alpha], Align::Center, true);
    }
    // anel de peso (CPU/memória) em volta
    if it.load > 0.0 {
        let s = sz / 48.0;
        let (cx, cy) = (ir.x + sz / 2.0, ir.y + sz / 2.0);
        let rad = sz * 0.5 + 3.0 * s;
        let col = if it.load > 0.75 { [0.95, 0.30, 0.25, 0.95 * alpha] } else { [0.98, 0.62, 0.20, 0.95 * alpha] };
        arc(r, cx, cy, rad, 0.0, it.load.clamp(0.05, 1.0) * std::f32::consts::TAU, 2.4 * s, col);
    }
    // câmera (verde) / microfone (laranja), como no Windows e no celular
    if it.privacy != 0 {
        let rad = (sz * 0.075).max(3.0);
        let mut x = ir.x + rad * 1.1;
        let y = ir.y + rad * 1.1;
        for (bit, col) in [(2u8, [0.22, 0.80, 0.40, 1.0]), (1u8, [0.98, 0.58, 0.12, 1.0])] {
            if it.privacy & bit != 0 {
                r.circle(x, y, rad + 1.2, [0.0, 0.0, 0.0, 0.35 * alpha]);
                r.circle(x, y, rad, with_alpha(col, alpha));
                x += rad * 2.6;
            }
        }
    }
    // barrinha de progresso (por cima da parte de baixo do ícone)
    if let Some(pr) = it.progress {
        let s = sz / 48.0;
        let bh = (sz * 0.1).max(4.0 * s);
        let br = Rect::new(ir.x + sz * 0.1, ir.y + sz - bh - sz * 0.04, sz * 0.8, bh);
        r.round_rect(Rect::new(br.x - 1.0 * s, br.y - 1.0 * s, br.w + 2.0 * s, br.h + 2.0 * s), (bh + 2.0 * s) / 2.0, [0.0, 0.0, 0.0, 0.55 * alpha]);
        let fill = [0.30, 0.78, 0.45, alpha];
        match pr {
            Some(f) => {
                let w = (br.w * f.clamp(0.0, 1.0)).max(bh);
                r.round_rect(Rect::new(br.x, br.y, w, br.h), bh / 2.0, fill);
            }
            None => {
                // sem total: um pedaço andando de um lado para o outro
                let seg = br.w * 0.38;
                let t = (p.phase * 0.9).fract();
                let x = br.x + (br.w - seg) * (0.5 - 0.5 * (t * std::f32::consts::TAU).cos());
                r.round_rect(Rect::new(x, br.y, seg, br.h), bh / 2.0, fill);
            }
        }
    }
    // bolinha vermelha com o número
    if it.badge > 0 {
        let rad = (sz * 0.17).max(7.0);
        let txt = if it.badge > 9 { "9+".to_string() } else { it.badge.to_string() };
        let (cx, cy) = (ir.x + sz - rad * 0.55, ir.y + rad * 0.55);
        let w = if txt.len() > 1 { rad * 2.6 } else { rad * 2.0 };
        r.round_rect(Rect::new(cx - w / 2.0 - 1.5, cy - rad - 1.5, w + 3.0, rad * 2.0 + 3.0), rad + 1.5, [0.0, 0.0, 0.0, 0.25 * alpha]);
        r.round_rect(Rect::new(cx - w / 2.0, cy - rad, w, rad * 2.0), rad, with_alpha(RED, alpha));
        r.text(&txt, Rect::new(cx - w / 2.0, cy - rad, w, rad * 2.0), rad * 1.15, [1.0, 1.0, 1.0, alpha], Align::Center, true);
    }
}

/// Logo do explorador da Ilhota: pasta âmbar num quadrado escuro, com a
/// pílula da ilha na frente (irmão do logo da Ilhota, que fica para a busca).
pub fn draw_files_logo(r: &mut Renderer, ir: Rect, alpha: f32) {
    let sz = ir.w;
    // fundo: azul-noite, cantos como os ícones do Windows
    r.round_rect(ir, sz * 0.24, [0.10, 0.13, 0.22, alpha]);
    r.round_rect(Rect::new(ir.x, ir.y, sz, sz * 0.5), sz * 0.24, [0.14, 0.19, 0.32, alpha]);
    r.round_rect(Rect::new(ir.x, ir.y + sz * 0.26, sz, sz * 0.3), 0.0, [0.12, 0.16, 0.27, alpha]);
    // pasta: aba atrás e frente
    let (fx, fw) = (ir.x + sz * 0.17, sz * 0.66);
    r.round_rect(Rect::new(fx, ir.y + sz * 0.26, fw * 0.42, sz * 0.16), sz * 0.05, [0.93, 0.62, 0.14, alpha]);
    r.round_rect(Rect::new(fx, ir.y + sz * 0.32, fw, sz * 0.40), sz * 0.07, [0.93, 0.62, 0.14, alpha]);
    let front = Rect::new(fx, ir.y + sz * 0.39, fw, sz * 0.36);
    r.round_rect(front, sz * 0.07, [1.0, 0.78, 0.30, alpha]);
    // a ilha: pílula escura com a luzinha azul
    let pill = Rect::new(front.x + fw * 0.24, front.y + front.h * 0.36, fw * 0.52, front.h * 0.28);
    r.round_rect(pill, pill.h / 2.0, [0.08, 0.08, 0.10, 0.92 * alpha]);
    r.circle(pill.x + pill.w - pill.h * 0.5, pill.y + pill.h / 2.0, pill.h * 0.26, [0.36, 0.72, 1.0, alpha]);
}

/// Arco de círculo (começa em cima, sentido horário), em pedaços de curva.
fn arc(r: &mut Renderer, cx: f32, cy: f32, rad: f32, a0: f32, a1: f32, w: f32, col: Color) {
    let steps = ((a1 - a0).abs() / 0.5).ceil().max(1.0) as usize;
    let pt = |a: f32, k: f32| (cx + rad * k * a.sin(), cy - rad * k * a.cos());
    for i in 0..steps {
        let s0 = a0 + (a1 - a0) * i as f32 / steps as f32;
        let s1 = a0 + (a1 - a0) * (i + 1) as f32 / steps as f32;
        let half = (s1 - s0) / 2.0;
        r.stroke_curve(pt(s0, 1.0), pt(s0 + half, 1.0 / half.cos()), pt(s1, 1.0), w, col);
    }
}

/// Desenha a dock numa janela `w`×`h`. Devolve os retângulos de cada posição e o fundo.
pub fn draw(r: &mut Renderer, m: &Metrics, p: &Paint, w: f32, h: f32, center: f32) -> (Vec<Rect>, Rect) {
    let kinds: Vec<Kind> = p.items.iter().map(|i| i.kind).collect();
    let appear: Vec<f32> = p.items.iter().map(|i| i.appear).collect();
    let bottom = h - m.margin + p.drop;
    let (rects, bar) = layout_a(&kinds, p.scales, &appear, m, center, bottom);
    let s = m.scale;
    // fundo: sombra suave + vidro no estilo da ilha
    let shape = Shape { rect: bar, top_r: m.radius, bottom_r: m.radius, ear_r: 0.0 };
    r.shadow(&shape, 14.0 * s, 0.32);
    r.fill_shape(&shape, &Fill::Solid([p.bg[0], p.bg[1], p.bg[2], p.opacity]));
    // brilho fino em cima
    if p.highlight > 0.0 {
        r.round_rect(Rect::new(bar.x + m.radius, bar.y + 0.5 * s, (bar.w - m.radius * 2.0).max(0.0), 1.0 * s), 0.5 * s, [1.0, 1.0, 1.0, p.highlight]);
    }

    let dragging = p.drag.map(|d| d.0);
    for (i, (it, rc)) in p.items.iter().zip(&rects).enumerate() {
        let a = it.appear.clamp(0.0, 1.0);
        match it.kind {
            Kind::Sep => {
                let x = rc.x + rc.w / 2.0;
                r.round_rect(Rect::new(x - 0.6 * s, bar.y + m.pad * 0.9, 1.2 * s, bar.h - m.pad * 1.8), 0.6 * s, with_alpha(p.fg, 0.22 * a));
            }
            Kind::Space => {
                // espaço vazio; tracinho só com o mouse em cima
                if p.hover == Some(i) {
                    let x = rc.x + rc.w / 2.0;
                    r.round_rect(Rect::new(x - 0.6 * s, rc.y + rc.h * 0.25, 1.2 * s, rc.h * 0.5), 0.6 * s, with_alpha(p.fg, 0.3 * a));
                }
            }
            Kind::Desktop => {
                // tirinha que acende com o mouse
                let hov = p.hover == Some(i);
                let bw = 4.0 * s;
                let x = rc.x + rc.w / 2.0;
                r.round_rect(Rect::new(x - bw / 2.0, rc.y + rc.h * 0.18, bw, rc.h * 0.64), bw / 2.0, with_alpha(p.fg, if hov { 0.55 } else { 0.18 } * a));
            }
            Kind::Clock if it.progress.is_some() => {
                // timer/foco rodando: o tempo e uma barrinha
                let mut lines = it.text.lines();
                let time = lines.next().unwrap_or("");
                let what = lines.next().unwrap_or("");
                let top = Rect::new(rc.x, rc.y + rc.h * 0.06, rc.w, rc.h * 0.44);
                r.text(time, top, m.icon * 0.32, with_alpha(p.fg, a), Align::Center, true);
                r.text(what, Rect::new(rc.x, top.y + top.h, rc.w, rc.h * 0.26), m.icon * 0.2, with_alpha(p.fg, 0.75 * a), Align::Center, false);
                let bh = 3.0 * s;
                let br = Rect::new(rc.x + rc.w * 0.12, rc.y + rc.h * 0.84, rc.w * 0.76, bh);
                r.round_rect(br, bh / 2.0, with_alpha(p.fg, 0.2 * a));
                if let Some(Some(f)) = it.progress {
                    let col = if what.contains("pausa") { [0.30, 0.78, 0.45, a] } else { with_alpha(p.accent, a) };
                    r.round_rect(Rect::new(br.x, br.y, (br.w * f.clamp(0.0, 1.0)).max(bh), bh), bh / 2.0, col);
                }
            }
            Kind::Clock => {
                // hora grande, dia pequeno embaixo
                let mut lines = it.text.lines();
                let time = lines.next().unwrap_or("");
                let day = lines.next().unwrap_or("");
                let top = Rect::new(rc.x, rc.y + rc.h * 0.12, rc.w, rc.h * 0.46);
                r.text(time, top, m.icon * 0.34, with_alpha(p.fg, a), Align::Center, true);
                r.text(day, Rect::new(rc.x, top.y + top.h, rc.w, rc.h * 0.32), m.icon * 0.22, with_alpha(p.fg, 0.75 * a), Align::Center, false);
            }
            Kind::Battery => {
                // pilha em pé e a porcentagem ao lado; `load` traz a carga e `focused` a tomada
                let fg = with_alpha(p.fg, if p.hover == Some(i) { 1.0 } else { 0.92 } * a);
                let (bw, bh, fs) = (m.icon * 0.30, m.icon * 0.56, m.icon * 0.29);
                let vao = m.icon * 0.11;
                let tw = r.text_width(&it.text, fs, true);
                let x = rc.x + (rc.w - bw - vao - tw) / 2.0;
                crate::bateria::icone(r, Rect::new(x, rc.y + (rc.h - bh) / 2.0, bw, bh), it.load * 100.0, it.focused, fg);
                r.text(&it.text, Rect::new(x + bw + vao, rc.y, tw + 2.0 * s, rc.h), fs, fg, Align::Left, true);
            }
            Kind::Tray => {
                // setinha para cima
                let (cx, cy) = (rc.x + rc.w / 2.0, rc.y + rc.h / 2.0);
                let k = m.icon * 0.13;
                let col = with_alpha(p.fg, if p.hover == Some(i) { 0.95 } else { 0.7 } * a);
                r.stroke_curve((cx - k, cy + k * 0.5), (cx - k * 0.5, cy), (cx, cy - k * 0.5), 2.0 * s, col);
                r.stroke_curve((cx, cy - k * 0.5), (cx + k * 0.5, cy), (cx + k, cy + k * 0.5), 2.0 * s, col);
            }
            Kind::Tasks => {
                // janelinha com um gráfico de atividade
                let (cx, cy) = (rc.x + rc.w / 2.0, rc.y + rc.h / 2.0);
                let k = m.icon * 0.19;
                let col = with_alpha(p.fg, if p.hover == Some(i) { 0.95 } else { 0.7 } * a);
                let w = 1.6 * s;
                let linha = |r: &mut Renderer, a: (f32, f32), b: (f32, f32)| r.stroke_curve(a, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), b, w, col);
                for (de, ate) in [((-1.2, -1.0), (1.2, -1.0)), ((1.2, -1.0), (1.2, 1.0)), ((1.2, 1.0), (-1.2, 1.0)), ((-1.2, 1.0), (-1.2, -1.0))] {
                    linha(r, (cx + de.0 * k, cy + de.1 * k), (cx + ate.0 * k, cy + ate.1 * k));
                }
                let pulso = [(-1.2, 0.1), (-0.55, 0.1), (-0.2, -0.55), (0.25, 0.55), (0.6, 0.1), (1.2, 0.1)];
                for par in pulso.windows(2) {
                    linha(r, (cx + par[0].0 * k, cy + par[0].1 * k), (cx + par[1].0 * k, cy + par[1].1 * k));
                }
            }
            Kind::Paginas => {
                // folha com linhas
                let (cx, cy) = (rc.x + rc.w / 2.0, rc.y + rc.h / 2.0);
                let k = m.icon * 0.19;
                let col = with_alpha(p.fg, if p.hover == Some(i) { 0.95 } else { 0.7 } * a);
                let linha = |r: &mut Renderer, a: (f32, f32), b: (f32, f32)| {
                    let (a, b) = ((cx + a.0 * k, cy + a.1 * k), (cx + b.0 * k, cy + b.1 * k));
                    r.stroke_curve(a, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), b, 1.6 * s, col);
                };
                for (de, ate) in [((-0.95, -1.2), (0.95, -1.2)), ((0.95, -1.2), (0.95, 1.2)), ((0.95, 1.2), (-0.95, 1.2)), ((-0.95, 1.2), (-0.95, -1.2))] {
                    linha(r, de, ate);
                }
                for (y, fim) in [(-0.55, 0.45), (0.0, 0.45), (0.55, 0.05)] {
                    linha(r, (-0.45, y), (fim, y));
                }
            }
            Kind::Papeis => {
                // quadro com morro e sol
                let (cx, cy) = (rc.x + rc.w / 2.0, rc.y + rc.h / 2.0);
                let k = m.icon * 0.19;
                let col = with_alpha(p.fg, if p.hover == Some(i) { 0.95 } else { 0.7 } * a);
                let linha = |r: &mut Renderer, a: (f32, f32), b: (f32, f32)| {
                    let (a, b) = ((cx + a.0 * k, cy + a.1 * k), (cx + b.0 * k, cy + b.1 * k));
                    r.stroke_curve(a, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), b, 1.6 * s, col);
                };
                for (de, ate) in [((-1.2, -0.95), (1.2, -0.95)), ((1.2, -0.95), (1.2, 0.95)), ((1.2, 0.95), (-1.2, 0.95)), ((-1.2, 0.95), (-1.2, -0.95))] {
                    linha(r, de, ate);
                }
                for par in [(-1.2, 0.6), (-0.4, -0.2), (0.3, 0.5), (0.65, 0.15), (1.2, 0.65)].windows(2) {
                    linha(r, par[0], par[1]);
                }
                r.circle(cx + 0.55 * k, cy - 0.4 * k, 0.22 * k, col);
            }
            Kind::Start | Kind::Files | Kind::App | Kind::Trash => {
                let press = if p.pressed == Some(i) && dragging.is_none() { 0.92 } else { 1.0 };
                let hop = it.hop * m.icon * 0.45;
                let sz = rc.w * press;
                let ir = Rect::new(rc.x + (rc.w - sz) / 2.0, rc.y + (rc.h - sz) - hop, sz, sz);
                if p.file_over == Some(i) {
                    let g = 4.0 * s;
                    r.round_rect(Rect::new(ir.x - g, ir.y - g, ir.w + g * 2.0, ir.h + g * 2.0), sz * 0.28, with_alpha(p.accent, 0.38));
                }
                if dragging != Some(i) && !it.oculto {
                    draw_icon(r, p, it, ir, a);
                    // reflexo apagado na base, embaixo do ícone
                    if p.reflect && it.cover.is_none() && it.minis.is_empty() && hop < 0.5 {
                        if let Some(key) = it.icon.as_deref().filter(|k| r.has_image(k)) {
                            let below = Rect::new(bar.x, ir.y + ir.h, bar.w, (bar.y + bar.h - (ir.y + ir.h)).max(0.0));
                            if below.h > 1.0 {
                                r.push_clip(below);
                                r.draw_image_flip(key, ir, 0.22 * a);
                                r.pop_clip();
                            }
                        }
                    }
                }
                // embaixo: tracinho no app em foco, pontinho nos abertos
                let dy = bar.y + bar.h - m.pad * 0.42;
                let cx = rc.x + rc.w / 2.0;
                if it.focused {
                    let fw = 12.0 * s;
                    r.round_rect(Rect::new(cx - fw / 2.0, dy - 1.6 * s, fw, 3.2 * s), 1.6 * s, with_alpha(p.accent, a));
                } else if it.open > 0 {
                    r.circle(cx, dy, 2.0 * s, with_alpha(p.fg, 0.85 * a));
                }
            }
        }
    }

    // o ícone arrastado segue o mouse
    if let Some((i, x, y, out)) = p.drag {
        if let Some(it) = p.items.get(i) {
            let sz = m.icon * 1.08;
            // não sai da janela (o "Remover" cabe em cima)
            let y = y.max(sz / 2.0 + 36.0 * s);
            let ir = Rect::new(x - sz / 2.0, y - sz / 2.0, sz, sz);
            draw_icon(r, p, it, ir, if out { 0.55 } else { 0.95 });
            if out {
                let fs = 12.0 * s;
                let tw = r.text_width("Remover", fs, true) + 22.0 * s;
                let lh = 24.0 * s;
                let lr = Rect::new(x - tw / 2.0, ir.y - lh - 8.0 * s, tw, lh);
                r.round_rect(lr, lh / 2.0, with_alpha(RED, 0.92));
                r.text("Remover", lr, fs, [1.0, 1.0, 1.0, 1.0], Align::Center, true);
            }
        }
    }

    // mini player em cima do disco
    if let Some((i, playing, title)) = p.player {
        if let Some(rc) = rects.get(i) {
            let (pill, btn) = player_rects(*rc, s, w);
            // ponte invisível do disco até a pílula: o mouse não "cai" pelo vão transparente
            let bridge_x = pill.x.min(rc.x);
            let bridge_r = (pill.x + pill.w).max(rc.x + rc.w);
            r.round_rect(Rect::new(bridge_x, pill.y, bridge_r - bridge_x, (rc.y + rc.h) - pill.y), 0.0, [0.0, 0.0, 0.0, 1.0 / 255.0]);
            r.shadow(&Shape { rect: pill, top_r: pill.h / 2.0, bottom_r: pill.h / 2.0, ear_r: 0.0 }, 8.0 * s, 0.3);
            r.round_rect(pill, pill.h / 2.0, [0.08, 0.08, 0.10, 0.92]);
            let short: String = if title.chars().count() > 22 { title.chars().take(20).collect::<String>() + "…" } else { title.to_string() };
            r.text(&short, Rect::new(pill.x + 16.0 * s, pill.y, btn[0].x - pill.x - 18.0 * s, pill.h), 12.0 * s, [1.0, 1.0, 1.0, 0.95], Align::Left, true);
            let glyphs = ['\u{E892}', if playing { '\u{E769}' } else { '\u{E768}' }, '\u{E893}'];
            for (b, g) in btn.iter().zip(glyphs) {
                r.icon(g, *b, 14.0 * s, [1.0, 1.0, 1.0, 1.0]);
            }
        }
    }

    // nome do app em cima do ícone (como a ilha: pílula escura)
    if let Some(i) = p.hover.filter(|i| p.labels && p.drag.is_none() && p.player.map(|x| x.0) != Some(*i)) {
        if let (Some(it), Some(rc)) = (p.items.get(i), rects.get(i).filter(|_| !p.items[i].name.is_empty() || p.items[i].kind == Kind::Start)) {
            let name = if it.kind == Kind::Start { "Ilhota" } else { it.name.as_str() };
            let fs = 12.5 * s;
            let tw = r.text_width(name, fs, true) + 24.0 * s;
            let lh = 26.0 * s;
            let cx = rc.x + rc.w / 2.0;
            let lr = Rect::new(cx - tw / 2.0, rc.y - lh - 10.0 * s - it.hop * m.icon * 0.45, tw, lh);
            // fundo e texto claros (vidro): pílula escura para dar para ler
            let lum = |c: Color| c[0] * 0.3 + c[1] * 0.59 + c[2] * 0.11;
            let (lbg, lfg) = if lum(p.bg) > 0.5 && lum(p.fg) > 0.5 { ([0.10, 0.10, 0.12, 0.88], [1.0, 1.0, 1.0, 1.0]) } else { ([p.bg[0], p.bg[1], p.bg[2], 0.92], p.fg) };
            r.round_rect(lr, lh / 2.0, lbg);
            r.text(name, lr, fs, lfg, Align::Center, true);
        }
    }
    (rects, bar)
}

/// Cores do tema da dock: (fundo, texto, opacidade, brilho em cima).
pub fn theme_colors(theme: &str, island_bg: Color, island_fg: Color, opacity: f32, music: Option<Color>) -> (Color, Color, f32, f32) {
    match theme {
        "escuro" | "dark" => ([0.07, 0.07, 0.08, 1.0], [0.96, 0.96, 0.97, 1.0], opacity, 0.0),
        "claro" | "light" => ([0.95, 0.95, 0.96, 1.0], [0.10, 0.10, 0.12, 1.0], opacity.max(0.55), 0.0),
        "vidro" | "glass" => ([1.0, 1.0, 1.0, 1.0], [1.0, 1.0, 1.0, 1.0], (opacity * 0.28).clamp(0.08, 0.35), 0.0),
        "musica" | "music" => match music {
            // capa: a cor dela escurecida, para os ícones aparecerem
            Some(c) => ([c[0] * 0.42, c[1] * 0.42, c[2] * 0.42, 1.0], [1.0, 1.0, 1.0, 1.0], opacity.max(0.6), 0.0),
            None => (island_bg, island_fg, opacity, 0.0),
        },
        _ => (island_bg, island_fg, opacity, 0.0),
    }
}

/// Posição de destino ao arrastar: quantos outros ícones de app ficam à esquerda de `x`.
pub fn drop_index(centers: &[f32], x: f32) -> usize {
    centers.iter().filter(|c| **c < x).count()
}

// ---------- contas e formatos comuns ao Windows e ao Linux ----------

/// O que a ilha manda: notificações por app e barras de progresso.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    /// (nome do app da notificação, quantas)
    pub badges: Vec<(String, u32)>,
    /// (quem mostra — chave do app ou nome do exe, em ordem de preferência —, fração; `None` = sem total)
    pub progress: Vec<(Vec<String>, Option<f32>)>,
    /// Apps usando câmera / microfone agora.
    pub cam: Vec<String>,
    pub mic: Vec<String>,
}

/// "(3) WhatsApp", "[12] Caixa de entrada" → o número.
pub fn title_count(t: &str) -> u32 {
    let t = t.trim_start();
    let close = match t.chars().next() {
        Some('(') => ')',
        Some('[') => ']',
        _ => return 0,
    };
    let Some(end) = t[1..].find(close) else { return 0 };
    let inner = t[1..1 + end].trim().trim_end_matches('+');
    if inner.is_empty() || inner.len() > 4 || !inner.chars().all(|c| c.is_ascii_digit()) {
        return 0;
    }
    inner.parse().unwrap_or(0)
}

/// Casa um nome solto ("Spotify.exe", "WhatsApp", "Google Chrome") com o app.
pub fn app_matches(stem: &str, name: &str, hint: &str) -> bool {
    if hint.trim().is_empty() {
        return false;
    }
    // hint curto ("e", "a") não pode casar com qualquer nome que tenha essa letra
    (stem.len() >= 3 && hint.contains(stem)) || (name.len() >= 3 && (hint.contains(name) || (hint.len() >= 3 && name.contains(hint))))
}

/// Grupos da config: "Trabalho = code, chrome; Jogos = steam, discord".
pub fn groups(s: &str) -> Vec<(String, Vec<String>)> {
    s.split([';', '\n'])
        .filter_map(|g| {
            let (name, list) = g.split_once('=')?;
            let name = name.trim();
            let items: Vec<String> = list.split([',', '|']).map(|x| x.trim().trim_matches('"').to_string()).filter(|x| !x.is_empty()).collect();
            (!name.is_empty() && !items.is_empty()).then(|| (name.to_string(), items))
        })
        .collect()
}

/// Um evento da agenda para o calendário do relógio.
#[derive(Clone, Debug, PartialEq)]
pub struct Agenda {
    pub title: String,
    /// "hoje 15:00", "amanhã 9:00".
    pub when: String,
    pub link: String,
}

pub const WEEKDAYS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
pub const MONTHS: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];
pub const MONTHS_LONG: [&str; 12] = ["Janeiro", "Fevereiro", "Março", "Abril", "Maio", "Junho", "Julho", "Agosto", "Setembro", "Outubro", "Novembro", "Dezembro"];

/// Texto do relógio: "18:42\nqui, 4 dez" (com bateria: "4 dez · 87%").
pub fn clock_text(h: u16, mi: u16, wd: u16, day: u16, month: u16, battery: Option<u8>) -> String {
    let mon = MONTHS[(month.clamp(1, 12) - 1) as usize];
    match battery {
        Some(b) => format!("{h}:{mi:02}\n{day} {mon} · {b}%"),
        None => format!("{h}:{mi:02}\n{}, {day} {mon}", WEEKDAYS[(wd % 7) as usize]),
    }
}

/// Dias do mês e em que dia da semana ele começa (0 = domingo).
pub fn month_grid(year: i32, month: u32) -> (u32, u32) {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if leap => 29,
        _ => 28,
    };
    // Zeller (Sakamoto)
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let wd = (y + y / 4 - y / 100 + y / 400 + T[(month as usize - 1) % 12] + 1).rem_euclid(7);
    (days, wd as u32)
}

/// Pasta de apps na lista de fixados: "@Nome>app1>app2".
pub fn folder_parse(p: &str) -> Option<(String, Vec<String>)> {
    let rest = p.strip_prefix('@')?;
    let mut it = rest.split('>');
    let name = it.next()?.trim().to_string();
    let items: Vec<String> = it.map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
    (!name.is_empty()).then_some((name, items))
}

pub fn folder_pin(name: &str, items: &[String]) -> String {
    let mut s = format!("@{}", name.replace(['>', '|', '@'], " "));
    for i in items {
        s.push('>');
        s.push_str(i);
    }
    s
}

/// Arquivos mais recentes da pasta (para a pilha).
pub fn recent_files(dir: &Path, n: usize) -> Vec<(PathBuf, String)> {
    const TEMP: &[&str] = &["crdownload", "part", "partial", "download", "opdownload", "tmp"];
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with('.') || name.starts_with('~') || name == "desktop.ini" || name == "thumbs.db" {
                return None;
            }
            let ext = Path::new(&name).extension().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            if TEMP.contains(&ext.as_str()) {
                return None;
            }
            let md = e.metadata().ok()?;
            let t = md.modified().or_else(|_| md.created()).ok()?;
            Some((t, e.path()))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(n).map(|(_, p)| (p.clone(), p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())).collect()
}

/// Fixados da config ("C:\...\app.exe|C:\...\atalho.lnk").
pub fn pins(s: &str) -> Vec<String> {
    s.split('|').map(|p| p.trim().trim_matches('"').to_string()).filter(|p| !p.is_empty()).collect()
}

/// Link de reunião aceito para abrir: só `https://` sem espaços (o texto do convite não é confiável).
pub fn link_https(s: &str) -> bool {
    s.starts_with("https://") && !s.chars().any(char::is_whitespace)
}

/// Corta o texto com "…" para caber em `max` pixels.
pub fn fit_text(r: &mut Renderer, t: &str, max: f32, size: f32, bold: bool) -> String {
    if r.text_width(t, size, bold) <= max {
        return t.to_string();
    }
    let mut v: Vec<char> = t.chars().collect();
    while v.len() > 1 {
        v.pop();
        let c = format!("{}…", v.iter().collect::<String>().trim_end());
        if r.text_width(&c, size, bold) <= max {
            return c;
        }
    }
    "…".into()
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
        // entrando/saindo: com appear 0 o ícone some e não sobra espaço
        let ap = [1.0, 1.0, 1.0, 0.0, 1.0];
        let sc: Vec<f32> = ap.iter().map(|a| a * 1.0).collect();
        let (ra, bara) = layout_a(&kinds, &sc, &ap, &m, 500.0, 100.0);
        let without = [Kind::Start, Kind::App, Kind::Sep, Kind::App];
        let (_, barw) = layout(&without, &[1.0; 4], &m, 500.0, 100.0);
        assert!((bara.w - barw.w).abs() < 0.01);
        assert!(ra[3].w.abs() < 0.01);
        // arrastar: posição de destino pelos centros
        assert_eq!(drop_index(&[10.0, 50.0, 90.0], 60.0), 2);
        assert_eq!(drop_index(&[10.0, 50.0, 90.0], 0.0), 0);
        // temas
        let isl = [0.0, 0.0, 0.0, 1.0];
        assert_eq!(theme_colors("claro", isl, isl, 0.7, None).1[0], 0.10);
        assert_eq!(theme_colors("musica", isl, [1.0; 4], 0.7, None).0, isl);
        assert!(theme_colors("musica", isl, isl, 0.7, Some([1.0, 0.5, 0.0, 1.0])).0[0] > 0.3);
    }
}
