//! Desenho (puro) das Páginas, no tema claro do Notion: barra lateral com a lista e
//! a página numa coluna central. Também responde onde um clique cai e onde o cursor
//! está. Nada aqui muda o `Editor`: as funções devolvem a `Pos` e a janela a aplica.
//!
//! Coordenadas em pixels da janela; os tamanhos são multiplicados por `r.scale`.

use super::campo::Campo;
use super::modelo::{Bloco, Editor, Pagina, Pos, Tipo};
use crate::render::{with_alpha, Align, Color, Rect, Renderer, TextoLayout};

/// Tamanho da janela (antes da escala).
pub const LARGURA: f32 = 1100.0;
pub const ALTURA: f32 = 720.0;
/// Menor largura da janela (antes da escala): cabem a lista e a barra de ferramentas do desenho.
pub const LARGURA_MIN: f32 = 780.0;
/// Largura da barra lateral: à direita dela a roda do mouse rola a página.
pub const LATERAL: f32 = 240.0;

const COLUNA: f32 = 700.0;
const MARGEM: f32 = 48.0;
const TOPO: f32 = 64.0;
const FOLGA: f32 = 120.0;
const VAO_TITULO: f32 = 12.0;
const VAO: f32 = 6.0;
const ITEM: f32 = 30.0;
const LISTA_Y: f32 = 12.0;
const NOVA_H: f32 = 44.0;

const FUNDO: Color = [1.0, 1.0, 1.0, 1.0];
const BARRA: Color = rgb(0xF7F6F3);
const SELECIONADO: Color = rgb(0xEBEAE7);
const SOBRE: Color = rgb(0xF0EFEC);
const TEXTO: Color = rgb(0x37352F);
const APAGADO: Color = rgb(0x9B9A97);

const fn rgb(c: u32) -> Color {
    [(c >> 16) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, 1.0]
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acao {
    /// Item da barra lateral.
    Pagina(usize),
    Nova,
    /// A área da página: o ponto vai para `pos_em`.
    Texto,
}

#[derive(Default)]
pub struct Vista {
    /// Página aberta, índice na lista passada a `desenhar`.
    pub atual: usize,
    pub rolagem: f32,
    pub rolagem_lista: f32,
    /// O cursor fica no fim da linha quebrada (vem do clique e do End).
    pub fim_de_linha: bool,
    /// Coluna que cima/baixo tentam manter; zerar em movimento horizontal e digitação.
    pub x_desejado: Option<f32>,
    /// Alternado pelo timer de piscar.
    pub cursor_visivel: bool,
    blocos: Vec<Option<Pronto>>,
    titulos: Vec<Option<Pronto>>,
}

struct Pronto {
    texto: String,
    largura: f32,
    s: f32,
    negrito: bool,
    t: TextoLayout,
}

/// Refaz o layout `i` só se a chave (texto, largura, escala, negrito) mudou.
fn garantir<'a>(cache: &'a mut [Option<Pronto>], i: usize, r: &mut Renderer, texto: &str, largura: f32, tamanho: f32, negrito: bool) -> Option<&'a TextoLayout> {
    let s = r.scale;
    let vale = cache[i].as_ref().is_some_and(|p| p.texto == texto && p.largura == largura && p.s == s && p.negrito == negrito);
    if !vale {
        cache[i] = r.layout_texto(texto, largura, tamanho * s, negrito).map(|t| Pronto { texto: texto.into(), largura, s, negrito, t });
    }
    cache[i].as_ref().map(|p| &p.t)
}

/// Onde cada linha da página fica, sem a rolagem.
struct Folha {
    x: f32,
    largura: f32,
    /// (topo, altura) de cada linha do editor.
    linhas: Vec<(f32, f32)>,
}

fn tamanho(linha: usize) -> f32 {
    if linha == 0 {
        40.0
    } else {
        16.0
    }
}

