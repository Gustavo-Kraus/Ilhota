//! Bateria do notebook: o ícone, as contas do histórico e o painel de detalhes, que a ilha
//! e a dock desenham iguais. Quem lê os dados é `linux/energia.rs`.

use crate::render::{with_alpha, Align, Color, Rect, Renderer};
use std::sync::atomic::{AtomicU8, Ordering};

const VERDE: Color = [0.19, 0.82, 0.35, 1.0];
const LARANJA: Color = [1.0, 0.62, 0.04, 1.0];
const VERMELHO: Color = [1.0, 0.27, 0.23, 1.0];

/// Sem leitura de consumo por mais que isto: o PC estava desligado ou suspenso.
const BURACO_S: i64 = 600;

#[cfg_attr(windows, allow(dead_code))] // só o Linux lê a bateria
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Estado {
    Carregando,
    Usando,
    /// Na tomada sem carregar (cheia ou no limite).
    Parada,
}

#[derive(Clone, Debug)]
pub struct Dados {
    /// Segundos desde 1970 (UTC) e diferença para a hora local.
    pub agora: i64,
    pub fuso: i64,
    pub pct: f32,
    pub estado: Estado,
    pub watts: f32,
    /// Segundos até encher ou acabar; 0 = ainda não se sabe.
    pub falta_s: i64,
    /// Capacidade de hoje e de fábrica, em Wh.
    pub cheia_wh: f32,
    pub nova_wh: f32,
    pub ciclos: i32,
    /// Para de carregar nesta porcentagem, se o limite está ligado.
    pub limite: Option<u32>,
    /// (hora, %) e (hora, W), do mais antigo ao mais novo.
    pub carga: Vec<(i64, f32)>,
    pub potencia: Vec<(i64, f32)>,
}

/// O que dá para apontar no painel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alvo {
    Faixa(u8),
    Balde(u8),
}

/// (nome, segundos por coluna, colunas)
const FAIXAS: [(&str, i64, usize); 3] = [("Minutos", 60, 60), ("Horas", 3600, 24), ("Dias", 86400, 7)];

/// Faixa escolhida: a mesma na ilha e na dock.
static FAIXA: AtomicU8 = AtomicU8::new(1);

pub fn faixa() -> u8 {
    FAIXA.load(Ordering::Relaxed)
}

