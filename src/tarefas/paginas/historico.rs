//! Página "Histórico": o que `gravacao.rs` guardou, com pílulas de métrica,
//! gráfico com eixo de tempo, navegador e a tabela de processos de um instante.
//! A leitura do disco roda numa thread (`Vigia`).

use super::servicos::comum::Vigia;
use crate::render::{with_alpha, Align, Color, Rect};
use crate::tarefas::base::*;
use crate::tarefas::gravacao::{self, Linha, Ponto, CPU, DISCO, GPU, MEM, MEM_TOTAL, PASSO_S, REDE};
use crate::tarefas::pagina::{Dados, Efeito, Pagina};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const FAIXAS: [(i64, &str); 4] = [(300, "5 min"), (10_800, "3 h"), (86_400, "1 dia"), (259_200, "3 dias")];
/// (nome, cor) de cada métrica, na ordem das pílulas.
const METRICAS: [(&str, Color); 5] = [("CPU", cor::CPU), ("Memória", cor::MEM), ("Disco", cor::DISCO), ("Rede", cor::REDE), ("GPU", cor::GPU)];
const SERIE: [usize; 5] = [CPU, MEM, DISCO, REDE, GPU];
// `Id::Botao`
const VIVO: u16 = 1;
const ANTES: u16 = 2;
const DEPOIS: u16 = 3;
/// `Id::Botao(FAIXA + i)` e `Id::Item(i)` (métrica).
const FAIXA: u16 = 10;
// `Id::Barra` (o 0 é a rolagem da tabela)
const GRAFICO: u8 = 1;
const NAVEGADOR: u8 = 2;

type Amostras = Vec<(i64, [i64; 6])>;

/// O que ler do disco.
#[derive(Clone, Copy, Default)]
struct Pedido {
    ini: i64,
    fim: i64,
    momento: Option<i64>,
}

#[derive(Default)]
struct Carga {
    pedido: Pedido,
    series: Amostras,
    /// O ponto do instante escolhido (ou o mais novo), com os processos.
    momento: Option<Ponto>,
    primeiro: Option<i64>,
    fuso: i64,
}

fn carregar(p: Pedido) -> Carga {
    let pasta = gravacao::pasta();
    let fuso = gravacao::fuso();
    let series = gravacao::ler_series(&pasta, p.ini, p.fim, fuso);
    let momento = p.momento.or(series.last().map(|s| s.0)).and_then(|t| gravacao::ler_momento(&pasta, t, fuso));
    Carga { pedido: p, series, momento, primeiro: gravacao::primeiro(&pasta), fuso }
}

#[derive(Default)]
pub struct Historico {
    vigia: Vigia<Carga>,
    pedido: Arc<Mutex<Pedido>>,
    carga: Option<Carga>,
    /// Falta pedir a leitura (mudou faixa, fim ou instante).
    sujo: bool,
    faixa: usize,
    /// Fim da faixa quando congelada; `None` = ao vivo.
    fim: Option<i64>,
    /// Trecho ampliado dentro da faixa.
    zoom: Option<(i64, i64)>,
    momento: Option<i64>,
    metrica: usize,
    /// Coluna da tabela (`None` = CPU) e ordem invertida.
    col: Option<usize>,
    inverte: bool,
    rol: Rolagem,
    area_grafico: Rect,
    area_nav: Rect,
}

/// Do pedido à tela: (início, fim) mostrados no gráfico.
fn vista(zoom: Option<(i64, i64)>, p: Pedido) -> (i64, i64) {
    zoom.map_or((p.ini, p.fim), |(a, b)| (a.clamp(p.ini, p.fim), b.clamp(p.ini, p.fim)))
}

