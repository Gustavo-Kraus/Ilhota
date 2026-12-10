//! Painel "Novo evento": a ilha cresce (como nas configurações) e mostra um
//! calendário do mês à esquerda e os detalhes do evento à direita.

use crate::gcal;
use crate::render::{with_alpha, Align, Rect, Renderer};
use crate::ui::{Action, Compose, Theme};

pub const DURS: [u32; 6] = [15, 30, 45, 60, 90, 120];
/// Primeiro aviso, em minutos antes (0 = sem aviso).
pub const BEFORE: [u32; 6] = [0, 5, 10, 15, 30, 60];
/// Repetir o aviso a cada N minutos até a hora do evento (0 = não repete).
pub const EVERY: [u32; 5] = [0, 1, 5, 10, 15];

const MONTHS: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
const WEEKDAYS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
const MONTHS_SHORT: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];

pub fn days_in_month(y: i64, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (gcal::days_from_civil(ny, nm, 1) - gcal::days_from_civil(y, m, 1)) as u32
}

/// 0 = domingo.
pub fn weekday(y: i64, m: u32, d: u32) -> u32 {
    (gcal::days_from_civil(y, m, d) + 4).rem_euclid(7) as u32
}

/// "qua, 3 de dez" (ou "hoje" / "amanhã").
pub fn date_label(c: &Compose) -> String {
    let (ty, tm, td) = gcal::today();
    let diff = gcal::days_from_civil(c.year, c.month, c.day) - gcal::days_from_civil(ty, tm, td);
    let base = format!("{}, {} de {}", WEEKDAYS[weekday(c.year, c.month, c.day) as usize], c.day, MONTHS_SHORT[(c.month as usize + 11) % 12]);
    match diff {
        0 => format!("Hoje · {base}"),
        1 => format!("Amanhã · {base}"),
        _ => base,
    }
}