/// Verdadeiro se o clique mudou alguma coisa.
pub fn clicar(a: Alvo) -> bool {
    matches!(a, Alvo::Faixa(f) if FAIXA.swap(f, Ordering::Relaxed) != f)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Balde {
    carregou: f32,
    gastou: f32,
}

/// Um pedaço da linha de carga; `apagado` = o PC estava desligado ou suspenso.
struct Trecho {
    de: (i64, f32),
    ate: (i64, f32),
    apagado: bool,
}

struct Resumo {
    inicio: i64,
    passo: i64,
    baldes: Vec<Balde>,
    trechos: Vec<Trecho>,
    /// Quanto a carga mudou com o PC desligado ou suspenso.
    apagado: f32,
}

fn resumir(d: &Dados, faixa: u8) -> Resumo {
    let (_, passo, n) = FAIXAS[faixa as usize % FAIXAS.len()];
    // colunas alinhadas à hora local: a última é a de agora
    let fim = ((d.agora + d.fuso).div_euclid(passo) + 1) * passo - d.fuso;
    let inicio = fim - passo * n as i64;
    let mut r = Resumo { inicio, passo, baldes: vec![Balde::default(); n], trechos: Vec::new(), apagado: 0.0 };
    // o UPower só anota a carga quando muda 1%: até agora vale a leitura atual, sem andar
    // para o lado contrário do que a bateria está fazendo
    let agora = d.carga.last().filter(|u| u.0 < d.agora).map(|u| {
        let p = match d.estado {
            Estado::Usando => d.pct.min(u.1),
            Estado::Carregando => d.pct.max(u.1),
            Estado::Parada => u.1,
        };
        (d.agora, p)
    });
    let pontos: Vec<(i64, f32)> = d.carga.iter().copied().chain(agora).collect();
    for par in pontos.windows(2) {
        let ((t0, p0), (t1, p1)) = (par[0], par[1]);
        if t1 <= t0 || t1 <= inicio {
            continue;
        }
        let em = |t: i64| p0 + (p1 - p0) * (t - t0) as f32 / (t1 - t0) as f32;
        let apagado = p0 != p1 && t1 - t0 > BURACO_S && buraco(&d.potencia, t0, t1);
        let de = t0.max(inicio);
        r.trechos.push(Trecho { de: (de, em(de)), ate: (t1, p1), apagado });
        if apagado {
            r.apagado += p1 - em(de);
            continue;
        }
        let mut t = de;
        while t < t1 {
            let i = (t - inicio) / passo;
            let prox = (inicio + (i + 1) * passo).min(t1);
            if let Some(b) = r.baldes.get_mut(i as usize) {
                let v = em(prox) - em(t);
                b.carregou += v.max(0.0);
                b.gastou += (-v).max(0.0);
            }
            t = prox;
        }
    }
    r
}

/// O consumo é anotado a cada 30 s com o PC ligado: ficou muito tempo sem nada?
fn buraco(potencia: &[(i64, f32)], t0: i64, t1: i64) -> bool {
    let de = potencia.partition_point(|p| p.0 <= t0);
    let mut antes = t0;
    for t in potencia[de..].iter().map(|p| p.0).take_while(|t| *t < t1).chain([t1]) {
        if t - antes > BURACO_S {
            return true;
        }
        antes = t;
    }
    false
}

/// Número com vírgula.
fn num(v: f32, casas: usize) -> String {
    format!("{v:.casas$}").replace('.', ",")
}

fn duracao(s: i64) -> String {
    let m = (s + 30) / 60;
    if m < 60 { format!("{m} min") } else { format!("{} h {:02}", m / 60, m % 60) }
}

fn hora(d: &Dados, t: i64) -> String {
    let s = (t + d.fuso).rem_euclid(86400);
    format!("{}:{:02}", s / 3600, s / 60 % 60)
}

fn dia(d: &Dados, t: i64) -> String {
    let n = (t + d.fuso).div_euclid(86400);
    let (_, mes, dia) = crate::tarefas::gravacao::data(n);
    // 1970-01-01 foi quinta
    format!("{} {dia}/{mes}", crate::dock::WEEKDAYS[(n + 4).rem_euclid(7) as usize])
}

/// "Usando 17,9 W · acaba em 1 h 05".
pub fn frase(d: &Dados) -> String {
    let (que, fim) = match d.estado {
        Estado::Carregando => ("Carregando a", "cheia em"),
        Estado::Usando => ("Usando", "acaba em"),
        Estado::Parada => return if d.limite.is_some() && d.pct < 99.0 { format!("Na tomada, parou no limite de {}%", d.limite.unwrap_or(100)) } else { "Na tomada, sem carregar".into() },
    };
    let mut f = format!("{que} {} W", num(d.watts, 1));
    if d.falta_s > 0 {
        f += &format!(" · {fim} {}", duracao(d.falta_s));
    }
    f
}

fn cor(pct: f32, carregando: bool, fg: Color) -> Color {
    match pct {
        _ if carregando => VERDE,
        p if p <= 15.0 => VERMELHO,
        p if p <= 30.0 => LARANJA,
        _ => fg,
    }
}

/// A pilha, cheia até `pct`; com raio na tomada. Deitada se `c` é mais largo que alto, senão em pé.
pub fn icone(r: &mut Renderer, c: Rect, pct: f32, carregando: bool, fg: Color) {
    let em_pe = c.h > c.w;
    let (comprido, curto) = if em_pe { (c.h, c.w) } else { (c.w, c.h) };
    let bico = comprido * 0.07;
    let corpo = if em_pe { Rect::new(c.x, c.y + bico * 1.5, c.w, c.h - bico * 1.5) } else { Rect::new(c.x, c.y, c.w - bico * 1.5, c.h) };
    let ponta = if em_pe { Rect::new(c.x + c.w * 0.28, c.y, c.w * 0.44, bico) } else { Rect::new(c.x + c.w - bico, c.y + c.h * 0.32, bico, c.h * 0.36) };
    let raio = curto * 0.3;
    r.round_rect(corpo, raio, with_alpha(fg, fg[3] * 0.28));
    r.round_rect(ponta, bico / 2.0, with_alpha(fg, fg[3] * 0.45));
    if pct > 0.0 {
        let k = (pct / 100.0).clamp(0.06, 1.0);
        r.push_clip(if em_pe { Rect::new(corpo.x, corpo.y + corpo.h * (1.0 - k), corpo.w, corpo.h * k) } else { Rect::new(corpo.x, corpo.y, corpo.w * k, corpo.h) });
        r.round_rect(corpo, raio, with_alpha(cor(pct, carregando, fg), fg[3]));
        r.pop_clip();
    }
    if carregando {
        let (cx, cy, k) = (corpo.x + corpo.w / 2.0, corpo.y + corpo.h / 2.0, curto * 0.40);
        let raio: Vec<(f32, f32)> = [(0.25, -1.0), (-0.75, 0.15), (-0.08, 0.15), (-0.25, 1.0), (0.75, -0.15), (0.08, -0.15)].iter().map(|p| (cx + p.0 * k, cy + p.1 * k)).collect();
        r.fill_poly(&raio, [1.0, 1.0, 1.0, fg[3]]);
    }
}

/// Os detalhes dentro de `a`: carga, consumo, gráfico e totais. Devolve o que dá para apontar.
pub fn painel(r: &mut Renderer, a: Rect, d: Option<&Dados>, fg: Color, accent: Color, sobre: Option<Alvo>) -> Vec<(Rect, Alvo)> {
    let s = r.scale;
    let fraco = with_alpha(fg, fg[3] * 0.6);
    let Some(d) = d else {
        r.text("Lendo a bateria…", a, 12.5 * s, fraco, Align::Center, false);
        return Vec::new();
    };
    let mut alvos = Vec::new();
    let sel = faixa();
    let res = resumir(d, sel);
    let n = res.baldes.len();

    // carga e escolha da faixa
    icone(r, Rect::new(a.x, a.y + 4.0 * s, 40.0 * s, 19.0 * s), d.pct, d.estado != Estado::Usando, fg);
    r.text(&format!("{:.0}%", d.pct), Rect::new(a.x + 49.0 * s, a.y, 70.0 * s, 27.0 * s), 21.0 * s, fg, Align::Left, true);
    let bw = 58.0 * s;
    let grupo = Rect::new(a.x + a.w - bw * 3.0, a.y + 2.0 * s, bw * 3.0, 24.0 * s);
    r.round_rect(grupo, grupo.h / 2.0, with_alpha(fg, fg[3] * 0.09));
    for (i, f) in FAIXAS.iter().enumerate() {
        let b = Rect::new(grupo.x + i as f32 * bw, grupo.y, bw, grupo.h);
        let (este, alvo) = (i as u8 == sel, Alvo::Faixa(i as u8));
        if este || sobre == Some(alvo) {
            r.round_rect(b, b.h / 2.0, with_alpha(fg, fg[3] * if este { 0.20 } else { 0.09 }));
        }
        r.text(f.0, b, 11.0 * s, if este { fg } else { fraco }, Align::Center, este);
        alvos.push((b, alvo));
    }
    r.text(&frase(d), Rect::new(a.x, a.y + 29.0 * s, a.w, 17.0 * s), 11.5 * s, fraco, Align::Left, false);

    // gráfico: a linha da carga em cima; carregou e gastou em colunas embaixo
    let g = Rect::new(a.x, a.y + 52.0 * s, a.w - 30.0 * s, a.h - 52.0 * s - 54.0 * s);
    let linha = Rect::new(g.x, g.y, g.w, g.h * 0.58);
    let barras = Rect::new(g.x, g.y + g.h * 0.64, g.w, g.h * 0.36);
    let cw = g.w / n as f32;
    let aceso = match sobre {
        Some(Alvo::Balde(i)) if (i as usize) < n => Some(i as usize),
        _ => None,
    };
    if let Some(i) = aceso {
        r.round_rect(Rect::new(g.x + i as f32 * cw, g.y, cw, g.h), 3.0 * s, with_alpha(fg, fg[3] * 0.10));
    }
    for (k, rot) in [(0.0, "100%"), (0.5, "50%"), (1.0, "0%")] {
        let y = linha.y + linha.h * k;
        r.hline(g.x, y, g.w, with_alpha(fg, fg[3] * 0.10));
        r.text(rot, Rect::new(g.x + g.w + 4.0 * s, y - 7.0 * s, 28.0 * s, 14.0 * s), 9.5 * s, fraco, Align::Left, false);
    }
    let total = (res.passo * n as i64) as f32;
    let ponto = |(t, p): (i64, f32)| (g.x + g.w * (t - res.inicio) as f32 / total, linha.y + linha.h * (1.0 - p.clamp(0.0, 100.0) / 100.0));
    let chao = linha.y + linha.h;
    // trechos seguidos viram uma linha só; com o PC desligado, tracejada e sem fundo
    let mut i = 0;
    while i < res.trechos.len() {
        let apagado = res.trechos[i].apagado;
        let fim = res.trechos[i..].iter().position(|t| t.apagado != apagado).map_or(res.trechos.len(), |k| i + k);
        let mut pts = vec![ponto(res.trechos[i].de)];
        pts.extend(res.trechos[i..fim].iter().map(|t| ponto(t.ate)));
        if !apagado {
            let mut area = pts.clone();
            area.extend([(pts[pts.len() - 1].0, chao), (pts[0].0, chao)]);
            r.fill_poly(&area, with_alpha(accent, fg[3] * 0.20));
        }
        r.stroke_poly(&pts, false, if apagado { 1.2 } else { 1.8 } * s, with_alpha(if apagado { fg } else { accent }, fg[3] * if apagado { 0.35 } else { 1.0 }), apagado as u8);
        i = fim;
    }
    let maior = res.baldes.iter().map(|b| b.carregou.max(b.gastou)).fold(0.0, f32::max).max(0.01);
    for (i, b) in res.baldes.iter().enumerate() {
        let c = Rect::new(g.x + i as f32 * cw, g.y, cw, g.h);
        let folga = (cw * 0.16).min(3.0 * s);
        // as duas na mesma coluna: lado a lado
        let lados = [(b.carregou, VERDE), (b.gastou, LARANJA)].into_iter().filter(|x| x.0 > 0.005).collect::<Vec<_>>();
        let w = (cw - folga * 2.0) / lados.len().max(1) as f32;
        for (k, (v, cor)) in lados.iter().enumerate() {
            let h = (barras.h * v / maior).max(1.5 * s);
            r.round_rect(Rect::new(c.x + folga + k as f32 * w, barras.y + barras.h - h, w, h), (w / 2.0).min(2.0 * s), with_alpha(*cor, fg[3] * if aceso.is_none_or(|x| x == i) { 0.95 } else { 0.45 }));
        }
        alvos.push((c, Alvo::Balde(i as u8)));
    }
    r.hline(g.x, barras.y + barras.h, g.w, with_alpha(fg, fg[3] * 0.18));

    // começo, meio e fim do tempo
    let rotulo = |i: usize| {
        let t = res.inicio + i as i64 * res.passo;
        if res.passo >= 86400 { dia(d, t) } else { hora(d, t) }
    };
    let ey = g.y + g.h + 2.0 * s;
    let marcas: &[usize] = if n == 7 { &[0, 1, 2, 3, 4, 5, 6] } else { &[0, 1, 2, 3] };
    for m in marcas {
        let (i, w) = if n == 7 { (*m, cw) } else { (m * n / 4, g.w / 4.0) };
        r.text(&rotulo(i), Rect::new(g.x + i as f32 * cw, ey, w, 13.0 * s), 9.5 * s, fraco, if n == 7 { Align::Center } else { Align::Left }, false);
    }

    // totais, ou a coluna apontada
    let wh = |p: f32| num(p * d.cheia_wh / 100.0, 1);
    let ly = ey + 16.0 * s;
    let (quando, soma) = match aceso {
        Some(i) => {
            let t = res.inicio + i as i64 * res.passo;
            let q = match res.passo {
                60 => hora(d, t),
                3600 => format!("{}–{}", hora(d, t), hora(d, t + 3600)),
                _ => dia(d, t),
            };
            (format!("{q}  "), res.baldes[i])
        }
        None => (String::new(), res.baldes.iter().fold(Balde::default(), |x, b| Balde { carregou: x.carregou + b.carregou, gastou: x.gastou + b.gastou })),
    };
    let mut x = a.x;
    let mut escreve = |r: &mut Renderer, t: &str, bola: Option<Color>, c: Color, negrito: bool| {
        if let Some(b) = bola {
            r.circle(x + 3.5 * s, ly + 8.5 * s, 3.5 * s, with_alpha(b, fg[3]));
            x += 11.0 * s;
        }
        let w = r.text_width(t, 11.5 * s, negrito) + 2.0 * s;
        r.text(t, Rect::new(x, ly, w, 17.0 * s), 11.5 * s, c, Align::Left, negrito);
        x += w + if bola.is_some() { 12.0 * s } else { 4.0 * s };
    };
    if !quando.is_empty() {
        escreve(r, quando.trim_end(), None, fg, true);
    }
    // sem nenhuma leitura no período, "0%" seria mentira
    let (de, ate) = aceso.map_or((res.inicio, d.agora), |i| (res.inicio + i as i64 * res.passo, res.inicio + (i as i64 + 1) * res.passo));
    if res.trechos.iter().any(|t| !t.apagado && t.de.0 < ate && t.ate.0 > de) {
        escreve(r, &format!("Carregou {}% ({} Wh)", num(soma.carregou, 1), wh(soma.carregou)), Some(VERDE), fg, false);
        escreve(r, &format!("Gastou {}% ({} Wh)", num(soma.gastou, 1), wh(soma.gastou)), Some(LARANJA), fg, false);
    } else {
        escreve(r, "Sem registro: PC desligado ou suspenso", None, fraco, false);
    }

    let fy = ly + 18.0 * s;
    let mut pe = Vec::new();
    match aceso {
        Some(i) => {
            let t = res.inicio + i as i64 * res.passo;
            let w: Vec<f32> = d.potencia.iter().filter(|p| p.0 >= t && p.0 < t + res.passo).map(|p| p.1).collect();
            if !w.is_empty() {
                pe.push(format!("Média de {} W, pico de {} W", num(w.iter().sum::<f32>() / w.len() as f32, 1), num(w.iter().copied().fold(0.0, f32::max), 1)));
            }
        }
        None => {
            if res.apagado.abs() >= 0.5 {
                pe.push(format!("PC desligado ou suspenso: {}{}%", if res.apagado > 0.0 { "+" } else { "−" }, num(res.apagado.abs(), 0)));
            }
            if d.nova_wh > 0.0 {
                pe.push(format!("Saúde {:.0}% ({} de {} Wh)", d.cheia_wh / d.nova_wh * 100.0, num(d.cheia_wh, 1), num(d.nova_wh, 1)));
            }
            if d.ciclos > 0 {
                pe.push(format!("{} ciclos", d.ciclos));
            }
        }
    }
    r.text(&pe.join(" · "), Rect::new(a.x, fy, a.w, 16.0 * s), 10.5 * s, fraco, Align::Left, false);
    alvos
}

/// Um dia de uso para as imagens de teste.
pub fn exemplo() -> Dados {
    let agora = 1_798_567_200; // 29/12/2026, 15:00 em Brasília
    let mut carga = Vec::new();
    let mut potencia = Vec::new();
    let mut p = 96.0;
    for m in 0..(26 * 60) {
        let t = agora - 26 * 3600 + m * 60;
        let h = m / 60;
        if (9..18).contains(&h) {
            continue; // noite: desligado
        }
        if h == 18 && m % 60 == 0 {
            p -= 6.0;
        }
        let ligado = (4..6).contains(&h) || (21..23).contains(&h);
        p = (p + if ligado { 0.55 } else { -0.18 - 0.08 * (m as f32 * 0.05).sin() }).clamp(5.0, 100.0);
        carga.push((t, p));
        potencia.push((t, if ligado { 31.0 } else { 11.0 + 4.0 * (m as f32 * 0.05).sin() }));
    }
    Dados { agora, fuso: -3 * 3600, pct: p, estado: Estado::Usando, watts: 12.4, falta_s: 7500, cheia_wh: 36.4, nova_wh: 50.5, ciclos: 458, limite: None, carga, potencia }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn dados(carga: Vec<(i64, f32)>, potencia: Vec<(i64, f32)>, agora: i64, pct: f32, estado: Estado) -> Dados {
        Dados { agora, fuso: 0, pct, estado, carga, potencia, ..exemplo() }
    }

    #[test]
    fn separa_carregou_gastou_e_desligado() {
        const H: i64 = 3600;
        let ligado = |de: i64, ate: i64| (de..=ate).step_by(30).map(|t| (t, 10.0));
        // gasta 10% entre 1h e 3h, desligado até 10h (−5%), carrega 20% até 11h
        let pot = ligado(H, 3 * H).chain(ligado(10 * H, 11 * H)).collect();
        let d = dados(vec![(H, 80.0), (3 * H, 70.0), (10 * H, 65.0), (11 * H, 85.0)], pot, 11 * H, 85.0, Estado::Carregando);
        let r = resumir(&d, 1);
        let soma = |f: fn(&Balde) -> f32| r.baldes.iter().map(f).sum::<f32>();
        assert!((soma(|b| b.gastou) - 10.0).abs() < 0.01 && (soma(|b| b.carregou) - 20.0).abs() < 0.01);
        assert!((r.apagado + 5.0).abs() < 0.01);
        // 1h–2h gastou metade; a última coluna é a de agora (11h–12h)
        let i = |h: i64| ((h * H - r.inicio) / H) as usize;
        assert!((r.baldes[i(1)].gastou - 5.0).abs() < 0.01 && (r.baldes[i(10)].carregou - 20.0).abs() < 0.01);
        assert_eq!(i(11), r.baldes.len() - 1);
    }

    #[test]
    fn corta_no_comeco_e_vai_ate_agora() {
        // 2 h gastando 1%/3 min: em 60 minutos cabem só os 20% da última hora
        let carga = (0..40).map(|k| (k * 180, 90.0 - k as f32)).collect();
        let pot = (0..240).map(|k| (k * 30, 12.0)).collect();
        // arredondada para cima do último ponto: não pode contar como carga
        let d = dados(carga, pot, 7199, 51.4, Estado::Usando);
        let r = resumir(&d, 0);
        assert!(r.baldes.iter().all(|b| b.carregou == 0.0));
        assert!((r.baldes.iter().map(|b| b.gastou).sum::<f32>() - 19.0).abs() < 0.1);
        assert!(r.trechos[0].de.0 >= r.inicio);
        // sem histórico também não quebra
        assert!(resumir(&dados(vec![], vec![], 7199, 50.0, Estado::Usando), 2).trechos.is_empty());
    }

    #[test]
    fn textos() {
        assert_eq!((duracao(1921), duracao(3900)), ("32 min".to_string(), "1 h 05".to_string()));
        let d = exemplo();
        assert_eq!((hora(&d, d.agora), dia(&d, d.agora)), ("15:00".to_string(), "ter 29/12".to_string()));
        assert_eq!(frase(&d), "Usando 12,4 W · acaba em 2 h 05");
    }

    /// `ILHOTA_FOTOS=pasta cargo test bateria -- --ignored`: as três faixas e os níveis do ícone.
    #[test]
    #[ignore]
    fn fotos() {
        let Ok(pasta) = std::env::var("ILHOTA_FOTOS") else { return };
        let mut r = Renderer::new(840, 1000, 2.0, "").unwrap();
        for f in 0..3 {
            clicar(Alvo::Faixa(f));
            r.begin();
            r.fill([0.10, 0.10, 0.12, 1.0]);
            painel(&mut r, Rect::new(24.0, 20.0, 792.0, 480.0), Some(&exemplo()), [1.0; 4], [0.36, 0.72, 1.0, 1.0], (f > 0).then_some(Alvo::Balde(5 - f)));
            for (i, (p, c)) in [(100.0, false), (54.0, false), (28.0, false), (9.0, false), (54.0, true), (3.0, true)].into_iter().enumerate() {
                icone(&mut r, Rect::new(30.0 + i as f32 * 130.0, 560.0, 100.0, 50.0), p, c, [1.0; 4]);
            }
            r.save_png(&format!("{pasta}/bateria-{f}.png")).unwrap();
        }
        clicar(Alvo::Faixa(1));
    }
}