fn montar(r: &mut Renderer, ed: &Editor, v: &mut Vista) -> Folha {
    let s = r.scale;
    let area = r.width as f32 - LATERAL * s;
    let largura = (area - 2.0 * MARGEM * s).min(COLUNA * s).max(1.0);
    let x = (LATERAL * s + (area - largura) / 2.0).round();
    v.blocos.resize_with(ed.linhas(), || None);
    let mut y = TOPO * s;
    let linhas = (0..ed.linhas())
        .map(|i| {
            let h = garantir(&mut v.blocos, i, r, ed.texto(i), largura, tamanho(i), i == 0).map_or(tamanho(i) * 1.33 * s, TextoLayout::altura);
            let linha = (y, h);
            y += h + if i == 0 { VAO_TITULO } else { VAO } * s;
            linha
        })
        .collect();
    Folha { x, largura, linhas }
}

fn layout(v: &Vista, i: usize) -> Option<&TextoLayout> {
    v.blocos.get(i)?.as_ref().map(|p| &p.t)
}

/// Posição sob o ponto (x, y) do bloco `i`, `y` relativo ao topo dele.
fn no_bloco(v: &Vista, i: usize, x: f32, y: f32) -> (Pos, bool) {
    let (car, depois) = layout(v, i).map_or((0, false), |t| t.indice_em(x, y));
    (Pos { linha: i, car }, depois)
}

/// Cursor em `p` relativo ao bloco dele.
fn no_cursor(v: &Vista, p: Pos, depois: bool) -> Rect {
    layout(v, p.linha).map_or_else(Rect::default, |t| t.cursor(p.car, depois))
}

/// Clique ou arrasto: a posição mais próxima e o `fim_de_linha` que vai com ela.
/// Aplicar com `Editor::ir_para`.
pub fn pos_em(r: &mut Renderer, ed: &Editor, v: &mut Vista, x: f32, y: f32) -> (Pos, bool) {
    let f = montar(r, ed, v);
    v.x_desejado = None;
    let y = y + v.rolagem;
    // cada linha leva metade do vão de baixo (o do título é maior)
    let meio_vao = |i| if i == 0 { VAO_TITULO } else { VAO } * r.scale / 2.0;
    let i = f.linhas.iter().enumerate().position(|(i, &(ly, h))| y < ly + h + meio_vao(i)).unwrap_or(f.linhas.len() - 1);
    let (ly, h) = f.linhas[i];
    no_bloco(v, i, x - f.x, (y - ly).min(h - 1.0).max(0.0))
}

/// Cursor (largura zero) na posição `p`, já com a rolagem.
pub fn rect_cursor(r: &mut Renderer, ed: &Editor, v: &mut Vista, p: Pos, depois: bool) -> Rect {
    let f = montar(r, ed, v);
    let c = no_cursor(v, p, depois);
    Rect::new(f.x + c.x, f.linhas[p.linha].0 + c.y - v.rolagem, 0.0, c.h)
}

/// Seta para cima/baixo por linha visual, atravessando blocos. No topo vai para o
/// começo do título; embaixo, para o fim da última linha.
pub fn cima_baixo(r: &mut Renderer, ed: &Editor, v: &mut Vista, desce: bool) -> (Pos, bool) {
    montar(r, ed, v);
    let p = ed.cursor;
    let c = no_cursor(v, p, v.fim_de_linha);
    let x = *v.x_desejado.get_or_insert(c.x);
    let altura = |v: &Vista, i| layout(v, i).map_or(0.0, TextoLayout::altura);
    let y = if desce { c.y + c.h + 1.0 } else { c.y - 1.0 };
    if y >= 0.0 && y < altura(v, p.linha) {
        no_bloco(v, p.linha, x, y)
    } else if desce && p.linha + 1 < ed.linhas() {
        no_bloco(v, p.linha + 1, x, 1.0)
    } else if desce {
        (Pos { car: ed.texto(p.linha).chars().count(), ..p }, false)
    } else if p.linha > 0 {
        no_bloco(v, p.linha - 1, x, altura(v, p.linha - 1) - 1.0)
    } else {
        (Pos { linha: 0, car: 0 }, false)
    }
}

fn ponta_da_linha(r: &mut Renderer, ed: &Editor, v: &mut Vista, x: f32) -> (Pos, bool) {
    montar(r, ed, v);
    v.x_desejado = None;
    let c = no_cursor(v, ed.cursor, v.fim_de_linha);
    no_bloco(v, ed.cursor.linha, x, c.y + c.h / 2.0)
}

/// Home: começo da linha visual do cursor.
pub fn inicio_linha(r: &mut Renderer, ed: &Editor, v: &mut Vista) -> (Pos, bool) {
    ponta_da_linha(r, ed, v, -1.0)
}