/// Trechos contínuos com a média de cada balde de `balde` s: [(t, valor)].
fn reduzir(series: &[(i64, [i64; 6])], k: usize, balde: i64) -> Vec<Vec<(i64, f32)>> {
    let validos: Vec<(i64, i64)> = series.iter().map(|p| (p.0, p.1[k])).filter(|p| p.1 >= 0).collect();
    let ts: Vec<i64> = validos.iter().map(|p| p.0).collect();
    let limite = (PASSO_S as i64 * 2 + 2).max(balde * 2);
    gravacao::trechos(&ts, limite)
        .into_iter()
        .map(|(a, b)| {
            let mut out: Vec<(i64, i64, i64, i64)> = Vec::new();
            for &(t, v) in &validos[a..b] {
                let n = t.div_euclid(balde);
                match out.last_mut() {
                    Some(u) if u.0 == n => (u.2, u.3) = (u.2 + v, u.3 + 1),
                    _ => out.push((n, t, v, 1)),
                }
            }
            out.into_iter().map(|(_, t, soma, q)| (t, soma as f32 / q as f32)).collect()
        })
        .collect()
}

/// Teto do eixo vertical e o texto de um valor da métrica.
fn teto(metrica: usize, maior: f32, mem_total: f32) -> f32 {
    match metrica {
        // por mil, de 20 em 20%: a grade de 4 linhas cai em números redondos
        0 | 4 => ((maior / 200.0).ceil() * 200.0).clamp(200.0, 1000.0),
        1 => mem_total.max(maior).max(1.0),
        // KB/s: próxima potência de 2 a partir de 128
        _ => (maior.max(128.0) as u64).next_power_of_two() as f32,
    }
}

fn valor(metrica: usize, v: f32) -> String {
    match metrica {
        0 | 4 => pct(v / 1000.0),
        1 => bytes(v as f64 * 1_048_576.0),
        _ => taxa(v as f64 * 1024.0),
    }
}

fn hora(t: i64, fuso: i64, segundos: bool) -> String {
    let s = (t + fuso).rem_euclid(86400);
    if segundos {
        format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 3600, s / 60 % 60)
    }
}

fn dia_e_hora(t: i64, fuso: i64) -> String {
    let (_, m, d) = gravacao::data((t + fuso).div_euclid(86400));
    format!("{d:02}/{m:02} {}", hora(t, fuso, true))
}

impl Historico {
    fn ao_vivo(&self) -> bool {
        self.fim.is_none() && self.momento.is_none()
    }

    fn pedido_atual(&self) -> Pedido {
        let fim = self.fim.unwrap_or_else(gravacao::agora);
        Pedido { ini: fim - FAIXAS[self.faixa].0, fim, momento: self.momento }
    }

    /// A faixa que o gráfico mostra agora.
    fn mostrado(&self) -> Option<(i64, i64)> {
        self.carga.as_ref().map(|c| vista(self.zoom, c.pedido))
    }

    fn escolher_instante(&mut self, x: f32) {
        let Some((a, b)) = self.mostrado() else { return };
        let r = self.area_grafico;
        let t = a + ((x - r.x) / r.w.max(1.0) * (b - a) as f32) as i64;
        let Some(c) = &self.carga else { return };
        let Some(t) = c.series.iter().map(|p| p.0).filter(|p| (a..=b).contains(p)).min_by_key(|p| (p - t).abs()) else { return };
        if self.momento != Some(t) {
            // congela a faixa, para o instante não sair da tela
            self.fim = Some(c.pedido.fim);
            self.momento = Some(t);
            self.sujo = true;
        }
    }

    /// Centraliza o trecho ampliado em `x` do navegador.
    fn mover_zoom(&mut self, x: f32) {
        let (Some((a, b)), Some(p)) = (self.mostrado(), self.carga.as_ref().map(|c| c.pedido)) else { return };
        let r = self.area_nav;
        let meio = p.ini + ((x - r.x) / r.w.max(1.0) * (p.fim - p.ini) as f32) as i64;
        let larg = b - a;
        if larg >= p.fim - p.ini {
            return;
        }
        let ini = (meio - larg / 2).clamp(p.ini, p.fim - larg);
        self.fim = Some(p.fim);
        self.zoom = Some((ini, ini + larg));
    }

