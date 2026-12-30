//! Página "Desempenho": trilho com um item por aparelho à esquerda e, à direita,
//! os gráficos e números do escolhido; na CPU, também um gráfico por núcleo.

use crate::render::{with_alpha, Align, Color, Rect};
use crate::platform::por_sistema;
use crate::tarefas::base::*;
use crate::tarefas::casca::{ARQUIVOS, MEM_KERNEL};
use crate::tarefas::coleta::{gpu_principal, Bateria, Disco, Gpu, Rede, MOTORES};
use crate::tarefas::pagina::{Dados, Efeito, Pagina, VK_DOWN, VK_UP};
use std::collections::VecDeque;

/// `Id::Item`: seletor da CPU; o trilho começa em `TRILHO`.
const GERAL: u16 = 10;
const NUCLEOS: u16 = 11;
const TRILHO: u16 = 100;
/// Botão da barra: alterna Geral / Por núcleo.
const BOTAO_NUCLEOS: u16 = 1;
/// `Id::Botao(COPIAR + k)`: copia o k-ésimo texto copiável pintado.
const COPIAR: u16 = 200;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Recurso {
    #[default]
    Cpu,
    Mem,
    Disco(u32),
    Rede(u64),
    Gpu(u64),
    Bateria,
}

#[derive(Default)]
pub struct Desempenho {
    recurso: Recurso,
    por_nucleo: bool,
    rol: Rolagem,
    area_trilho: Rect,
    pintados: Vec<Recurso>,
    copiaveis: Vec<String>,
}

fn recursos(d: &Dados) -> Vec<Recurso> {
    let t = &d.tot;
    let mut v = vec![Recurso::Cpu, Recurso::Mem];
    v.extend(t.discos.iter().map(|x| Recurso::Disco(x.num)));
    v.extend(t.redes.iter().map(|x| Recurso::Rede(x.id)));
    v.extend(t.gpus.iter().map(|x| Recurso::Gpu(x.id)));
    if t.bateria.is_some() {
        v.push(Recurso::Bateria);
    }
    v
}

fn disco(d: &Dados, n: u32) -> Option<&Disco> {
    d.tot.discos.iter().find(|x| x.num == n)
}

fn rede(d: &Dados, id: u64) -> Option<&Rede> {
    d.tot.redes.iter().find(|x| x.id == id)
}

fn gpu(d: &Dados, id: u64) -> Option<(usize, &Gpu)> {
    d.tot.gpus.iter().enumerate().find(|x| x.1.id == id)
}

fn serie<'a>(d: &'a Dados, chave: &str) -> (&'a VecDeque<f32>, &'a VecDeque<f32>) {
    static VAZIA: VecDeque<f32> = VecDeque::new();
    d.hist_disp.get(chave).map_or((&VAZIA, &VAZIA), |h| (&h.0, &h.1))
}

/// Teto de um gráfico de taxa: o pico da janela, no mínimo 100 KB/s.
fn teto_taxa(a: &VecDeque<f32>, b: &VecDeque<f32>) -> f32 {
    a.iter().chain(b).copied().fold(102_400.0, f32::max)
}

fn pc(f: f32) -> String {
    format!("{:.0}%", f * 100.0)
}

fn ghz(v: f64) -> String {
    format!("{v:.2} GHz").replace('.', ",")
}

fn bits(b: u64) -> String {
    if b >= 1_000_000_000 {
        format!("{:.1} Gbps", b as f64 / 1e9).replace('.', ",")
    } else {
        format!("{:.0} Mbps", b as f64 / 1e6)
    }
}

fn tempo(s: u32) -> String {
    format!("{} h {:02} min", s / 3600, s / 60 % 60)
}

fn situacao(b: &Bateria) -> String {
    if !b.na_tomada {
        b.restante_s.map_or_else(|| crate::platform::por_sistema("Na bateria", "Na\u{a0}bateria").into(), |s| format!("{} restantes", tempo(s)))
    } else if b.carga >= 0.995 {
        "Carregada".into()
    } else {
        // espaço que não quebra: o número grande separa a unidade no espaço comum
        crate::platform::por_sistema("Na tomada", "Na\u{a0}tomada").into()
    }
}

fn cor_de(r: Recurso) -> Color {
    match r {
        Recurso::Cpu => cor::CPU,
        Recurso::Mem => cor::MEM,
        Recurso::Disco(_) => cor::DISCO,
        Recurso::Rede(_) => cor::REDE,
        Recurso::Gpu(_) => cor::GPU,
        Recurso::Bateria => cor::BATERIA,
    }
}