/// End: fim da linha visual do cursor.
pub fn fim_linha(r: &mut Renderer, ed: &Editor, v: &mut Vista) -> (Pos, bool) {
    ponta_da_linha(r, ed, v, 1.0e6)
}

/// Altura da página inteira, com a folga de baixo.
pub fn altura_total(r: &mut Renderer, ed: &Editor, v: &mut Vista) -> f32 {
    let f = montar(r, ed, v);
    f.linhas.last().map_or(0.0, |&(y, h)| y + h) + FOLGA * r.scale
}

pub fn rolagem_max(r: &mut Renderer, ed: &Editor, v: &mut Vista) -> f32 {
    (altura_total(r, ed, v) - r.height as f32).max(0.0)
}

/// A rolagem que deixa o cursor à vista (a atual, se ele já está).
pub fn rolar_para_cursor(r: &mut Renderer, ed: &Editor, v: &mut Vista) -> f32 {
    let max = rolagem_max(r, ed, v);
    let c = rect_cursor(r, ed, v, ed.cursor, v.fim_de_linha);
    let (y, s, h) = (c.y + v.rolagem, r.scale, r.height as f32);
    // na primeira linha do título volta ao topo de vez
    let acima = if y <= TOPO * s + 1.0 { 0.0 } else { y - MARGEM * s };
    v.rolagem.min(acima).max(y + c.h + MARGEM * s - h).clamp(0.0, max)
}

/// Quanto a lista da barra lateral pode rolar.
pub fn rolagem_lista_max(r: &Renderer, paginas: usize) -> f32 {
    (paginas as f32 * ITEM * r.scale - (r.height as f32 - (LISTA_Y + NOVA_H) * r.scale)).max(0.0)
}

/// Desenha a janela inteira (sem apresentar) e devolve as áreas clicáveis.
pub fn desenhar(r: &mut Renderer, destaque: Color, paginas: &[Pagina], ed: &Editor, v: &mut Vista, hover: Option<Acao>) -> Vec<(Rect, Acao)> {
    let s = r.scale;
    let (w, h) = (r.width as f32, r.height as f32);
    let mut hits = Vec::new();
    r.begin();
    r.round_rect(Rect::new(0.0, 0.0, w, h), 0.0, FUNDO);
    barra(r, paginas, ed.texto(0), v, hover, &mut hits);
    pagina(r, destaque, ed, v);
    hits.push((Rect::new(LATERAL * s, 0.0, w - LATERAL * s, h), Acao::Texto));
    hits
}

/// A barra lateral; `aberto` é o título da página aberta, como está sendo digitado.
pub fn barra(r: &mut Renderer, paginas: &[Pagina], aberto: &str, v: &mut Vista, hover: Option<Acao>, hits: &mut Vec<(Rect, Acao)>) {
    let s = r.scale;
    let (lado, h) = (LATERAL * s, r.height as f32);
    r.round_rect(Rect::new(0.0, 0.0, lado, h), 0.0, BARRA);
    let (topo, base) = (LISTA_Y * s, h - NOVA_H * s);
    v.rolagem_lista = v.rolagem_lista.clamp(0.0, rolagem_lista_max(r, paginas.len()));
    v.titulos.resize_with(paginas.len(), || None);
    r.push_clip(Rect::new(0.0, topo, lado, base - topo));
    for (i, p) in paginas.iter().enumerate() {
        let rc = Rect::new(8.0 * s, topo + i as f32 * ITEM * s - v.rolagem_lista, lado - 16.0 * s, (ITEM - 2.0) * s);
        if rc.y + rc.h <= topo || rc.y >= base {
            continue;
        }
        let a = Acao::Pagina(i);
        if v.atual == i || hover == Some(a) {
            r.round_rect(rc, 4.0 * s, if v.atual == i { SELECIONADO } else { SOBRE });
        }
        // a aberta mostra o título que está sendo digitado
        let titulo = if v.atual == i { aberto } else { &p.titulo };
        icone(r, p.tipo, rc.x + 8.0 * s, rc.y + rc.h / 2.0 - 7.0 * s);
        let tx = Rect::new(rc.x + 29.0 * s, rc.y, rc.w - 37.0 * s, rc.h);
        if titulo.is_empty() {
            r.text("Sem título", tx, 14.0 * s, APAGADO, Align::Left, false);
        } else if let Some(t) = garantir(&mut v.titulos, i, r, titulo, 100_000.0, 14.0, false) {
            // layout (e não `text`) para o emoji sair colorido
            // shortcut: título comprido é cortado sem reticências
            r.push_clip(tx);
            r.desenhar_layout(t, tx.x, tx.y + (tx.h - t.altura()) / 2.0, TEXTO);
            r.pop_clip();
        }
        hits.push((Rect::new(rc.x, rc.y.max(topo), rc.w, (rc.y + rc.h).min(base) - rc.y.max(topo)), a));
    }
    r.pop_clip();
    let nova = Rect::new(8.0 * s, base + 6.0 * s, lado - 16.0 * s, 32.0 * s);
    if hover == Some(Acao::Nova) {
        r.round_rect(nova, 4.0 * s, SELECIONADO);
    }
    r.text("+  Nova página", Rect::new(nova.x + 10.0 * s, nova.y, nova.w - 10.0 * s, nova.h), 14.0 * s, APAGADO, Align::Left, false);
    hits.push((nova, Acao::Nova));
}