    fn pilulas(&mut self, ui: &mut Ui, area: Rect, ponto: Option<&[i64; 6]>) {
        let mut x = area.x;
        for (i, (nome, c)) in METRICAS.iter().enumerate() {
            let v = ponto.map(|s| s[SERIE[i]]).filter(|v| *v >= 0).map_or("—".into(), |v| valor(i, v as f32));
            let rc = Rect::new(x, area.y, ui.px(168.0), area.h);
            let id = Id::Item(i as u16);
            if i == self.metrica || ui.sobre(id) {
                let raio = ui.px(6.0);
                ui.r.round_rect(rc, raio, if i == self.metrica { with_alpha(*c, 0.14) } else { cor::HOVER });
            }
            let q = ui.px(10.0);
            let raio = ui.px(2.0);
            ui.r.round_rect(Rect::new(rc.x + ui.px(12.0), rc.y + (rc.h - q) / 2.0, q, q), raio, *c);
            ui.texto(nome, Rect::new(rc.x + ui.px(32.0), rc.y, ui.px(70.0), rc.h), 13.0, cor::TEXTO, Align::Left);
            ui.forte(&v, Rect::new(rc.x + ui.px(96.0), rc.y, rc.w - ui.px(104.0), rc.h), 13.0, cor::TEXTO, Align::Right);
            ui.hit(rc, id);
            x += rc.w + ui.px(6.0);
        }
    }