/// (nome, resumo, série do mini gráfico, teto) de um item do trilho.
fn item(r: Recurso, d: &Dados) -> (String, String, &VecDeque<f32>, f32) {
    let t = &d.tot;
    match r {
        Recurso::Cpu => {
            let v = if t.cpu_ghz > 0.0 { format!("{} {}", pc(t.cpu), ghz(t.cpu_ghz)) } else { pc(t.cpu) };
            ("CPU".into(), v, &d.hist[0], 1.0)
        }
        Recurso::Mem => ("Memória".into(), format!("{} / {} ({})", bytes(t.mem_usada as f64), bytes(t.mem_total as f64), pc(d.mem_frac())), &d.hist[1], 1.0),
        Recurso::Disco(n) => {
            let (nome, legenda) = disco(d, n).map_or_else(Default::default, |x| {
                let temp = x.temp.map(|c| format!(" {c} °C")).unwrap_or_default();
                let letras = if x.letras.is_empty() { String::new() } else { format!(" ({})", x.letras) };
                (format!("Disco {n}{letras}"), format!("{} {}{temp}", x.tipo, pc(x.ativo)))
            });
            (nome, legenda, serie(d, &format!("d{n}")).0, 1.0)
        }
        Recurso::Rede(id) => {
            let (nome, legenda) = rede(d, id).map_or_else(Default::default, |x| (x.nome.clone(), format!("R: {} E: {}", taxa(x.baixar), taxa(x.enviar))));
            let (a, b) = serie(d, &format!("r{id}"));
            (nome, legenda, a, teto_taxa(a, b))
        }
        Recurso::Gpu(id) => {
            let (nome, legenda) = gpu(d, id).map_or_else(Default::default, |(k, x)| {
                let temp = x.temp.map(|c| format!(" {c} °C")).unwrap_or_default();
                (format!("GPU {k}"), format!("{}{temp}", pc(x.uso)))
            });
            (nome, legenda, serie(d, &format!("g{id}")).0, 1.0)
        }
        Recurso::Bateria => {
            let legenda = t.bateria.as_ref().map(|b| format!("{} {}", pc(b.carga), situacao(b))).unwrap_or_default();
            ("Bateria".into(), legenda, serie(d, "b").0, 1.0)
        }
    }
}

/// Um gráfico com rótulo, teto, grade, eixo de tempo e, se houver, legenda.
struct Quadro<'a> {
    rotulo: String,
    alto: String,
    dados: &'a VecDeque<f32>,
    tracejado: Option<&'a VecDeque<f32>>,
    max: f32,
    /// Nomes das duas séries.
    legenda: Option<(&'static str, &'static str)>,
}

fn quadro(ui: &mut Ui, area: Rect, q: &Quadro, cor_serie: Color, segundos: Option<u64>) {
    let rot = Rect::new(area.x, area.y, area.w, ui.px(18.0));
    ui.texto(&q.rotulo, rot, 12.0, cor::TEXTO2, Align::Left);
    ui.texto(&q.alto, rot, 12.0, cor::TEXTO2, Align::Right);
    let pe = if segundos.is_some() { ui.px(21.0) } else { 0.0 };
    let legenda = if q.legenda.is_some() { ui.px(22.0) } else { 0.0 };
    let g = Rect::new(area.x, area.y + ui.px(21.0), area.w, (area.h - ui.px(21.0) - pe - legenda).max(ui.px(20.0)));
    ui.moldura(g, 4.0, cor::CARTAO, with_alpha(cor_serie, 0.5));
    ui.grafico(g, &Grafico { dados: q.dados, tracejado: q.tracejado, max: q.max, cor: cor_serie, grade: true });
    let mut y = g.y + g.h + ui.px(3.0);
    if let Some(s) = segundos {
        let pe = Rect::new(area.x, y, area.w, ui.px(18.0));
        ui.texto(&format!("{s} segundos"), pe, 12.0, cor::TEXTO2, Align::Left);
        ui.texto("0", pe, 12.0, cor::TEXTO2, Align::Right);
        y += ui.px(21.0);
    }
    if let Some((a, b)) = q.legenda {
        let (cy, um) = (y + ui.px(9.0), 2.0 * ui.r.scale);
        let mut x = area.x;
        for (traco, nome) in [(0, a), (1, b)] {
            ui.r.stroke_poly(&[(x, cy), (x + ui.px(16.0), cy)], false, um, cor_serie, traco);
            let w = ui.largura(nome, 12.0).ceil() + ui.px(2.0);
            ui.texto(nome, Rect::new(x + ui.px(22.0), cy - ui.px(9.0), w, ui.px(18.0)), 12.0, cor::TEXTO2, Align::Left);
            x += ui.px(42.0) + w;
        }
    }
}