/// Ícone do tipo na barra lateral, numa grade de 14×14 a partir de (x, y).
fn icone(r: &mut Renderer, tipo: Tipo, x: f32, y: f32) {
    let s = r.scale;
    let risco = |fechado: bool, pontos: &[(f32, f32)]| {
        let p: Vec<(f32, f32)> = pontos.iter().map(|&(a, b)| (x + a * s, y + b * s)).collect();
        r.stroke_poly(&p, fechado, 1.2 * s, APAGADO, 0);
    };
    match tipo {
        Tipo::Texto => {
            risco(true, &[(2.5, 1.0), (11.5, 1.0), (11.5, 13.0), (2.5, 13.0)]);
            risco(false, &[(5.0, 5.0), (9.0, 5.0)]);
            risco(false, &[(5.0, 8.5), (9.0, 8.5)]);
        }
        // lápis
        Tipo::Desenho => {
            risco(true, &[(1.5, 12.5), (2.5, 9.0), (9.5, 2.0), (12.0, 4.5), (5.0, 11.5)]);
            risco(false, &[(8.0, 3.5), (10.5, 6.0)]);
        }
    }
}

/// Layout do título de um desenho e o x onde ele começa: ativo, rola para o cursor aparecer.
fn layout_titulo(r: &mut Renderer, rc: Rect, titulo: &Campo, ativo: bool) -> Option<(TextoLayout, f32)> {
    // shortcut: refaz o layout a cada chamada; guardar em cache se pesar no desenho
    let t = r.layout_texto(titulo.texto(), 100_000.0, 15.0 * r.scale, true)?;
    let rolado = if ativo { (t.cursor(titulo.cursor(), false).x - rc.w + 2.0 * r.scale).max(0.0) } else { 0.0 };
    Some((t, rc.x - rolado))
}

/// Char do título sob o x de um clique.
pub fn titulo_car_em(r: &mut Renderer, rc: Rect, titulo: &Campo, ativo: bool, x: f32) -> usize {
    layout_titulo(r, rc, titulo, ativo).map_or(0, |(t, x0)| t.indice_em(x - x0, t.altura() / 2.0).0)
}

/// Título da página de desenho em `rc`; devolve onde fica o cursor.
pub fn titulo_desenho(r: &mut Renderer, rc: Rect, titulo: &Campo, destaque: Color, ativo: bool, cursor_visivel: bool) -> Rect {
    let s = r.scale;
    let Some((t, x)) = layout_titulo(r, rc, titulo, ativo) else { return rc };
    let y = rc.y + (rc.h - t.altura()) / 2.0;
    if ativo {
        r.round_rect(rc.inflate(4.0 * s), 6.0 * s, SOBRE);
    }
    r.push_clip(rc);
    if let Some((de, ate)) = titulo.selecao().filter(|_| ativo) {
        for q in t.selecao(de, ate) {
            r.round_rect(Rect::new(x + q.x, y + q.y, q.w, q.h), 0.0, with_alpha(destaque, 0.3));
        }
    }
    let c = t.cursor(titulo.cursor(), false);
    let c = Rect::new(x + c.x, y + c.y, (1.5 * s).max(1.0), c.h);
    if titulo.texto().is_empty() {
        r.text("Sem título", rc, 15.0 * s, APAGADO, Align::Left, true);
    } else {
        r.desenhar_layout(&t, x, y, TEXTO);
    }
    if ativo && cursor_visivel {
        r.round_rect(c, 0.0, TEXTO);
    }
    r.pop_clip();
    c
}