    fn grafico(&mut self, ui: &mut Ui, cartao: Rect) {
        ui.cartao(cartao);
        let (nome, c) = METRICAS[self.metrica];
        let k = SERIE[self.metrica];
        ui.forte(nome, Rect::new(cartao.x + ui.px(64.0), cartao.y + ui.px(8.0), ui.px(200.0), ui.px(22.0)), 13.0, cor::TEXTO, Align::Left);
        let g = Rect::new(cartao.x + ui.px(70.0), cartao.y + ui.px(40.0), cartao.w - ui.px(88.0), (cartao.h - ui.px(114.0)).max(1.0));
        let nav = Rect::new(cartao.x + ui.px(270.0), cartao.y + cartao.h - ui.px(42.0), cartao.w - ui.px(284.0), ui.px(32.0));
        (self.area_grafico, self.area_nav) = (g, nav);
        let itens: Vec<(&str, Id)> = FAIXAS.iter().enumerate().map(|(i, f)| (f.1, Id::Botao(FAIXA + i as u16))).collect();
        ui.segmentado(cartao.x + ui.px(12.0), nav.y + ui.px(1.0), &itens, self.faixa);
        let (Some((a, b)), Some(carga)) = (self.mostrado(), self.carga.as_ref()) else {
            ui.texto("Carregando…", g, 13.0, cor::TEXTO2, Align::Center);
            return;
        };
        let p = carga.pedido;
        let dur = (b - a).max(1);
        let balde = (dur / (g.w / (2.0 * ui.r.scale)).max(1.0) as i64).max(PASSO_S as i64);
        let trechos = reduzir(&carga.series, k, balde);
        let maior = trechos.iter().flatten().filter(|p| (a..=b).contains(&p.0)).fold(0.0f32, |m, p| m.max(p.1));
        let mem_total = carga.series.last().map_or(0.0, |s| s.1[MEM_TOTAL] as f32);
        let max = teto(self.metrica, maior, mem_total);
        let xt = |t: i64| g.x + (t - a) as f32 / dur as f32 * g.w;
        let y = |v: f32| g.y + g.h - (v / max).clamp(0.0, 1.0) * g.h;

        // grade e eixos
        for i in 0..=4 {
            let gy = g.y + g.h * i as f32 / 4.0;
            ui.traco_h(g.x, gy, g.w);
            let rc = Rect::new(cartao.x + ui.px(4.0), gy - ui.px(9.0), g.x - cartao.x - ui.px(10.0), ui.px(18.0));
            ui.texto(&valor(self.metrica, max * (4 - i) as f32 / 4.0).replace(",0%", "%"), rc, 11.0, cor::TEXTO3, Align::Right);
        }
        let passo = [30, 60, 300, 900, 1800, 3600, 10_800, 21_600, 43_200, 86_400].into_iter().find(|p| dur / p <= 9).unwrap_or(86_400);
        let mut t = (a + carga.fuso + passo - 1).div_euclid(passo) * passo - carga.fuso;
        while t <= b {
            let x = xt(t).round();
            let um = ui.px(1.0);
            ui.r.round_rect(Rect::new(x, g.y, um, g.h), 0.0, cor::TRACO);
            let mut s = hora(t, carga.fuso, passo < 60);
            if dur > 86_400 {
                let (_, m, d) = gravacao::data((t + carga.fuso).div_euclid(86400));
                s = format!("{d:02}/{m:02} {s}");
            }
            ui.texto(&s, Rect::new(x - ui.px(45.0), g.y + g.h + ui.px(4.0), ui.px(90.0), ui.px(18.0)), 11.0, cor::TEXTO3, Align::Center);
            t += passo;
        }

        ui.r.push_clip(g);
        // lacunas: o que fica antes, entre e depois dos trechos, hachurado
        let mut antes = a;
        for (ini, fim) in trechos.iter().filter_map(|t| Some((t.first()?.0, t.last()?.0))).chain([(b, b)]) {
            if ini - antes > (PASSO_S as i64 * 2 + 2).max(balde * 2) {
                let r = Rect::new(xt(antes), g.y, xt(ini) - xt(antes), g.h);
                ui.r.push_clip(r);
                let passo = ui.px(12.0);
                let mut x = r.x - r.h;
                while x < r.x + r.w {
                    ui.r.stroke_poly(&[(x, r.y + r.h), (x + r.h, r.y)], false, ui.r.scale, cor::TRACO, 0);
                    x += passo;
                }
                if r.w > ui.px(90.0) {
                    ui.texto("Sem registro", r, 12.0, cor::TEXTO3, Align::Center);
                }
                ui.r.pop_clip();
            }
            antes = antes.max(fim);
        }
        // degraus: cada ponto vale até o próximo
        for trecho in &trechos {
            let mut pts: Vec<(f32, f32)> = Vec::new();
            for &(t, v) in trecho {
                if let Some(&(_, ya)) = pts.last() {
                    pts.push((xt(t), ya));
                }
                pts.push((xt(t), y(v)));
            }
            let Some(&(ux, uy)) = pts.last() else { continue };
            pts.push((ux + balde as f32 / dur as f32 * g.w, uy));
            #[cfg(windows)]
            {
                let mut area = pts.clone();
                area.push((pts[pts.len() - 1].0, g.y + g.h));
                area.push((pts[0].0, g.y + g.h));
                ui.r.fill_poly(&area, with_alpha(c, 0.13));
            }
            #[cfg(not(windows))]
            ui.r.sob_curva(&pts, g.y + g.h, with_alpha(c, 0.13));
            ui.r.stroke_poly(&pts, false, 1.4 * ui.r.scale, c, 0);
        }
        if let Some(t) = self.momento.filter(|t| (a..=b).contains(t)) {
            let um = ui.px(1.0);
            ui.r.round_rect(Rect::new(xt(t).round(), g.y, um, g.h), 0.0, cor::TEXTO2);
        }
        ui.r.pop_clip();
        ui.hit(g, Id::Barra(GRAFICO));

        // navegador: a faixa inteira, com a caixa do trecho mostrado
        ui.moldura(nav, 6.0, cor::FUNDO, cor::BORDA);
        let total = (p.fim - p.ini).max(1);
        let xn = |t: i64| nav.x + (t - p.ini) as f32 / total as f32 * nav.w;
        let balde = (total / (nav.w / 2.0).max(1.0) as i64).max(PASSO_S as i64);
        let todos = reduzir(&carga.series, k, balde);
        let max = teto(self.metrica, todos.iter().flatten().fold(0.0, |m, p| m.max(p.1)), mem_total);
        for trecho in &todos {
            let pts: Vec<(f32, f32)> = trecho.iter().map(|&(t, v)| (xn(t), nav.y + nav.h - ui.px(4.0) - (v / max).clamp(0.0, 1.0) * (nav.h - ui.px(8.0)))).collect();
            if pts.len() > 1 {
                ui.r.stroke_poly(&pts, false, ui.r.scale, with_alpha(c, 0.8), 0);
            }
        }
        let caixa = Rect::new(xn(a), nav.y, (xn(b) - xn(a)).max(ui.px(4.0)), nav.h);
        let raio = ui.px(6.0);
        ui.r.round_rect(caixa, raio, with_alpha(cor::DESTAQUE, 0.1));
        for (bx, bw) in [(caixa.x, ui.px(2.0)), (caixa.x + caixa.w - ui.px(2.0), ui.px(2.0))] {
            ui.r.round_rect(Rect::new(bx, caixa.y, bw, caixa.h), 0.0, cor::DESTAQUE);
        }
        ui.hit(nav, Id::Barra(NAVEGADOR));
    }