/// Barra da composição da memória com a legenda embaixo.
fn composicao(ui: &mut Ui, area: Rect, d: &Dados) {
    let t = &d.tot;
    let c = &t.composicao;
    let outros = c.modificada + c.reserva + c.livre;
    let partes: Vec<(&str, u64, f32)> = if outros > 0 && outros <= t.mem_total {
        vec![("Em uso", t.mem_total - outros, 0.85), ("Modificada", c.modificada, 0.55), ("Em espera", c.reserva, 0.3), ("Livre", c.livre, 0.08)]
    } else {
        vec![("Em uso", t.mem_usada, 0.85), ("Disponível", t.mem_total.saturating_sub(t.mem_usada), 0.08)]
    };
    ui.texto("Composição da memória", Rect::new(area.x, area.y, area.w, ui.px(18.0)), 12.0, cor::TEXTO2, Align::Left);
    let barra = Rect::new(area.x, area.y + ui.px(21.0), area.w, ui.px(26.0));
    ui.moldura(barra, 3.0, cor::CARTAO, with_alpha(cor::MEM, 0.5));
    let (um, total) = (ui.px(1.0), t.mem_total.max(1) as f32);
    let mut x = barra.x + um;
    for (_, v, alfa) in &partes {
        let w = (barra.w - 2.0 * um) * (*v as f32 / total);
        ui.r.round_rect(Rect::new(x, barra.y + um, w, barra.h - 2.0 * um), 0.0, with_alpha(cor::MEM, *alfa));
        x += w;
    }
    let mut x = area.x;
    let y = barra.y + barra.h + ui.px(6.0);
    for (nome, v, alfa) in partes {
        let s = format!("{nome} {}", bytes(v as f64));
        let q = ui.px(9.0);
        // a mesma cor da fatia, com um contorno fraco para a "Livre" aparecer
        ui.moldura(Rect::new(x, y + ui.px(5.0), q, q), 2.0, cor::CARTAO, with_alpha(cor::MEM, 0.35));
        ui.r.round_rect(Rect::new(x, y + ui.px(5.0), q, q), 2.0, with_alpha(cor::MEM, alfa));
        let w = ui.largura(&s, 12.0).ceil() + ui.px(2.0);
        ui.texto(&s, Rect::new(x + ui.px(14.0), y, w, ui.px(18.0)), 12.0, cor::TEXTO2, Align::Left);
        x += w + ui.px(30.0);
    }
}