fn pagina(r: &mut Renderer, destaque: Color, ed: &Editor, v: &mut Vista) {
    let s = r.scale;
    let (w, h) = (r.width as f32, r.height as f32);
    let max = rolagem_max(r, ed, v);
    v.rolagem = v.rolagem.clamp(0.0, max);
    let f = montar(r, ed, v);
    let selecao = ed.selecao();
    r.push_clip(Rect::new(LATERAL * s, 0.0, w - LATERAL * s, h));
    for (i, &(y, alt)) in f.linhas.iter().enumerate() {
        let y = y - v.rolagem;
        if y + alt <= 0.0 || y >= h {
            continue;
        }
        let texto = ed.texto(i);
        let (negrito, tam) = (i == 0, tamanho(i) * s);
        if let Some((de, ate)) = selecao.filter(|(de, ate)| (de.linha..=ate.linha).contains(&i)) {
            let cor = with_alpha(destaque, 0.3);
            if texto.is_empty() {
                let espaco = r.text_width(" ", tam, negrito);
                r.round_rect(Rect::new(f.x, y, espaco, alt), 0.0, cor);
            } else if let Some(t) = layout(v, i) {
                let ini = if i == de.linha { de.car } else { 0 };
                let fim = if i == ate.linha { ate.car } else { usize::MAX };
                for q in t.selecao(ini, fim) {
                    r.round_rect(Rect::new(f.x + q.x, y + q.y, q.w, q.h), 0.0, cor);
                }
            }
        }
        if !texto.is_empty() {
            if let Some(t) = layout(v, i) {
                r.desenhar_layout(t, f.x, y, TEXTO);
            }
        } else if i == 0 || ed.cursor.linha == i {
            let dica = if i == 0 { "Sem título" } else { "Digite algo…" };
            r.text(dica, Rect::new(f.x, y, f.largura, alt), tam, APAGADO, Align::Left, negrito);
        }
        if v.cursor_visivel && ed.cursor.linha == i {
            let c = no_cursor(v, ed.cursor, v.fim_de_linha);
            r.round_rect(Rect::new(f.x + c.x, y + c.y, (1.5 * s).max(1.0), c.h), 0.0, TEXTO);
        }
    }
    r.pop_clip();
}

fn dados_falsos() -> (Vec<Pagina>, Editor) {
    let pagina = |titulo: &str, blocos: &[&str]| Pagina {
        id: String::new(),
        titulo: titulo.into(),
        blocos: blocos.iter().map(|t| Bloco { texto: (*t).into(), ..Default::default() }).collect(),
        ..Default::default()
    };
    let aberta = pagina(
        "🌱 Anotações da semana",
        &[
            "Reunião de alinhamento às 14h: revisão do orçamento e próximos passos.",
            "A ideia é escrever aqui como no Notion, sem sair da Ilhota. Parágrafos longos quebram sozinhos dentro da coluna central, com acentuação (ação, café, coração, órgão), emoji colorido 🎉 👍🏽 👨‍👩‍👧 ❤️ e a seleção atravessando mais de um bloco.",
            "",
            "Não esquecer: pão, maçã e açaí 🍓.",
        ],
    );
    let mut ed = Editor::novo(aberta.clone());
    ed.ir_para(Pos { linha: 2, car: 35 }, false);
    ed.ir_para(Pos { linha: 4, car: 18 }, true);
    let lista = vec![
        aberta,
        pagina("Receitas 🍲", &[]),
        pagina("", &[]),
        pagina("Planejamento da viagem de férias para a Chapada Diamantina", &[]),
    ];
    (lista, ed)
}