    fn processos(&mut self, ui: &mut Ui, cartao: Rect) {
        ui.cartao(cartao);
        let carga = self.carga.as_ref();
        let fuso = carga.map_or(0, |c| c.fuso);
        let ponto = carga.and_then(|c| c.momento.as_ref());
        let titulo = match ponto {
            Some(p) if self.momento.is_some() => format!("Processos em {}", dia_e_hora(p.t, fuso)),
            _ => "Processos mais recentes".into(),
        };
        ui.forte(&titulo, Rect::new(cartao.x + ui.px(16.0), cartao.y + ui.px(8.0), cartao.w / 2.0, ui.px(24.0)), 13.5, cor::TEXTO, Align::Left);
        let primeiro = carga.and_then(|c| c.primeiro).map_or("Ainda não há registro".into(), |t| format!("Primeiro registro: {}", dia_e_hora(t, fuso)));
        ui.texto(&primeiro, Rect::new(cartao.x, cartao.y + ui.px(8.0), cartao.w - ui.px(16.0), ui.px(24.0)), 12.0, cor::TEXTO3, Align::Right);
        let um = ui.px(1.0);
        let h = ui.px(38.0);
        let dentro = Rect::new(cartao.x + um, cartao.y + h, cartao.w - 2.0 * um, (cartao.h - h - um).max(0.0));
        let mut linhas: Vec<Linha> = ponto.map_or(Vec::new(), |p| p.p.clone());
        linhas.sort_by(|a, b| {
            let o = match self.col.unwrap_or(1) {
                0 => a.0.to_lowercase().cmp(&b.0.to_lowercase()),
                2 => b.3.cmp(&a.3),
                3 => b.4.cmp(&a.4),
                4 => b.5.cmp(&a.5),
                _ => b.2.cmp(&a.2),
            };
            if self.inverte { o.reverse() } else { o }
        });
        let col = |titulo, largura, alinhar| Coluna { titulo, total: None, largura, alinhar };
        let colunas = [col("Nome", 0.0, Align::Left), col("CPU", 110.0, Align::Right), col("Memória", 120.0, Align::Right), col("Disco", 120.0, Align::Right), col("GPU", 100.0, Align::Right)];
        ui.tabela(dentro, &colunas, (self.col.unwrap_or(1), (self.col == Some(0)) != self.inverte), linhas.len(), &mut self.rol, &|_| Estado::Normal, &mut |ui, i, linha, cel| {
            let Linha(exe, n, cpu, mem, disco, gpu) = &linhas[i];
            ui.texto(exe, cel[0], 13.0, cor::TEXTO, Align::Left);
            if *n > 1 {
                let x = cel[0].x + ui.largura(exe, 13.0) + ui.px(8.0);
                ui.texto(&format!("×{n}"), Rect::new(x, cel[0].y, ui.px(50.0), cel[0].h), 12.0, cor::TEXTO3, Align::Left);
            }
            let (mem_b, disco_b) = (*mem as f64 * 1_048_576.0, *disco as f64 * 1024.0);
            let numeros = [
                (pct(*cpu as f32 / 1000.0), calor(*cpu as f64 / 10.0, Calor::Percentual)),
                (bytes(mem_b), calor(mem_b, Calor::Memoria)),
                (taxa(disco_b), calor(disco_b, Calor::Taxa)),
                (pct(*gpu as f32 / 1000.0), calor(*gpu as f64 / 10.0, Calor::Percentual)),
            ];
            for ((txt, alfa), c) in numeros.into_iter().zip(&cel[1..]) {
                ui.celula_calor(linha, *c, alfa);
                ui.texto(&txt, *c, 12.5, cor::TEXTO, Align::Right);
            }
        });
    }
}