/// Texto curto do lembrete escolhido.
pub fn reminder_label(before: u32, every: u32) -> String {
    match (before, every) {
        (0, _) => "Sem aviso".into(),
        (b, 0) => format!("Avisa {b} min antes"),
        (b, e) => format!("Avisa {b} min antes e a cada {e} min"),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(r: &mut Renderer, t: &Theme, accent: [f32; 4], isl: Rect, a: f32, c: &Compose, hovered: Option<Action>, live: bool) -> Vec<(Rect, Action)> {
    let s = r.scale;
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let acc = with_alpha(accent, a);
    let black = [0.0, 0.0, 0.0, a];
    let mut hits = Vec::new();
    let mut push = |rect: Rect, act: Action| {
        if live {
            hits.push((rect, act));
        }
    };
    let chip = |r: &mut Renderer, rect: Rect, label: &str, on: bool, hot: bool| {
        r.round_rect(rect, rect.h / 2.0, if on { acc } else { with_alpha(t.track, a * if hot { 2.4 } else { 1.5 }) });
        r.text(label, rect, 11.5 * s, if on { black } else { fg }, Align::Center, on);
    };
    let pad = 18.0 * s;

    // cabeçalho
    let head = Rect::new(isl.x + pad, isl.y + 10.0 * s, isl.w - pad * 2.0, 36.0 * s);
    r.text(if c.edit_id.is_some() { "Editar evento" } else { "Novo evento" }, head, 15.0 * s, fg, Align::Left, true);
    let close = Rect::new(head.x + head.w - 30.0 * s, head.y + (head.h - 30.0 * s) / 2.0, 30.0 * s, 30.0 * s);
    if hovered == Some(Action::ComposeCancel) {
        r.circle(close.x + 15.0 * s, close.y + 15.0 * s, 15.0 * s, with_alpha(t.track, a));
    }
    r.icon(crate::ui::G_CLOSE, close, 11.0 * s, fg);
    push(close, Action::ComposeCancel);

    let top = isl.y + 54.0 * s;

    // ---------- calendário ----------
    let cal = Rect::new(isl.x + pad, top, 236.0 * s, 260.0 * s);
    r.round_rect(cal, 16.0 * s, with_alpha(t.track, a * 0.8));
    let ch = 30.0 * s;
    let mh = Rect::new(cal.x + 10.0 * s, cal.y + 6.0 * s, cal.w - 20.0 * s, ch);
    r.text(&format!("{} {}", MONTHS[(c.view_month as usize + 11) % 12], c.view_year), Rect::new(mh.x + 4.0 * s, mh.y, mh.w - 70.0 * s, mh.h), 13.0 * s, fg, Align::Left, true);
    for (d, glyph, x) in [(-1i8, '\u{E76B}', mh.x + mh.w - 60.0 * s), (1, '\u{E76C}', mh.x + mh.w - 28.0 * s)] {
        let br = Rect::new(x, mh.y + 1.0 * s, 28.0 * s, 28.0 * s);
        let act = Action::ComposeMonth(d);
        if hovered == Some(act) {
            r.circle(br.x + 14.0 * s, br.y + 14.0 * s, 14.0 * s, with_alpha(t.track, a * 2.0));
        }
        r.icon(glyph, br, 10.0 * s, fg);
        push(br, act);
    }
    let cw = (cal.w - 16.0 * s) / 7.0;
    let gx = cal.x + 8.0 * s;
    let wy = mh.y + ch + 2.0 * s;
    for (i, w) in ["D", "S", "T", "Q", "Q", "S", "S"].iter().enumerate() {
        r.text(w, Rect::new(gx + i as f32 * cw, wy, cw, 18.0 * s), 10.5 * s, dim, Align::Center, true);
    }
    let (ty, tm, td) = gcal::today();
    let today = gcal::days_from_civil(ty, tm, td);
    let first = weekday(c.view_year, c.view_month, 1);
    let n = days_in_month(c.view_year, c.view_month);
    let gy = wy + 22.0 * s;
    let rh = 30.0 * s;
    for day in 1..=n {
        let cell = first + day - 1;
        let (col, row) = (cell % 7, cell / 7);
        let cx = gx + col as f32 * cw + cw / 2.0;
        let cy = gy + row as f32 * rh + rh / 2.0;
        let this = gcal::days_from_civil(c.view_year, c.view_month, day);
        let past = this < today;
        let sel = c.year == c.view_year && c.month == c.view_month && c.day == day;
        let act = Action::ComposeDay(day as u8);
        let rad = 13.0 * s;
        if sel {
            r.circle(cx, cy, rad, acc);
        } else if !past && hovered == Some(act) {
            r.circle(cx, cy, rad, with_alpha(t.track, a * 2.4));
        } else if this == today {
            r.circle(cx, cy, rad, with_alpha(accent, a * 0.25));
        }
        let col_txt = if sel {
            black
        } else if past {
            with_alpha(t.dim, a * 0.45)
        } else {
            fg
        };
        r.text(&day.to_string(), Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0), 12.0 * s, col_txt, Align::Center, sel || this == today);
        if !past {
            push(Rect::new(cx - cw / 2.0, cy - rh / 2.0, cw, rh), act);
        }
    }

    // ---------- detalhes ----------
    let rx = cal.x + cal.w + 18.0 * s;
    let rw = isl.x + isl.w - pad - rx;
    let mut y = top;
    let label = |r: &mut Renderer, y: f32, text: &str| r.text(text, Rect::new(rx, y, rw, 16.0 * s), 11.0 * s, dim, Align::Left, true);

    // título
    let tb = Rect::new(rx, y, rw, 32.0 * s);
    r.round_rect(tb, 9.0 * s, if c.editing { acc } else { with_alpha(t.track, a * 1.8) });
    r.round_rect(tb.inflate(-1.5 * s), 8.0 * s, [0.0, 0.0, 0.0, 0.6 * a]);
    let inner = Rect::new(tb.x + 10.0 * s, tb.y, tb.w - 20.0 * s, tb.h);
    if c.editing {
        let before: String = c.title.chars().take(c.caret).collect();
        let tw = r.text_width(&before, 13.0 * s, false);
        let shift = (tw - inner.w + 4.0 * s).max(0.0);
        r.push_clip(inner);
        r.text_raw(&c.title, inner.x - shift, inner.y, inner.h, 13.0 * s, fg, false);
        r.round_rect(Rect::new(inner.x - shift + tw, inner.y + 8.0 * s, 1.5 * s, inner.h - 16.0 * s), 0.0, acc);
        r.pop_clip();
    } else if c.title.is_empty() {
        r.text("Título do evento", inner, 13.0 * s, dim, Align::Left, false);
    } else {
        r.text(&c.title, inner, 13.0 * s, fg, Align::Left, false);
    }
    push(tb, Action::ComposeTitle);
    y += 38.0 * s;
    r.text(&date_label(c), Rect::new(rx, y, rw, 18.0 * s), 12.0 * s, acc, Align::Left, true);
    y += 26.0 * s;

    // horário: −1h −15 [hh:mm] +15 +1h
    label(r, y, "Horário");
    y += 18.0 * s;
    let bh = 28.0 * s;
    let small = 42.0 * s;
    let mid = rw - small * 4.0 - 4.0 * 4.0 * s;
    let mut x = rx;
    let steps: [(i16, &str); 2] = [(-60, "−1h"), (-15, "−15")];
    for (d, txt) in steps {
        let br = Rect::new(x, y, small, bh);
        let act = Action::ComposeTime(d);
        chip(r, br, txt, false, hovered == Some(act));
        push(br, act);
        x += small + 4.0 * s;
    }
    let hm = format!("{:02}:{:02}", c.start_min / 60, c.start_min % 60);
    let end = c.start_min + c.dur;
    r.text(&hm, Rect::new(x, y - 3.0 * s, mid, bh * 0.75), 16.0 * s, fg, Align::Center, true);
    r.text(&format!("até {:02}:{:02}", (end / 60) % 24, end % 60), Rect::new(x, y + bh * 0.55, mid, bh * 0.5), 10.0 * s, dim, Align::Center, false);
    x += mid + 4.0 * s;
    let steps: [(i16, &str); 2] = [(15, "+15"), (60, "+1h")];
    for (d, txt) in steps {
        let br = Rect::new(x, y, small, bh);
        let act = Action::ComposeTime(d);
        chip(r, br, txt, false, hovered == Some(act));
        push(br, act);
        x += small + 4.0 * s;
    }
    y += bh + 12.0 * s;

    // linhas de opções em "chips"
    let row = |r: &mut Renderer, y: f32, values: &[u32], cur: u32, mk: &dyn Fn(u8) -> Action, fmt: &dyn Fn(u32) -> String, push: &mut dyn FnMut(Rect, Action)| {
        let n = values.len() as f32;
        let gap = 4.0 * s;
        let w = (rw - gap * (n - 1.0)) / n;
        for (i, v) in values.iter().enumerate() {
            let br = Rect::new(rx + i as f32 * (w + gap), y, w, 26.0 * s);
            let act = mk(i as u8);
            chip(r, br, &fmt(*v), *v == cur, hovered == Some(act));
            push(br, act);
        }
    };
    label(r, y, "Duração");
    y += 18.0 * s;
    row(r, y, &DURS, c.dur, &|i| Action::ComposeDur(i), &|v| if v >= 60 && v % 60 == 0 { format!("{}h", v / 60) } else if v > 60 { format!("{}h{}", v / 60, v % 60) } else { format!("{v}m") }, &mut push);
    y += 34.0 * s;
    label(r, y, "Avisar antes");
    y += 18.0 * s;
    row(r, y, &BEFORE, c.before, &|i| Action::ComposeBefore(i), &|v| if v == 0 { "Não".into() } else if v == 60 { "1h".into() } else { format!("{v}m") }, &mut push);
    y += 34.0 * s;
    label(r, y, "Repetir o aviso a cada");
    y += 18.0 * s;
    if c.before > 0 {
        row(r, y, &EVERY, c.every, &|i| Action::ComposeEvery(i), &|v| if v == 0 { "Não".into() } else { format!("{v}m") }, &mut push);
    } else {
        r.text("Escolha um aviso antes para repetir", Rect::new(rx, y, rw, 26.0 * s), 11.0 * s, with_alpha(t.dim, a * 0.7), Align::Left, false);
    }

    // rodapé: Meet | aviso | Cancelar | Criar
    let fy = isl.y + isl.h - pad - 32.0 * s;
    let fh = 32.0 * s;
    let tw = 38.0 * s;
    let th = 22.0 * s;
    let mr = Rect::new(cal.x, fy, 170.0 * s, fh);
    let tr = Rect::new(mr.x, fy + (fh - th) / 2.0, tw, th);
    r.round_rect(tr, th / 2.0, if c.meet { acc } else { with_alpha(t.track, a * 2.0) });
    let kx = if c.meet { tr.x + tr.w - th / 2.0 } else { tr.x + th / 2.0 };
    r.circle(kx, tr.y + th / 2.0, th / 2.0 - 3.0 * s, if c.meet { black } else { fg });
    r.text("Google Meet", Rect::new(tr.x + tw + 8.0 * s, fy, 120.0 * s, fh), 12.5 * s, fg, Align::Left, false);
    push(mr, Action::ComposeMeet);

    let bw = 96.0 * s;
    let create = Rect::new(isl.x + isl.w - pad - bw, fy, bw, fh);
    let cancel = Rect::new(create.x - bw - 8.0 * s, fy, bw, fh);
    chip(r, cancel, "Cancelar", false, hovered == Some(Action::ComposeCancel));
    push(cancel, Action::ComposeCancel);
    let mut hint_end = cancel.x;
    if c.edit_id.is_some() {
        let del = Rect::new(cancel.x - bw - 8.0 * s, fy, bw, fh);
        let hot = hovered == Some(Action::ComposeDelete);
        let red = [1.0, 0.36, 0.33, 1.0];
        r.round_rect(del, fh / 2.0, with_alpha(red, a * if c.confirm_delete { 0.9 } else if hot { 0.35 } else { 0.2 }));
        r.text(if c.confirm_delete { "Apagar mesmo?" } else { "Apagar" }, del, 12.0 * s, if c.confirm_delete { black } else { with_alpha(red, a) }, Align::Center, true);
        if !c.busy {
            push(del, Action::ComposeDelete);
        }
        hint_end = del.x;
    }
    let start = gcal::local_date_to_unix(c.year, c.month, c.day, c.start_min);
    // editando, um evento que já começou ainda pode mudar (ex.: estender)
    let in_past = c.edit_id.is_none() && start < gcal::now_unix() - 60;
    let ready = !c.title.trim().is_empty() && !c.busy && !in_past;
    let hint = if in_past {
        "Esse horário já passou"
    } else if c.title.trim().is_empty() {
        "Dê um título ao evento"
    } else {
        ""
    };
    if !hint.is_empty() {
        r.text(hint, Rect::new(mr.x + mr.w, fy, (hint_end - mr.x - mr.w - 8.0 * s).max(0.0), fh), 11.0 * s, dim, Align::Right, false);
    }
    r.round_rect(create, fh / 2.0, with_alpha(accent, a * if ready { if hovered == Some(Action::ComposeCreate) { 1.0 } else { 0.9 } } else { 0.3 }));
    let label = match (c.edit_id.is_some(), c.busy) {
        (true, true) => "Salvando…",
        (true, false) => "Salvar",
        (false, true) => "Criando…",
        (false, false) => "Criar",
    };
    r.text(label, create, 12.5 * s, black, Align::Center, true);
    if ready {
        push(create, Action::ComposeCreate);
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_math() {
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(days_in_month(2028, 2), 29);
        assert_eq!(days_in_month(2026, 12), 31);
        assert_eq!(weekday(2026, 12, 2), 3); // quarta
        assert_eq!(weekday(2026, 1, 1), 4); // quinta
    }

    #[test]
    fn labels() {
        assert_eq!(reminder_label(30, 5), "Avisa 30 min antes e a cada 5 min");
        assert_eq!(reminder_label(0, 5), "Sem aviso");
    }
}