/// Parte do `--snapshot`: `90-paginas.png`.
pub fn snapshot(dir: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let s = 1.25;
    let mut r = Renderer::new((LARGURA * s) as i32, (ALTURA * s) as i32, s, "Segoe UI Variable Text").map_err(|e| format!("{e:?}"))?;
    let (paginas, ed) = dados_falsos();
    let mut v = Vista { cursor_visivel: true, ..Default::default() };
    // cada quadro termina no save_png; o primeiro aquece as fontes
    for _ in 0..2 {
        desenhar(&mut r, crate::ui::COR_DESTAQUE_PADRAO, &paginas, &ed, &mut v, Some(Acao::Pagina(1)));
        r.save_png(&format!("{dir}/90-paginas.png")).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

    fn renderer(s: f32) -> Renderer {
        // a fábrica WIC precisa de COM na thread do teste
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Renderer::new((LARGURA * s) as i32, (ALTURA * s) as i32, s, "Segoe UI Variable Text").unwrap()
    }

    fn editor(titulo: &str, blocos: &[&str]) -> Editor {
        let blocos = blocos.iter().map(|t| Bloco { texto: (*t).into(), ..Default::default() }).collect();
        Editor::novo(Pagina { id: "p".into(), titulo: titulo.into(), blocos, ..Default::default() })
    }

    fn pos(linha: usize, car: usize) -> Pos {
        Pos { linha, car }
    }

    /// Como a janela aplica o que as funções devolvem.
    fn ir(ed: &mut Editor, v: &mut Vista, (p, depois): (Pos, bool)) {
        ed.ir_para(p, false);
        v.fim_de_linha = depois;
    }

    #[test]
    fn clique_cai_no_bloco_e_letra_certos() {
        for s in [1.0, 1.5] {
            let mut r = renderer(s);
            let longo = "palavra ".repeat(40);
            let mut ed = editor("Título 😀", &["ação e café", &longo, "", "fim"]);
            let mut v = Vista::default();
            for p in [pos(0, 0), pos(0, 3), pos(0, 8), pos(1, 2), pos(2, 5), pos(2, 200), pos(3, 0), pos(4, 3)] {
                let c = rect_cursor(&mut r, &ed, &mut v, p, false);
                assert_eq!(pos_em(&mut r, &ed, &mut v, c.x, c.y + c.h / 2.0).0, p, "s = {s}");
            }
            // a coluna é central e cresce com a escala
            let c = rect_cursor(&mut r, &ed, &mut v, pos(1, 0), false);
            assert!((c.x - (240.0 + (860.0 - 700.0) / 2.0) * s).abs() <= 1.0, "{c:?}");
            // fora do texto: acima, abaixo e nas margens
            assert_eq!(pos_em(&mut r, &ed, &mut v, 0.0, 0.0).0, pos(0, 0));
            assert_eq!(pos_em(&mut r, &ed, &mut v, 5000.0, 5000.0).0, pos(4, 3));
            // com rolagem o clique continua no lugar
            ed.ir_para(pos(4, 3), false);
            v.rolagem = 50.0 * s;
            let c = rect_cursor(&mut r, &ed, &mut v, pos(2, 5), false);
            assert_eq!(pos_em(&mut r, &ed, &mut v, c.x, c.y + c.h / 2.0).0, pos(2, 5));
        }
    }

    #[test]
    fn cima_baixo_mantem_a_coluna_e_atravessa_blocos() {
        let mut r = renderer(1.5);
        let mut ed = editor("Um título comprido", &["uma linha bem comprida aqui", "oi 😀", "outra linha bem comprida aqui", ""]);
        let mut v = Vista::default();
        ed.ir_para(pos(1, 20), false);
        for linha in [2, 3] {
            let p = cima_baixo(&mut r, &ed, &mut v, true);
            ir(&mut ed, &mut v, p);
            assert_eq!(ed.cursor.linha, linha);
        }
        assert!(ed.cursor.car.abs_diff(20) <= 2, "{:?}", ed.cursor);
        for linha in [2, 1] {
            let p = cima_baixo(&mut r, &ed, &mut v, false);
            ir(&mut ed, &mut v, p);
            assert_eq!(ed.cursor.linha, linha);
        }
        assert_eq!(ed.cursor, pos(1, 20));
        let p = cima_baixo(&mut r, &ed, &mut v, false);
        ir(&mut ed, &mut v, p);
        assert_eq!(ed.cursor.linha, 0);
        let p = cima_baixo(&mut r, &ed, &mut v, false);
        ir(&mut ed, &mut v, p);
        assert_eq!(ed.cursor, pos(0, 0));
        v.x_desejado = None;
        ed.ir_para(pos(4, 0), false);
        assert_eq!(cima_baixo(&mut r, &ed, &mut v, true).0, pos(4, 0));
    }

    #[test]
    fn linha_visual_quebrada_home_end_e_setas() {
        let mut r = renderer(1.0);
        let longo = "palavra 😀 ".repeat(40);
        let mut ed = editor("", &[&longo]);
        let mut v = Vista::default();
        ed.ir_para(pos(1, 3), false);
        let fim = fim_linha(&mut r, &ed, &mut v);
        assert!(fim.1 && fim.0.car > 20 && fim.0.car < 400, "{fim:?}");
        let y = rect_cursor(&mut r, &ed, &mut v, pos(1, 0), false).y;
        // o fim fica na própria linha, e Home volta ao começo dela
        assert_eq!(rect_cursor(&mut r, &ed, &mut v, fim.0, fim.1).y, y);
        ir(&mut ed, &mut v, fim);
        assert_eq!(inicio_linha(&mut r, &ed, &mut v).0, pos(1, 0));
        // descendo, cada aperto avança uma linha visual até o fim do bloco
        ed.ir_para(pos(1, 3), false);
        v.fim_de_linha = false;
        let mut antes = rect_cursor(&mut r, &ed, &mut v, ed.cursor, false).y;
        let mut linhas = 0;
        while ed.cursor.car < longo.chars().count() {
            let p = cima_baixo(&mut r, &ed, &mut v, true);
            ir(&mut ed, &mut v, p);
            let depois = v.fim_de_linha;
            let y = rect_cursor(&mut r, &ed, &mut v, ed.cursor, depois).y;
            assert!(y >= antes, "voltou em {:?}", ed.cursor);
            antes = y;
            linhas += 1;
            assert!(linhas < 20, "parou em {:?}", ed.cursor);
        }
        assert!(linhas > 2);
    }

    #[test]
    fn rolagem_segue_o_cursor() {
        let mut r = renderer(1.5);
        let mut ed = editor("T", &["linha"; 60]);
        let mut v = Vista::default();
        let h = r.height as f32;
        assert_eq!(rolar_para_cursor(&mut r, &ed, &mut v), 0.0);
        ed.ir_para(pos(60, 0), false);
        v.rolagem = rolar_para_cursor(&mut r, &ed, &mut v);
        let c = rect_cursor(&mut r, &ed, &mut v, ed.cursor, false);
        assert!(v.rolagem > 0.0 && c.y >= 0.0 && c.y + c.h <= h, "{c:?}");
        assert!(v.rolagem <= rolagem_max(&mut r, &ed, &mut v));
        assert_eq!(rolagem_max(&mut r, &ed, &mut v), altura_total(&mut r, &ed, &mut v) - h);
        ed.ir_para(pos(0, 0), false);
        assert_eq!(rolar_para_cursor(&mut r, &ed, &mut v), 0.0);
    }

    #[test]
    fn areas_clicaveis_e_cache() {
        let mut r = renderer(1.0);
        let (paginas, mut ed) = dados_falsos();
        let mut v = Vista { rolagem: 9999.0, ..Default::default() };
        let hits = desenhar(&mut r, [0.0, 0.0, 1.0, 1.0], &paginas, &ed, &mut v, None);
        assert!(r.end_pixels().is_some());
        // a rolagem é limitada ao que existe
        assert_eq!(v.rolagem, 0.0);
        let em = |x, y| hits.iter().find(|(rc, _)| rc.contains(x, y)).map(|h| h.1);
        assert_eq!(em(100.0, 20.0), Some(Acao::Pagina(0)));
        assert_eq!(em(100.0, 50.0), Some(Acao::Pagina(1)));
        assert_eq!(em(100.0, 700.0), Some(Acao::Nova));
        assert_eq!(em(600.0, 300.0), Some(Acao::Texto));
        // apagar blocos encolhe o cache junto
        ed.selecionar_tudo();
        ed.inserir("x");
        altura_total(&mut r, &ed, &mut v);
        assert_eq!(v.blocos.len(), 2);
    }
}