impl Pagina for Historico {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        self.vigia.desenhada();
        if self.carga.is_none() || self.sujo {
            if std::mem::take(&mut self.sujo) {
                self.vigia.recarregar();
            }
            self.amostra(d);
        }
        if let Some(c) = self.vigia.pronto() {
            self.carga = Some(c);
        }
        let ponto = self.carga.as_ref().and_then(|c| c.momento.as_ref()).map(|p| p.s);
        let h = ui.px(34.0);
        self.pilulas(ui, Rect::new(area.x, area.y, area.w, h), ponto.as_ref());
        if !d.ajustes.gravar {
            ui.texto("Gravação desligada em Ajustes", Rect::new(area.x, area.y, area.w - ui.px(4.0), h), 12.5, cor::CALOR, Align::Right);
        }
        let vao = ui.px(8.0);
        let gh = ((area.h - h - 2.0 * vao) * 0.6).round();
        let graf = Rect::new(area.x, area.y + h + vao, area.w, gh);
        self.grafico(ui, graf);
        let y = graf.y + graf.h + vao;
        self.processos(ui, Rect::new(area.x, y, area.w, area.y + area.h - y));
    }

    fn clicar(&mut self, id: Id, _d: &Dados) -> Efeito {
        match id {
            Id::Item(i) => self.metrica = (i as usize).min(METRICAS.len() - 1),
            Id::Botao(b) if (FAIXA..FAIXA + 4).contains(&b) => {
                self.faixa = (b - FAIXA) as usize;
                (self.zoom, self.sujo) = (None, true);
            }
            Id::Botao(VIVO) => (self.fim, self.zoom, self.momento, self.sujo) = (None, None, None, true),
            Id::Botao(b @ (ANTES | DEPOIS)) => {
                let passo = FAIXAS[self.faixa].0 * if b == ANTES { -1 } else { 1 };
                let fim = self.pedido_atual().fim + passo;
                self.fim = (fim < gravacao::agora()).then_some(fim);
                (self.zoom, self.momento, self.sujo) = (None, None, true);
            }
            Id::Coluna(i) => {
                self.inverte = self.col.unwrap_or(1) == i && !self.inverte;
                self.col = Some(i);
            }
            _ => {}
        }
        Efeito::Nada
    }

    fn arrastar(&mut self, id: Id, x: f32, y: f32) {
        match id {
            Id::Barra(GRAFICO) => self.escolher_instante(x),
            Id::Barra(NAVEGADOR) => self.mover_zoom(x),
            _ => self.rol.arrastar(y),
        }
    }

    fn roda(&mut self, delta: f32, x: f32, y: f32) {
        let g = self.area_grafico;
        if !g.contains(x, y) && !self.area_nav.contains(x, y) {
            self.rol.rolar(delta);
            return;
        }
        let (Some((a, b)), Some(p)) = (self.mostrado(), self.carga.as_ref().map(|c| c.pedido)) else { return };
        // ampliar em volta do ponteiro (no navegador, do meio)
        let f = if g.contains(x, y) { ((x - g.x) / g.w.max(1.0)) as f64 } else { 0.5 };
        let larg = (((b - a) as f64 * if delta < 0.0 { 0.75 } else { 1.0 / 0.75 }) as i64).clamp(60, p.fim - p.ini);
        if larg >= p.fim - p.ini {
            self.zoom = None;
            return;
        }
        let ini = (a + ((b - a - larg) as f64 * f) as i64).clamp(p.ini, p.fim - larg);
        self.fim = Some(p.fim);
        self.zoom = Some((ini, ini + larg));
    }

    fn botoes(&self, _d: &Dados) -> Vec<BotaoBarra> {
        let b = |id, icone, texto, marcado, ativo| BotaoBarra { id, icone, texto, marcado, ativo };
        vec![b(ANTES, '\u{E76B}', "", false, true), b(DEPOIS, '\u{E76C}', "", false, self.fim.is_some()), b(VIVO, '\u{EA3B}', "Ao vivo", self.ao_vivo() && self.zoom.is_none(), true)]
    }

    fn amostra(&mut self, _d: &Dados) {
        if let Ok(mut p) = self.pedido.lock() {
            *p = self.pedido_atual();
        }
        let pedido = self.pedido.clone();
        // faixas longas leem muito arquivo: atualizam com menos frequência
        let cada = Duration::from_secs(if self.faixa == 0 { PASSO_S } else { 30 });
        if let Some(c) = self.vigia.passo(cada, move || move |_| carregar(pedido.lock().map(|p| *p).unwrap_or_default())) {
            self.carga = Some(c);
        }
    }

    fn dados_falsos(&mut self) {
        // 15/01/2026 22:05:00, com o fuso zerado
        let fim = gravacao::dias(2026, 1, 15) * 86400 + 22 * 3600 + 5 * 60;
        let ini = fim - 300;
        let series: Amostras = (0..=60)
            .map(|i| ini + i * 5)
            // uma lacuna de 40 s
            .filter(|t| !(ini + 95..ini + 135).contains(t))
            .map(|t| {
                let f = (t - ini) as f32 * 0.11;
                let pico = if (ini + 200..ini + 215).contains(&t) { 380.0 } else { 0.0 };
                (t, [(170.0 + 70.0 * f.sin() + 40.0 * (f * 2.7).sin() + pico) as i64, 11_700 + (60.0 * f.sin()) as i64, 32_700, (330.0 + 250.0 * (f * 1.3).sin()) as i64, (288.0 + 200.0 * (f * 0.7).sin()) as i64, (95.0 + 40.0 * f.cos()) as i64])
            })
            .collect();
        let t = ini + 210;
        let s = series.iter().find(|p| p.0 == t).map_or([0; 6], |p| p.1);
        let l = |nome: &str, n, cpu, mem, disco, gpu| Linha(nome.into(), n, cpu, mem, disco, gpu);
        let p = vec![
            l("code.exe", 8, 220, 1480, 2400, 18),
            l("firefox.exe", 12, 110, 2730, 606, 280),
            l("msmpeng.exe", 1, 24, 310, 900, 0),
            l("spotify.exe", 5, 8, 420, 12, 0),
            l("explorer.exe", 1, 4, 190, 0, 0),
            l("System", 1, 11, 2, 6400, 0),
        ];
        self.carga = Some(Carga { pedido: Pedido { ini, fim, momento: Some(t) }, series, momento: Some(Ponto { t, s, p }), primeiro: Some(ini - 86_400 * 12), fuso: 0 });
        (self.momento, self.fim) = (Some(t), Some(fim));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduz_por_balde_e_mantem_a_lacuna() {
        let s: Amostras = [(100, 10), (105, 30), (110, 20), (200, 50), (205, -1)].iter().map(|&(t, v)| (t, [v, 0, 0, 0, 0, 0])).collect();
        let r = reduzir(&s, CPU, 10);
        assert_eq!(r, [vec![(100, 20.0), (110, 20.0)], vec![(200, 50.0)]]);
    }

    #[test]
    fn clicar_no_grafico_congela_no_instante() {
        let mut h = Historico::default();
        h.dados_falsos();
        (h.momento, h.fim) = (None, None);
        assert!(h.ao_vivo());
        h.area_grafico = Rect::new(0.0, 0.0, 300.0, 100.0);
        h.escolher_instante(150.0);
        let p = h.carga.as_ref().unwrap().pedido;
        assert_eq!((h.momento, h.fim), (Some(p.ini + 150), Some(p.fim)));
        assert!(!h.ao_vivo() && h.sujo);
        h.clicar(Id::Botao(VIVO), &Dados::default());
        assert!(h.ao_vivo());
    }
}
