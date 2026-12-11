//! Desenho (puro) do gerenciador de tarefas, no jeito do Windows 11: menu à
//! esquerda, "Processos" com o total no alto de cada coluna e "Desempenho" com
//! os gráficos. Devolve as áreas clicáveis.

use super::coleta::{Proc, Totais};
use crate::conexoes::desenho::Pal;
use crate::render::{with_alpha, Align, Color, Rect, Renderer};
use std::collections::{HashMap, HashSet, VecDeque};

const MENU_W: f32 = 168.0;
const TOPO_H: f32 = 56.0;
const CAB_H: f32 = 50.0;
const LINHA_H: f32 = 30.0;
const COL_W: f32 = 96.0;
const LADO_W: f32 = 210.0;
/// Pontos de cada gráfico (um por segundo).
pub const PONTOS: usize = 60;

pub const RECURSOS: [&str; 5] = ["CPU", "Memória", "Disco", "Rede", "GPU"];
const CORES: [Color; 5] = [[0.25, 0.65, 0.92, 1.0], [0.66, 0.48, 0.92, 1.0], [0.42, 0.76, 0.36, 1.0], [0.92, 0.55, 0.28, 1.0], [0.28, 0.72, 0.78, 1.0]];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Col {
    Nome,
    #[default]
    Cpu,
    Mem,
    Disco,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Sel {
    /// Todos os processos do mesmo programa (exe em minúsculas).
    Grupo(String),
    Proc(u32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acao {
    Aba(usize),
    Linha(usize),
    Abrir(usize),
    Ordenar(Col),
    Finalizar,
    Recurso(usize),
}

#[derive(Default)]
pub struct Vista {
    /// 0 = Processos, 1 = Desempenho.
    pub aba: usize,
    pub procs: Vec<Proc>,
    pub tot: Totais,
    pub hist: [VecDeque<f32>; 5],
    pub col: Col,
    /// Ordem invertida (clicar de novo na coluna).
    pub inverte: bool,
    pub busca: String,
    pub abertos: HashSet<String>,
    pub sel: Option<Sel>,
    pub rolagem: f32,
    pub recurso: usize,
    pub aviso: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Linha {
    Secao(&'static str, usize),
    /// Um programa: soma dos processos dele. `n` > 1 pode abrir.
    Grupo { exe: String, titulo: String, caminho: String, n: usize, aberto: bool, cpu: f32, mem: u64, disco: f64 },
    Filho { pid: u32, titulo: String, cpu: f32, mem: u64, disco: f64 },
}

struct Grupo<'a> {
    exe: String,
    procs: Vec<&'a Proc>,
}

impl<'a> Grupo<'a> {
    /// O processo que dá o nome: o da janela, se houver.
    fn principal(&self) -> &'a Proc {
        self.procs.iter().copied().find(|p| p.janela).unwrap_or(self.procs[0])
    }

    fn soma(&self) -> (f32, u64, f64) {
        (self.procs.iter().map(|p| p.cpu).sum(), self.procs.iter().map(|p| p.mem).sum(), self.procs.iter().map(|p| p.disco).sum())
    }
}

/// Linhas da lista: agrupa por exe, separa quem tem janela, filtra e ordena.
pub fn linhas(v: &Vista) -> Vec<Linha> {
    let busca = v.busca.to_lowercase();
    let mut grupos: Vec<Grupo> = Vec::new();
    let mut onde = HashMap::new();
    for p in &v.procs {
        let exe = p.exe.to_lowercase();
        let i = *onde.entry(exe.clone()).or_insert_with(|| {
            grupos.push(Grupo { exe, procs: Vec::new() });
            grupos.len() - 1
        });
        grupos[i].procs.push(p);
    }
    grupos.retain(|g| busca.is_empty() || g.exe.contains(&busca) || g.procs.iter().any(|p| p.titulo.to_lowercase().contains(&busca) || p.pid.to_string() == busca));
    let nome = |g: &Grupo| g.principal().titulo.to_lowercase();
    grupos.sort_by(|a, b| {
        let (x, y) = (a.soma(), b.soma());
        // números: o maior primeiro; nome: de A a Z
        let o = match v.col {
            Col::Nome => nome(a).cmp(&nome(b)),
            Col::Cpu => y.0.total_cmp(&x.0),
            Col::Mem => y.1.cmp(&x.1),
            Col::Disco => y.2.total_cmp(&x.2),
        };
        let o = if v.inverte { o.reverse() } else { o };
        o.then_with(|| nome(a).cmp(&nome(b)))
    });
    let mut out = Vec::new();
    for (rotulo, app) in [("Aplicativos", true), ("Processos em segundo plano", false)] {
        let secao: Vec<&Grupo> = grupos.iter().filter(|g| g.procs.iter().any(|p| p.janela) == app).collect();
        if secao.is_empty() {
            continue;
        }
        out.push(Linha::Secao(rotulo, secao.len()));
        for g in secao {
            let (cpu, mem, disco) = g.soma();
            let p = g.principal();
            let aberto = g.procs.len() > 1 && v.abertos.contains(&g.exe);
            out.push(Linha::Grupo { exe: g.exe.clone(), titulo: p.titulo.clone(), caminho: p.caminho.clone(), n: g.procs.len(), aberto, cpu, mem, disco });
            if aberto {
                let mut filhos = g.procs.clone();
                filhos.sort_by(|a, b| b.mem.cmp(&a.mem));
                out.extend(filhos.into_iter().map(|p| Linha::Filho { pid: p.pid, titulo: format!("{} ({})", p.titulo, p.pid), cpu: p.cpu, mem: p.mem, disco: p.disco }));
            }
        }
    }
    out
}

pub fn sel_de(l: &Linha) -> Option<Sel> {
    match l {
        Linha::Secao(..) => None,
        Linha::Grupo { exe, .. } => Some(Sel::Grupo(exe.clone())),
        Linha::Filho { pid, .. } => Some(Sel::Proc(*pid)),
    }
}

/// Os processos que "Finalizar tarefa" fecharia: (pid, exe).
pub fn alvos(v: &Vista) -> Vec<(u32, String)> {
    v.procs
        .iter()
        .filter(|p| match &v.sel {
            Some(Sel::Grupo(e)) => p.exe.to_lowercase() == *e,
            Some(Sel::Proc(id)) => p.pid == *id,
            None => false,
        })
        .map(|p| (p.pid, p.exe.clone()))
        .collect()
}

/// Fechar um destes derruba o Windows (ou a sessão): pede confirmação.
pub fn critico(pid: u32, exe: &str) -> bool {
    pid <= 4 || ["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "services.exe", "lsass.exe", "winlogon.exe", "dwm.exe"].contains(&exe.to_lowercase().as_str())
}

/// Bytes no jeito do Gerenciador: "1,8 GB", "420 MB".
pub fn bytes(b: f64) -> String {
    const MB: f64 = 1_048_576.0;
    if b >= MB * 1024.0 {
        format!("{:.1} GB", b / MB / 1024.0).replace('.', ",")
    } else if b >= MB * 100.0 {
        format!("{:.0} MB", b / MB)
    } else {
        format!("{:.1} MB", b / MB).replace('.', ",")
    }
}

fn taxa(b: f64) -> String {
    if b < 1_048_576.0 {
        format!("{:.0} KB/s", b / 1024.0)
    } else {
        format!("{:.1} MB/s", b / 1_048_576.0).replace('.', ",")
    }
}

fn pct(v: f32) -> String {
    format!("{:.1}%", v * 100.0).replace('.', ",")
}

fn mem_frac(t: &Totais) -> f32 {
    if t.mem_total > 0 {
        t.mem_usada as f32 / t.mem_total as f32
    } else {
        0.0
    }
}

/// Guarda a amostra no histórico dos gráficos.
pub fn registrar(v: &mut Vista) {
    let t = &v.tot;
    let vals = [t.cpu, mem_frac(t), t.disco_ativo, (t.net_baixar + t.net_enviar) as f32, t.gpu.unwrap_or(0.0)];
    for (h, val) in v.hist.iter_mut().zip(vals) {
        h.push_back(val);
        while h.len() > PONTOS {
            h.pop_front();
        }
    }
}

/// Quanto a lista pode rolar (px).
pub fn rolagem_max(v: &Vista, s: f32, altura: f32) -> f32 {
    (linhas(v).len() as f32 * LINHA_H * s - (altura - (TOPO_H + CAB_H) * s)).max(0.0)
}

/// Rolagem que mostra a linha `i`.
pub fn rolar_para(v: &Vista, i: usize, s: f32, altura: f32) -> f32 {
    let (topo, vis) = (i as f32 * LINHA_H * s, altura - (TOPO_H + CAB_H) * s);
    v.rolagem.min(topo).max(topo + LINHA_H * s - vis).max(0.0)
}

pub fn desenhar(r: &mut Renderer, p: &Pal, v: &Vista, hover: Option<Acao>) -> Vec<(Rect, Acao)> {
    let s = r.scale;
    let (w, h) = (r.width as f32, r.height as f32);
    let mut hits = Vec::new();
    r.begin();
    r.round_rect(Rect::new(0.0, 0.0, w, h), 0.0, p.bg);
    // menu à esquerda
    r.round_rect(Rect::new(0.0, 0.0, MENU_W * s, h), 0.0, p.side);
    for (i, (g, nome)) in [('\u{E8FD}', "Processos"), ('\u{E9D9}', "Desempenho")].into_iter().enumerate() {
        let rc = Rect::new(8.0 * s, (10.0 + i as f32 * 40.0) * s, (MENU_W - 16.0) * s, 36.0 * s);
        let a = Acao::Aba(i);
        if v.aba == i || hover == Some(a) {
            r.round_rect(rc, 6.0 * s, if v.aba == i { p.raised } else { p.hover });
        }
        if v.aba == i {
            r.round_rect(Rect::new(rc.x, rc.y + 9.0 * s, 3.0 * s, 18.0 * s), 1.5 * s, p.accent);
        }
        r.icon(g, Rect::new(rc.x + 8.0 * s, rc.y, 24.0 * s, rc.h), 14.0 * s, p.fg);
        r.text(nome, Rect::new(rc.x + 40.0 * s, rc.y, rc.w - 40.0 * s, rc.h), 13.0 * s, p.fg, Align::Left, v.aba == i);
        hits.push((rc, a));
    }
    let area = Rect::new(MENU_W * s, 0.0, w - MENU_W * s, h);
    if v.aba == 0 {
        processos(r, p, v, hover, area, &mut hits);
    } else {
        desempenho(r, p, v, hover, area, &mut hits);
    }
    hits
}

fn processos(r: &mut Renderer, p: &Pal, v: &Vista, hover: Option<Acao>, area: Rect, hits: &mut Vec<(Rect, Acao)>) {
    let s = r.scale;
    let (x, w) = (area.x, area.w);
    r.text("Processos", Rect::new(x + 16.0 * s, 0.0, 120.0 * s, TOPO_H * s), 18.0 * s, p.fg, Align::Left, true);
    let bt = Rect::new(x + w - 144.0 * s, 12.0 * s, 132.0 * s, 32.0 * s);
    let ligado = v.sel.is_some();
    r.round_rect(bt, 6.0 * s, if ligado && hover == Some(Acao::Finalizar) { p.sel } else { p.raised });
    r.text("Finalizar tarefa", bt, 12.5 * s, if ligado { p.fg } else { p.dim }, Align::Center, false);
    hits.push((bt, Acao::Finalizar));
    let info = Rect::new(x + 140.0 * s, 12.0 * s, bt.x - x - 152.0 * s, 32.0 * s);
    if let Some(a) = &v.aviso {
        r.text(a, info, 12.0 * s, p.erro, Align::Left, false);
    } else {
        r.round_rect(info, 6.0 * s, p.field);
        let (txt, cor) = if v.busca.is_empty() { ("Digite para pesquisar", p.dim) } else { (v.busca.as_str(), p.fg) };
        r.text(txt, Rect::new(info.x + 12.0 * s, info.y, info.w - 24.0 * s, info.h), 12.5 * s, cor, Align::Left, false);
    }

    // cabeçalho: o total grande em cima, o nome da coluna embaixo
    let fim = x + w - 12.0 * s;
    let cx = |i: usize| fim - (3 - i) as f32 * COL_W * s;
    let y = TOPO_H * s;
    let cols = [(Col::Cpu, "CPU", v.tot.cpu), (Col::Mem, "Memória", mem_frac(&v.tot)), (Col::Disco, "Disco", v.tot.disco_ativo)];
    let seta = |c: Col| if v.col != c { "" } else if v.inverte { " ▴" } else { " ▾" };
    let nome = Rect::new(x + 8.0 * s, y, cx(0) - x - 8.0 * s, CAB_H * s);
    r.text(&format!("Nome{}", seta(Col::Nome)), Rect::new(x + 16.0 * s, y + 27.0 * s, 200.0 * s, 17.0 * s), 12.0 * s, p.dim, Align::Left, false);
    hits.push((nome, Acao::Ordenar(Col::Nome)));
    for (i, (c, rot, tot)) in cols.into_iter().enumerate() {
        let rc = Rect::new(cx(i), y, COL_W * s, CAB_H * s);
        if hover == Some(Acao::Ordenar(c)) {
            r.round_rect(rc, 4.0 * s, p.hover);
        }
        r.text(&format!("{:.0}%", tot * 100.0), Rect::new(rc.x, rc.y + 3.0 * s, rc.w - 9.0 * s, 24.0 * s), 18.0 * s, p.fg, Align::Right, true);
        r.text(&format!("{rot}{}", seta(c)), Rect::new(rc.x, rc.y + 28.0 * s, rc.w - 9.0 * s, 16.0 * s), 11.5 * s, p.dim, Align::Right, false);
        hits.push((rc, Acao::Ordenar(c)));
    }
    r.round_rect(Rect::new(x, y + CAB_H * s - s, w, s), 0.0, p.line);

    let topo = (TOPO_H + CAB_H) * s;
    r.push_clip(Rect::new(x, topo, w, area.h - topo));
    for (i, l) in linhas(v).iter().enumerate() {
        let ly = topo + i as f32 * LINHA_H * s - v.rolagem;
        if ly + LINHA_H * s <= topo || ly >= area.h {
            continue;
        }
        let rc = Rect::new(x + 8.0 * s, ly, w - 16.0 * s, LINHA_H * s);
        let (titulo, recuo, cpu, mem, disco, icone) = match l {
            Linha::Secao(t, n) => {
                r.text(&format!("{t} ({n})"), Rect::new(x + 16.0 * s, ly + 4.0 * s, 320.0 * s, rc.h - 4.0 * s), 13.0 * s, p.fg, Align::Left, true);
                continue;
            }
            Linha::Grupo { titulo, n, cpu, mem, disco, caminho, .. } => (if *n > 1 { format!("{titulo} ({n})") } else { titulo.clone() }, 0.0, *cpu, *mem, *disco, Some(caminho.as_str())),
            Linha::Filho { titulo, cpu, mem, disco, .. } => (titulo.clone(), 22.0, *cpu, *mem, *disco, None),
        };
        if v.sel.is_some() && sel_de(l) == v.sel {
            r.round_rect(rc, 4.0 * s, p.sel);
        } else if matches!(hover, Some(Acao::Linha(j) | Acao::Abrir(j)) if j == i) {
            r.round_rect(rc, 4.0 * s, p.hover);
        }
        // só a parte visível responde ao clique
        let toque = Rect::new(rc.x, ly.max(topo), rc.w, (ly + rc.h).min(area.h) - ly.max(topo));
        hits.push((toque, Acao::Linha(i)));
        if let Linha::Grupo { n, aberto, .. } = l {
            if *n > 1 {
                let seta = Rect::new(x + 10.0 * s, ly, 20.0 * s, rc.h);
                r.icon(if *aberto { '\u{E70D}' } else { '\u{E76C}' }, seta, 8.0 * s, p.dim);
                hits.push((Rect::new(seta.x, toque.y, seta.w, toque.h), Acao::Abrir(i)));
            }
        }
        let ix = x + (32.0 + recuo) * s;
        if let Some(c) = icone {
            let ir = Rect::new(ix, ly + 7.0 * s, 16.0 * s, 16.0 * s);
            if r.has_image(c) {
                r.draw_image(c, ir, 1.0);
            } else {
                r.round_rect(ir, 3.0 * s, p.raised);
            }
        }
        let tx = ix + 24.0 * s;
        r.text(&titulo, Rect::new(tx, ly, cx(0) - tx - 8.0 * s, rc.h), 12.5 * s, p.fg, Align::Left, false);
        // células mais fortes quanto maior o uso (o mapa de calor do Gerenciador)
        let celulas = [(pct(cpu), cpu * 4.0), (bytes(mem as f64), mem as f32 / v.tot.mem_total.max(1) as f32 * 6.0), (taxa(disco), disco as f32 / 20_000_000.0)];
        for (k, (txt, forca)) in celulas.into_iter().enumerate() {
            let c = Rect::new(cx(k) + s, ly + s, COL_W * s - 2.0 * s, rc.h - 2.0 * s);
            r.round_rect(c, 3.0 * s, with_alpha(p.accent, 0.07 + 0.45 * forca.clamp(0.0, 1.0)));
            r.text(&txt, Rect::new(c.x, c.y, c.w - 8.0 * s, c.h), 12.0 * s, p.fg, Align::Right, false);
        }
    }
    r.pop_clip();
}

/// Linha e área de um histórico (0..`max`) dentro de `rc`, o mais novo à direita.
fn grafico(r: &mut Renderer, rc: Rect, h: &VecDeque<f32>, max: f32, cor: Color, largura: f32) {
    if h.len() < 2 {
        return;
    }
    let passo = rc.w / (PONTOS - 1) as f32;
    let ini = rc.x + rc.w - passo * (h.len() - 1) as f32;
    let pts: Vec<(f32, f32)> = h.iter().enumerate().map(|(i, v)| (ini + i as f32 * passo, rc.y + rc.h - (v / max.max(f32::EPSILON)).clamp(0.0, 1.0) * rc.h)).collect();
    let mut area = pts.clone();
    area.push((rc.x + rc.w, rc.y + rc.h));
    area.push((ini, rc.y + rc.h));
    r.fill_poly(&area, with_alpha(cor, 0.18));
    for par in pts.windows(2) {
        let meio = ((par[0].0 + par[1].0) / 2.0, (par[0].1 + par[1].1) / 2.0);
        r.stroke_curve(par[0], meio, par[1], largura, cor);
    }
}

fn desempenho(r: &mut Renderer, p: &Pal, v: &Vista, hover: Option<Acao>, area: Rect, hits: &mut Vec<(Rect, Acao)>) {
    let s = r.scale;
    let t = &v.tot;
    r.text("Desempenho", Rect::new(area.x + 16.0 * s, 0.0, 200.0 * s, TOPO_H * s), 18.0 * s, p.fg, Align::Left, true);
    // a rede não tem teto fixo: o gráfico usa o pico dos últimos 60 s (no mínimo 100 KB/s)
    let pico = v.hist[3].iter().copied().fold(102_400.0f32, f32::max);
    let teto = |i: usize| if i == 3 { pico } else { 1.0 };
    let resumo = [
        format!("{:.0}%", t.cpu * 100.0),
        format!("{} ({:.0}%)", bytes(t.mem_usada as f64), mem_frac(t) * 100.0),
        format!("{:.0}%", t.disco_ativo * 100.0),
        format!("↓ {}  ↑ {}", taxa(t.net_baixar), taxa(t.net_enviar)),
        match (t.gpu, t.gpu_temp) {
            (Some(u), Some(c)) => format!("{:.0}% ({c} °C)", u * 100.0),
            (Some(u), None) => format!("{:.0}%", u * 100.0),
            (None, Some(c)) => format!("{c} °C"),
            (None, None) => "sem dados".into(),
        },
    ];
    for (i, nome) in RECURSOS.iter().enumerate() {
        let rc = Rect::new(area.x + 8.0 * s, (TOPO_H + i as f32 * 62.0) * s, LADO_W * s, 58.0 * s);
        let a = Acao::Recurso(i);
        if v.recurso == i || hover == Some(a) {
            r.round_rect(rc, 6.0 * s, if v.recurso == i { p.raised } else { p.hover });
        }
        let g = Rect::new(rc.x + 8.0 * s, rc.y + 9.0 * s, 56.0 * s, 40.0 * s);
        r.round_rect(g, 2.0 * s, with_alpha(CORES[i], 0.12));
        grafico(r, g, &v.hist[i], teto(i), CORES[i], s);
        let tx = g.x + g.w + 10.0 * s;
        let tw = rc.x + rc.w - tx - 4.0 * s;
        r.text(nome, Rect::new(tx, rc.y + 9.0 * s, tw, 20.0 * s), 13.0 * s, p.fg, Align::Left, true);
        r.text(&resumo[i], Rect::new(tx, rc.y + 30.0 * s, tw, 18.0 * s), 11.0 * s, p.dim, Align::Left, false);
        hits.push((rc, a));
    }

    let i = v.recurso.min(4);
    let x = area.x + (LADO_W + 28.0) * s;
    let w = area.x + area.w - x - 20.0 * s;
    r.text(RECURSOS[i], Rect::new(x, TOPO_H * s, 130.0 * s, 32.0 * s), 24.0 * s, p.fg, Align::Left, true);
    let sub = match i {
        0 => t.cpu_nome.clone(),
        1 => format!("{} no total", bytes(t.mem_total as f64)),
        _ => String::new(),
    };
    r.text(&sub, Rect::new(x + 130.0 * s, TOPO_H * s, w - 130.0 * s, 32.0 * s), 12.5 * s, p.dim, Align::Right, false);
    let topo = (TOPO_H + 56.0) * s;
    let g = Rect::new(x, topo, w, (area.h - topo - 140.0 * s).max(80.0 * s));
    let alto = if i == 3 { taxa(pico as f64) } else { "100%".into() };
    let eixo = ["% de utilização", "Memória em uso", "% de tempo ativo", "Taxa de transferência", "% de utilização"][i];
    r.text(eixo, Rect::new(g.x, g.y - 18.0 * s, g.w, 16.0 * s), 11.0 * s, p.dim, Align::Left, false);
    r.text(&alto, Rect::new(g.x, g.y - 18.0 * s, g.w, 16.0 * s), 11.0 * s, p.dim, Align::Right, false);
    r.round_rect(g, 0.0, with_alpha(CORES[i], 0.04));
    for k in 0..=10 {
        r.round_rect(Rect::new(g.x, g.y + g.h * k as f32 / 10.0, g.w, s), 0.0, with_alpha(CORES[i], 0.16));
        r.round_rect(Rect::new(g.x + g.w * k as f32 / 10.0, g.y, s, g.h), 0.0, with_alpha(CORES[i], 0.16));
    }
    grafico(r, g, &v.hist[i], teto(i), CORES[i], 1.6 * s);
    r.text("60 segundos", Rect::new(g.x, g.y + g.h + 2.0 * s, 100.0 * s, 16.0 * s), 11.0 * s, p.dim, Align::Left, false);
    r.text("0", Rect::new(g.x, g.y + g.h + 2.0 * s, g.w, 16.0 * s), 11.0 * s, p.dim, Align::Right, false);

    let tempo = {
        let s = t.ligado_ha;
        format!("{}:{:02}:{:02}:{:02}", s / 86400, s / 3600 % 24, s / 60 % 60, s % 60)
    };
    let itens: Vec<(&str, String)> = match i {
        0 => vec![("Utilização", resumo[0].clone()), ("Processos", t.processos.to_string()), ("Threads", t.threads.to_string()), ("Identificadores", t.identificadores.to_string()), ("Processadores lógicos", t.nucleos.to_string()), ("Tempo de atividade", tempo)],
        1 => vec![("Em uso", bytes(t.mem_usada as f64)), ("Disponível", bytes(t.mem_total.saturating_sub(t.mem_usada) as f64)), ("Confirmada", format!("{} / {}", bytes(t.confirmada as f64), bytes(t.limite as f64)))],
        2 => vec![("Tempo ativo", resumo[2].clone()), ("Leitura", taxa(t.disco_ler)), ("Gravação", taxa(t.disco_gravar))],
        3 => vec![("Recebimento", taxa(t.net_baixar)), ("Envio", taxa(t.net_enviar))],
        _ => {
            let mut l = vec![("Utilização", t.gpu.map(|u| format!("{:.0}%", u * 100.0)).unwrap_or_else(|| "sem dados".into()))];
            l.extend(t.gpu_temp.map(|c| ("Temperatura", format!("{c} °C"))));
            l.extend(t.vram.map(|(u, tot)| ("Memória da GPU", format!("{} / {}", bytes(u as f64), bytes(tot as f64)))));
            l
        }
    };
    let cw = w / 3.0;
    for (k, (rot, val)) in itens.iter().enumerate() {
        let (cx, cy) = (x + (k % 3) as f32 * cw, g.y + g.h + (26.0 + (k / 3) as f32 * 46.0) * s);
        r.text(rot, Rect::new(cx, cy, cw - 8.0 * s, 16.0 * s), 11.0 * s, p.dim, Align::Left, false);
        r.text(val, Rect::new(cx, cy + 16.0 * s, cw - 8.0 * s, 24.0 * s), 16.0 * s, p.fg, Align::Left, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, exe: &str, mem: u64, cpu: f32, janela: bool) -> Proc {
        Proc { pid, exe: exe.into(), titulo: exe.trim_end_matches(".exe").into(), mem, cpu, janela, ..Default::default() }
    }

    #[test]
    fn agrupa_ordena_e_escolhe_os_alvos() {
        let mut v = Vista { procs: vec![p(10, "a.exe", 5, 0.1, false), p(11, "B.exe", 9, 0.5, false), p(12, "b.exe", 1, 0.0, true), p(13, "c.exe", 100, 0.2, false)], ..Default::default() };
        let nomes = |v: &Vista| {
            linhas(v)
                .iter()
                .map(|l| match l {
                    Linha::Secao(t, n) => format!("{t}:{n}"),
                    Linha::Grupo { exe, n, .. } => format!("{exe}x{n}"),
                    Linha::Filho { pid, .. } => format!("-{pid}"),
                })
                .collect::<Vec<_>>()
        };
        // CPU, do maior para o menor; quem tem janela vai em Aplicativos
        assert_eq!(nomes(&v), ["Aplicativos:1", "b.exex2", "Processos em segundo plano:2", "c.exex1", "a.exex1"]);
        v.col = Col::Nome;
        v.abertos.insert("b.exe".into());
        assert_eq!(nomes(&v), ["Aplicativos:1", "b.exex2", "-11", "-12", "Processos em segundo plano:2", "a.exex1", "c.exex1"]);
        v.sel = Some(Sel::Grupo("b.exe".into()));
        assert_eq!(alvos(&v).iter().map(|a| a.0).collect::<Vec<_>>(), [11, 12]);
        v.sel = Some(Sel::Proc(13));
        assert_eq!(alvos(&v).iter().map(|a| a.0).collect::<Vec<_>>(), [13]);
        v.busca = "A".into();
        assert_eq!(nomes(&v), ["Processos em segundo plano:1", "a.exex1"]);
    }

    #[test]
    fn criticos_e_unidades() {
        assert!(critico(4, "System") && critico(800, "CSRSS.exe") && !critico(800, "firefox.exe"));
        assert_eq!(bytes(1_932_735_283.0), "1,8 GB");
        assert_eq!(bytes(440_401_920.0), "420 MB");
        assert_eq!(bytes(1_572_864.0), "1,5 MB");
        assert_eq!(pct(0.041), "4,1%");
    }
}