/// Números grandes e pares nome/valor (com "copiar" quando `true`).
#[derive(Default)]
struct Numeros {
    grandes: Vec<(&'static str, String)>,
    pares: Vec<(&'static str, String, bool)>,
}

fn numeros(r: Recurso, d: &Dados) -> Numeros {
    let t = &d.tot;
    let f = &t.ficha;
    let mut n = Numeros::default();
    let traco = "—".to_string();
    let par = |n: &mut Numeros, nome, valor: String| n.pares.push((nome, valor, false));
    match r {
        Recurso::Cpu => {
            n.grandes = vec![
                ("Utilização", pc(t.cpu)),
                ("Velocidade", if t.cpu_ghz > 0.0 { ghz(t.cpu_ghz) } else { traco.clone() }),
                ("Processos", inteiro(t.processos as u64)),
                ("Threads", inteiro(t.threads as u64)),
                (ARQUIVOS, inteiro(t.identificadores as u64)),
                ("Tempo ligado", duracao(t.ligado_ha)),
            ];
            let cache = |b: u64| if b == 0 { "—".to_string() } else { bytes(b as f64) };
            par(&mut n, "Velocidade base", if f.cpu_base_ghz > 0.0 { ghz(f.cpu_base_ghz) } else { traco.clone() });
            par(&mut n, "Soquetes", if f.soquetes > 0 { f.soquetes.to_string() } else { traco.clone() });
            let nucleos = match f.hibrido {
                Some((p, e)) => format!("{} ({p}P + {e}E)", f.nucleos),
                None if f.nucleos > 0 => f.nucleos.to_string(),
                None => traco.clone(),
            };
            par(&mut n, "Núcleos", nucleos);
            par(&mut n, "Processadores lógicos", t.nucleos.to_string());
            par(&mut n, "Virtualização", if f.virtualizacao { "Habilitada" } else { "Desabilitada" }.into());
            par(&mut n, "Cache L1", cache(f.l1));
            par(&mut n, "Cache L2", cache(f.l2));
            par(&mut n, "Cache L3", cache(f.l3));
        }
        Recurso::Mem => {
            let c = &t.composicao;
            let mut uso = bytes(t.mem_usada as f64);
            if c.comprimida > 0 {
                uso += &format!(" ({})", bytes(c.comprimida as f64));
            }
            n.grandes = vec![
                (if c.comprimida > 0 { "Em uso (compactada)" } else { "Em uso" }, uso),
                ("Disponível", bytes(t.mem_total.saturating_sub(t.mem_usada) as f64)),
                ("Confirmada", format!("{} / {}", bytes(t.confirmada as f64), bytes(t.limite as f64))),
                ("Em cache", bytes(t.em_cache as f64)),
                (MEM_KERNEL, bytes(t.pool_paginado as f64)),
            ];
            if let Some((usada, total)) = t.troca {
                n.grandes.push(("Troca", format!("{} / {}", bytes(usada as f64), bytes(total as f64))));
            }
            par(&mut n, "Velocidade", f.mem_mhz.map_or_else(|| traco.clone(), |m| format!("{m} MHz")));
            par(&mut n, "Slots usados", f.slots.map_or_else(|| traco.clone(), |(u, tot)| format!("{u} de {tot}")));
            par(&mut n, "Formato", f.formato.map_or_else(|| traco.clone(), Into::into));
            par(&mut n, "Reservada ao hardware", f.reservada.map_or_else(|| traco.clone(), |b| bytes(b as f64)));
        }
        Recurso::Disco(k) => {
            let Some(x) = disco(d, k) else { return n };
            n.grandes = vec![
                ("Tempo ativo", pc(x.ativo)),
                ("Tempo de resposta", format!("{:.1} ms", x.resposta_ms).replace('.', ",")),
                ("Fila", format!("{:.1}", x.fila).replace('.', ",")),
                ("Leitura", taxa(x.ler)),
                ("Gravação", taxa(x.gravar)),
            ];
            par(&mut n, "Capacidade", if x.capacidade > 0 { bytes(x.capacidade as f64) } else { traco.clone() });
            par(&mut n, "Tipo", x.tipo.clone());
            par(&mut n, por_sistema("Volumes", "Montado em"), if x.letras.is_empty() { traco.clone() } else { x.letras.clone() });
            par(&mut n, "Temperatura", x.temp.map_or_else(|| traco.clone(), |c| format!("{c} °C")));
        }
        Recurso::Rede(id) => {
            let Some(x) = rede(d, id) else { return n };
            n.grandes = vec![("Recebimento", taxa(x.baixar)), ("Envio", taxa(x.enviar))];
            par(&mut n, "Adaptador", x.adaptador.clone());
            par(&mut n, "Tipo", x.tipo.clone());
            par(&mut n, "Velocidade do link", if x.velocidade > 0 { bits(x.velocidade) } else { traco.clone() });
            n.pares.push(("Endereço físico", x.mac.clone(), true));
            n.pares.extend(x.ipv4.iter().take(3).map(|ip| ("Endereço IPv4", ip.clone(), true)));
            n.pares.extend(x.ipv6.iter().take(3).map(|ip| ("Endereço IPv6", ip.clone(), true)));
        }
        Recurso::Gpu(id) => {
            let Some((_, x)) = gpu(d, id) else { return n };
            n.grandes = vec![
                ("Utilização", pc(x.uso)),
                ("Temperatura", x.temp.map_or_else(|| traco.clone(), |c| format!("{c} °C"))),
                ("Memória dedicada", bytes(x.dedicada as f64)),
                ("Memória compartilhada", bytes(x.compartilhada as f64)),
            ];
            par(&mut n, "Dedicada total", bytes(x.dedicada_total as f64));
            par(&mut n, "Compartilhada total", bytes(x.compartilhada_total as f64));
            par(&mut n, por_sistema("Versão do driver", "Driver"), if x.driver.is_empty() { traco.clone() } else { x.driver.clone() });
        }
        Recurso::Bateria => {
            let Some(b) = &t.bateria else { return n };
            let watts = |mw: i32| format!("{:.1} W", mw.unsigned_abs() as f32 / 1000.0).replace('.', ",");
            let wh = |v: Option<u32>| v.map_or_else(|| "—".to_string(), |v| format!("{:.1} Wh", v as f32 / 1000.0).replace('.', ","));
            n.grandes = vec![
                ("Carga", pc(b.carga)),
                ("Situação", situacao(b)),
                (if b.taxa_mw.is_some_and(|v| v > 0) { "Carregando a" } else { "Consumo" }, b.taxa_mw.filter(|v| *v != 0).map_or_else(|| traco.clone(), watts)),
            ];
            par(&mut n, "Capacidade atual", wh(b.cheia_mwh));
            par(&mut n, "Capacidade de fábrica", wh(b.projeto_mwh));
            if let (Some(c), Some(p @ 1..)) = (b.cheia_mwh, b.projeto_mwh) {
                par(&mut n, "Saúde", pc((c as f32 / p as f32).min(1.0)));
            }
        }
    }
    n
}

impl Desempenho {
    fn trilho(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        self.area_trilho = area;
        let lista = recursos(d);
        let h = ui.px(62.0);
        self.rol.medir(lista.len() as f32 * h, area, h);
        ui.r.push_clip(area);
        for (i, r) in lista.iter().copied().enumerate() {
            let rc = Rect::new(area.x, (area.y + i as f32 * h - self.rol.pos).round(), area.w, h - ui.px(4.0));
            if rc.y + rc.h < area.y || rc.y > area.y + area.h {
                continue;
            }
            let id = Id::Item(TRILHO + i as u16);
            let marcado = self.recurso == r;
            if marcado {
                ui.moldura(rc, 8.0, cor::CARTAO, cor::BORDA);
                let barra = Rect::new(rc.x, rc.y + ui.px(18.0), ui.px(3.0), rc.h - ui.px(36.0));
                let raio = ui.px(1.5);
                ui.r.round_rect(barra, raio, cor::DESTAQUE);
            } else if ui.sobre(id) {
                let raio = ui.px(8.0);
                ui.r.round_rect(rc, raio, cor::HOVER);
            }
            let mini = Rect::new(rc.x + rc.w - ui.px(86.0), rc.y + ui.px(9.0), ui.px(76.0), rc.h - ui.px(18.0));
            let (tx, tw) = (rc.x + ui.px(13.0), mini.x - rc.x - ui.px(18.0));
            let meio = rc.y + rc.h / 2.0;
            let (nome, legenda, dados, max) = item(r, d);
            ui.forte(&nome, Rect::new(tx, meio - ui.px(19.0), tw, ui.px(19.0)), 13.0, cor::TEXTO, Align::Left);
            ui.texto(&legenda, Rect::new(tx, meio + ui.px(1.0), tw, ui.px(18.0)), 12.0, cor::TEXTO2, Align::Left);
            let fundo = if marcado { cor::CARTAO } else { cor::FUNDO };
            ui.moldura(mini, 3.0, fundo, with_alpha(cor_de(r), 0.45));
            let um = ui.px(1.0);
            ui.grafico(mini.inflate(-um), &Grafico { dados, tracejado: None, max, cor: cor_de(r), grade: false });
            // só a parte visível responde
            let (a, b) = (rc.y.max(area.y), (rc.y + rc.h).min(area.y + area.h));
            ui.hit(Rect::new(rc.x, a, rc.w, b - a), id);
        }
        ui.r.pop_clip();
        ui.barra_rolagem(&self.rol, 2);
        self.pintados = lista;
    }

    fn painel(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        ui.cartao(area);
        let t = &d.tot;
        let r = self.recurso;
        let (x, w) = (area.x + ui.px(20.0), area.w - ui.px(40.0));
        let topo = area.y + ui.px(16.0);
        let titulo = match r {
            Recurso::Disco(n) => format!("Disco {n}"),
            _ => item(r, d).0,
        };
        ui.forte(&titulo, Rect::new(x, topo, ui.px(300.0), ui.px(36.0)), 26.0, cor::TEXTO, Align::Left);
        let tw = ui.largura(&titulo, 26.0);
        let mut depois = x + tw + ui.px(20.0);
        if r == Recurso::Cpu {
            let s = ui.segmentado(depois, topo + ui.px(4.0), &[("Geral", Id::Item(GERAL)), ("Por núcleo", Id::Item(NUCLEOS))], self.por_nucleo as usize);
            depois = s.x + s.w + ui.px(12.0);
        }
        let sub = match r {
            Recurso::Cpu => t.cpu_nome.clone(),
            Recurso::Mem => bytes(t.mem_total as f64),
            Recurso::Disco(n) => disco(d, n).map(|x| x.modelo.clone()).unwrap_or_default(),
            Recurso::Rede(id) => rede(d, id).map(|x| x.adaptador.clone()).unwrap_or_default(),
            Recurso::Gpu(id) => gpu(d, id).map(|x| x.1.nome.clone()).unwrap_or_default(),
            Recurso::Bateria => String::new(),
        };
        ui.texto(&sub, Rect::new(depois, topo, (x + w - depois).max(0.0), ui.px(36.0)), 14.0, cor::TEXTO2, Align::Right);

        // números: três colunas à esquerda e os pares à direita
        let n = numeros(r, d);
        let linhas_grandes = n.grandes.len().div_ceil(3);
        let stats_h = ui.px((linhas_grandes as f32 * 56.0).max(n.pares.len() as f32 * 24.0) + 8.0);
        let stats_y = area.y + area.h - stats_h - ui.px(12.0);
        let px = x + ui.px(486.0).min((w * 0.6).round());
        let passo = (px - x) / 3.0;
        for (k, (rot, val)) in n.grandes.iter().enumerate() {
            let cx = x + (k % 3) as f32 * passo;
            let cy = stats_y + ui.px(8.0 + (k / 3) as f32 * 56.0);
            ui.estatistica(cx, cy, passo - ui.px(10.0), rot, val);
        }
        self.copiaveis.clear();
        let rw = ui.px(148.0);
        for (k, (rot, val, copia)) in n.pares.iter().enumerate() {
            let cy = stats_y + ui.px(8.0 + k as f32 * 24.0);
            ui.texto(rot, Rect::new(px, cy, rw, ui.px(20.0)), 13.0, cor::TEXTO2, Align::Left);
            let botao = if *copia { ui.px(26.0) } else { 0.0 };
            let vw = (x + w - px - rw - botao).max(0.0);
            ui.texto(val, Rect::new(px + rw, cy, vw, ui.px(20.0)), 13.0, cor::TEXTO, Align::Left);
            if *copia {
                let bx = px + rw + ui.largura(val, 13.0).min(vw) + ui.px(6.0);
                let id = Id::Botao(COPIAR + self.copiaveis.len() as u16);
                ui.botao_icone(Rect::new(bx, cy, ui.px(20.0), ui.px(20.0)), '\u{E8C8}', "", id, false, true);
                self.copiaveis.push(val.clone());
            }
        }

        let gy = topo + ui.px(48.0);
        let g = Rect::new(x, gy, w, (stats_y - gy - ui.px(6.0)).max(ui.px(120.0)));
        let cor_serie = cor_de(r);
        let segundos = Some(PONTOS as u64 * d.intervalo_ms.max(1) / 1000);
        let cheio = |rotulo: &str, dados| Quadro { rotulo: rotulo.into(), alto: "100%".into(), dados, tracejado: None, max: 1.0, legenda: None };
        let taxas = |rotulo: &str, a, b: &VecDeque<f32>, max: f32| (rotulo.to_string(), taxa(max as f64), a, max, b.len());
        match r {
            Recurso::Cpu if self.por_nucleo => nucleos(ui, g, d),
            Recurso::Cpu => {
                let q = Quadro { tracejado: Some(&d.hist_kernel), legenda: Some(("Total", "Tempo de kernel")), ..cheio("% de utilização", &d.hist[0]) };
                quadro(ui, g, &q, cor_serie, segundos);
            }
            Recurso::Mem => {
                let comp = ui.px(76.0);
                let q = Quadro { alto: bytes(t.mem_total as f64), ..cheio("Uso de memória", &d.hist[1]) };
                quadro(ui, Rect::new(g.x, g.y, g.w, g.h - comp - ui.px(8.0)), &q, cor_serie, segundos);
                composicao(ui, Rect::new(g.x, g.y + g.h - comp, g.w, comp), d);
            }
            Recurso::Disco(k) => {
                let alto = (g.h * 0.62).round();
                quadro(ui, Rect::new(g.x, g.y, g.w, alto), &cheio("% de tempo ativo", serie(d, &format!("d{k}")).0), cor_serie, None);
                let (a, b) = serie(d, &format!("dt{k}"));
                let (rotulo, topo_taxa, ..) = taxas("Taxa de transferência", a, b, teto_taxa(a, b));
                let q = Quadro { rotulo, alto: topo_taxa, dados: a, tracejado: Some(b), max: teto_taxa(a, b), legenda: Some(("Leitura", "Gravação")) };
                let y = g.y + alto + ui.px(8.0);
                quadro(ui, Rect::new(g.x, y, g.w, g.y + g.h - y), &q, cor_serie, segundos);
            }
            Recurso::Rede(id) => {
                let (a, b) = serie(d, &format!("r{id}"));
                let max = teto_taxa(a, b);
                let q = Quadro { rotulo: "Taxa de transferência".into(), alto: taxa(max as f64), dados: a, tracejado: Some(b), max, legenda: Some(("Recebimento", "Envio")) };
                quadro(ui, g, &q, cor_serie, segundos);
            }
            Recurso::Gpu(id) => {
                let vao = ui.px(10.0);
                let cw = (g.w - vao) / 2.0;
                let ch = ((g.h * 0.64 - vao) / 2.0).round();
                for (k, (_, nome)) in MOTORES.iter().enumerate() {
                    let c = Rect::new(g.x + (k % 2) as f32 * (cw + vao), g.y + (k / 2) as f32 * (ch + vao), cw, ch);
                    let dados = serie(d, &format!("g{id}:{k}")).0;
                    let agora = pc(dados.back().copied().unwrap_or(0.0));
                    quadro(ui, c, &Quadro { alto: agora, ..cheio(nome, dados) }, cor_serie, None);
                }
                let (a, b) = serie(d, &format!("gm{id}"));
                let total = gpu(d, id).map_or(1.0, |x| x.1.dedicada_total.max(x.1.compartilhada_total) as f32);
                let q = Quadro { rotulo: "Memória da GPU".into(), alto: bytes(total as f64), dados: a, tracejado: Some(b), max: total, legenda: Some(("Dedicada", "Compartilhada")) };
                let y = g.y + 2.0 * (ch + vao);
                quadro(ui, Rect::new(g.x, y, g.w, g.y + g.h - y), &q, cor_serie, segundos);
            }
            Recurso::Bateria => quadro(ui, g, &cheio("Carga", serie(d, "b").0), cor_serie, segundos),
        }
    }
}

/// Um gráfico por processador lógico, em grade (células de no mínimo 150 de largura).
fn nucleos(ui: &mut Ui, area: Rect, d: &Dados) {
    let n = d.hist_nucleos.len();
    if n == 0 {
        ui.texto("sem dados", area, 12.0, cor::TEXTO2, Align::Center);
        return;
    }
    let vao = ui.px(6.0);
    let cabem = ((area.w + vao) / (ui.px(150.0) + vao)).max(1.0) as usize;
    let cols = ((n as f32).sqrt().ceil() as usize).min(cabem);
    // com muitos núcleos, mais colunas antes de as linhas ficarem baixas demais
    let cols = cols.max(n.div_ceil(((area.h + vao) / (ui.px(48.0) + vao)).max(1.0) as usize));
    let linhas = n.div_ceil(cols);
    let cw = (area.w - (cols - 1) as f32 * vao) / cols as f32;
    let ch = (area.h - (linhas - 1) as f32 * vao) / linhas as f32;
    for (i, h) in d.hist_nucleos.iter().enumerate() {
        let c = Rect::new(area.x + (i % cols) as f32 * (cw + vao), area.y + (i / cols) as f32 * (ch + vao), cw, ch);
        ui.moldura(c, 4.0, cor::CARTAO, with_alpha(cor::CPU, 0.3));
        let topo = ui.px(20.0);
        let um = ui.px(1.0);
        ui.grafico(Rect::new(c.x + um, c.y + topo, c.w - 2.0 * um, c.h - topo - um), &Grafico { dados: h, tracejado: None, max: 1.0, cor: cor::CPU, grade: false });
        let rotulo = Rect::new(c.x + ui.px(7.0), c.y + ui.px(2.0), c.w - ui.px(14.0), ui.px(18.0));
        ui.texto(&format!("CPU {i}"), rotulo, 11.0, cor::TEXTO2, Align::Left);
        ui.texto(&format!("{:.0}%", h.back().copied().unwrap_or(0.0) * 100.0), rotulo, 11.0, cor::TEXTO, Align::Right);
    }
}

impl Pagina for Desempenho {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        // o aparelho escolhido sumiu (cabo tirado, pendrive): volta para a CPU
        if !recursos(d).contains(&self.recurso) {
            self.recurso = Recurso::Cpu;
        }
        let trilho = ui.px(238.0);
        self.trilho(ui, Rect::new(area.x, area.y, trilho, area.h), d);
        let vao = ui.px(18.0);
        self.painel(ui, Rect::new(area.x + trilho + vao, area.y, area.w - trilho - vao, area.h), d);
    }

    fn clicar(&mut self, id: Id, _d: &Dados) -> Efeito {
        match id {
            Id::Item(GERAL) => self.por_nucleo = false,
            Id::Item(NUCLEOS) => self.por_nucleo = true,
            Id::Item(i) if i >= TRILHO => {
                if let Some(r) = self.pintados.get((i - TRILHO) as usize) {
                    self.recurso = *r;
                }
            }
            Id::Botao(BOTAO_NUCLEOS) => self.por_nucleo = !self.por_nucleo,
            Id::Botao(k) if k >= COPIAR => {
                if let Some(t) = self.copiaveis.get((k - COPIAR) as usize).cloned() {
                    return Efeito::Executar { codigo: COPIAR as u32, acao: Box::new(move || (!crate::set_clipboard(&t)).then(|| "Não deu para copiar".into())) };
                }
            }
            _ => {}
        }
        Efeito::Nada
    }

    fn tecla(&mut self, vk: u16, _ctrl: bool, d: &Dados) -> Option<Efeito> {
        let delta = match vk {
            v if v == VK_UP.0 => -1,
            v if v == VK_DOWN.0 => 1,
            _ => return None,
        };
        let lista = recursos(d);
        let i = lista.iter().position(|r| *r == self.recurso).unwrap_or(0) as i32;
        let novo = (i + delta).clamp(0, lista.len() as i32 - 1) as usize;
        self.recurso = lista[novo];
        self.rol.mostrar(novo);
        Some(Efeito::Nada)
    }

    fn roda(&mut self, delta: f32, x: f32, y: f32) {
        if self.area_trilho.contains(x, y) {
            self.rol.rolar(delta);
        }
    }

    fn arrastar(&mut self, _id: Id, _x: f32, y: f32) {
        self.rol.arrastar(y);
    }

    fn botoes(&self, _d: &Dados) -> Vec<BotaoBarra> {
        if self.recurso != Recurso::Cpu {
            return Vec::new();
        }
        vec![BotaoBarra { id: BOTAO_NUCLEOS, icone: '\u{F0E2}', texto: "", marcado: self.por_nucleo, ativo: true }]
    }

    /// 0..5 = cartões da faixa de cima: o primeiro aparelho do tipo.
    fn receber(&mut self, item: u32, d: &Dados) {
        let lista = recursos(d);
        let achado = lista.into_iter().find(|r| match (item, r) {
            (1, Recurso::Mem) | (2, Recurso::Disco(_)) | (3, Recurso::Rede(_)) => true,
            (4, Recurso::Gpu(id)) => gpu_principal(&d.tot.gpus).is_some_and(|g| g.id == *id),
            _ => false,
        });
        self.recurso = achado.unwrap_or_default();
        if let Some(i) = recursos(d).iter().position(|r| *r == self.recurso) {
            self.rol.mostrar(i);
        }
    }

    fn dados_falsos(&mut self) {
        (self.recurso, self.por_nucleo) = (Recurso::Cpu, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tarefas::coleta::Totais;

    #[test]
    fn um_item_por_aparelho() {
        let tot = Totais {
            discos: vec![Disco { num: 0, ..Default::default() }, Disco { num: 1, ..Default::default() }],
            redes: vec![Rede { id: 7, ..Default::default() }],
            gpus: vec![Gpu { id: 9, ..Default::default() }],
            ..Default::default()
        };
        let d = Dados { tot, ..Default::default() };
        assert_eq!(recursos(&d), [Recurso::Cpu, Recurso::Mem, Recurso::Disco(0), Recurso::Disco(1), Recurso::Rede(7), Recurso::Gpu(9)]);
        let mut p = Desempenho::default();
        p.receber(3, &d);
        assert_eq!(p.recurso, Recurso::Rede(7));
        p.tecla(VK_DOWN.0, false, &d);
        assert_eq!(p.recurso, Recurso::Gpu(9));
    }
}
