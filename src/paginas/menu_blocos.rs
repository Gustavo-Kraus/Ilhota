//! Interface dos blocos da página de texto: "+" e alça "⋮⋮" ao passar o mouse, menu de blocos
//! (o do "/" e o do "+": ícones, atalho, rolagem, prévia), menu de ações da alça e arrastar
//! para reordenar. Tudo puro: a janela só liga mouse e teclado a estas funções.

use super::blocos::{TipoBloco, MENU};
use super::cores::{rgb, Pal};
use super::desenho::{faixas, rect_cursor, Acao, Vista, LATERAL};
use super::modelo::Editor;
use crate::render::{with_alpha, Align, Color, Rect, Renderer};

/// Lado do "+" e da alça (antes da escala) e a folga do hover à esquerda da coluna.
const BOTAO: f32 = 20.0;
const FOLGA_HOVER: f32 = 48.0;
const MENU_L: f32 = 300.0;
const LINHA: f32 = 32.0;
pub const VISIVEIS: usize = 8;
const FILTRO_H: f32 = 38.0;
const RODAPE_H: f32 = 30.0;
const PREVIA_L: f32 = 232.0;
const PREVIA_H: f32 = 200.0;
const ACOES_L: f32 = 190.0;
const ACAO_H: f32 = 32.0;
const VIRAR_L: f32 = 240.0;
const VIRAR_H: f32 = 28.0;

/// Menu de ações da alça aberto em (x, y), sobre a `linha`; `virar`: lista de tipos à mostra.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Acoes {
    pub linha: usize,
    pub x: f32,
    pub y: f32,
    pub virar: bool,
}

/// Arrasto da alça: o bloco da `linha` e o vão (linha que fica logo depois) sob o mouse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrastando {
    pub linha: usize,
    pub vao: usize,
}

/// Estado da interface dos blocos, guardado na `Vista`.
#[derive(Default)]
pub struct Ui {
    /// Bloco sob o mouse (mostra "+" e alça).
    pub sobre: Option<usize>,
    pub acoes: Option<Acoes>,
    pub arrastando: Option<Arrastando>,
    /// Primeiro item visível do menu de blocos e quantos cabem.
    pub topo: usize,
    pub visiveis: usize,
    /// Onde o menu foi desenhado (a roda do mouse sobre ele rola a lista).
    pub area_menu: Option<Rect>,
    pub(super) ultimo_sel: usize,
}

impl Ui {
    /// Menu de blocos novo ou com filtro novo: volta ao topo.
    pub fn zerar_menu(&mut self) {
        (self.topo, self.ultimo_sel) = (0, 0);
    }

    /// Roda do mouse sobre o menu (`passos` positivo = para cima); três itens por passo.
    pub fn rolar(&mut self, passos: f32, n: usize) {
        self.topo = rolar(self.topo, passos, n, self.visiveis.max(1));
    }
}

// ---------- geometria pura ----------

/// Rolagem da lista: `passos` positivo sobe; nunca passa do fim.
pub fn rolar(topo: usize, passos: f32, n: usize, vis: usize) -> usize {
    let max = n.saturating_sub(vis) as i64;
    (topo as i64 - (passos * 3.0).round() as i64).clamp(0, max) as usize
}

/// O `topo` que deixa o item `sel` à vista.
pub fn topo_visivel(topo: usize, sel: usize, vis: usize) -> usize {
    if sel < topo {
        sel
    } else if sel >= topo + vis {
        sel + 1 - vis
    } else {
        topo
    }
}

/// Áreas do "+" e da alça de um bloco que começa em `topo`, à esquerda da coluna.
pub fn botoes(col_x: f32, topo: f32, s: f32) -> (Rect, Rect) {
    let (mais, alca) = (Rect::new(col_x - 46.0 * s, topo, BOTAO * s, 24.0 * s), Rect::new(col_x - 24.0 * s, topo, BOTAO * s, 24.0 * s));
    (mais, alca)
}

/// Bloco (linha >= 1) sob o ponto: a coluna e a faixa à esquerda dela, onde ficam os botões.
/// Linhas de altura zero (escondidas) não valem.
pub fn sobre_bloco(col_x: f32, largura: f32, linhas: &[(f32, f32)], x: f32, y: f32, s: f32) -> Option<usize> {
    if x < col_x - FOLGA_HOVER * s || x >= col_x + largura {
        return None;
    }
    (1..linhas.len()).find(|&i| linhas[i].1 > 0.0 && y >= linhas[i].0 - 3.0 * s && y < linhas[i].0 + linhas[i].1 + 3.0 * s)
}

/// Vão mais perto de `y`: a linha que fica logo depois dele (`linhas.len()` = depois da última).
pub fn vao_em(linhas: &[(f32, f32)], y: f32) -> usize {
    (1..linhas.len()).find(|&i| linhas[i].1 > 0.0 && y < linhas[i].0 + linhas[i].1 / 2.0).unwrap_or(linhas.len())
}

/// Altura (y) da linha de inserção no vão.
pub fn y_do_vao(linhas: &[(f32, f32)], vao: usize, s: f32) -> f32 {
    match linhas.get(vao) {
        Some(&(y, _)) => y - 3.0 * s,
        None => linhas.last().map_or(0.0, |&(y, h)| y + h + 3.0 * s),
    }
}

/// Onde o bloco `linha` fica (para `Editor::mover_bloco`) se solto no `vao`; `None`: não muda nada
/// (vão colado ao bloco ou dentro dos filhos dele).
pub fn destino(ed: &Editor, linha: usize, vao: usize) -> Option<usize> {
    let fim = ed.fim_do_bloco(linha);
    if linha == 0 || (linha..=fim + 1).contains(&vao) {
        return None;
    }
    Some(if vao < linha { vao } else { vao - (fim - linha + 1) })
}

/// Ctrl+D e Ctrl+Shift+Cima/Baixo.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Atalho {
    Duplicar,
    Subir,
    Descer,
}

pub fn atalho(vk: u16, ctrl: bool, alt: bool, shift: bool) -> Option<Atalho> {
    if !ctrl || alt {
        return None;
    }
    match (vk, shift) {
        (0x44, false) => Some(Atalho::Duplicar), // D
        (0x26, true) => Some(Atalho::Subir),     // Cima
        (0x28, true) => Some(Atalho::Descer),    // Baixo
        _ => None,
    }
}

/// Aplica o atalho ao bloco do cursor. `true` se a página mudou.
pub fn aplicar_atalho(ed: &mut Editor, a: Atalho) -> bool {
    let l = ed.cursor.linha;
    match a {
        Atalho::Duplicar => {
            let n = ed.linhas();
            ed.duplicar_bloco(l);
            ed.linhas() != n
        }
        Atalho::Subir => ed.mover_para_cima(l),
        Atalho::Descer => ed.mover_para_baixo(l),
    }
}

/// "+": parágrafo vazio abaixo do bloco (com a `/`) e o menu de blocos aberto nele, com campo de filtro.
pub fn abrir_pelo_mais(ed: &mut Editor, v: &mut Vista, linha: usize) -> bool {
    if ed.inserir_paragrafo_apos(linha, "/") == 0 {
        return false;
    }
    v.abrir_menu(ed);
    if let Some(m) = v.menu.as_mut() {
        m.campo = true;
    }
    v.ui.sobre = None;
    true
}

/// Fecha o menu de blocos. Aberto pelo "+", o bloco ficou só com a `/` e o filtro: volta a ser vazio
/// (um passo). `true` se o texto mudou.
// shortcut: a `/` aparece no bloco enquanto o menu está aberto (o campo de filtro a repete); esconder em `pagina()` se incomodar
pub fn fechar(ed: &mut Editor, v: &mut Vista) -> bool {
    let Some(m) = v.menu.take() else { return false };
    if !m.campo || v.filtro_texto_de(&m, ed).is_none() {
        return false;
    }
    ed.aplicar_menu(m.linha, m.barra, TipoBloco::Paragrafo);
    true
}

/// Bloco sob o mouse em (x, y), para a janela guardar em `Ui::sobre`.
pub fn sobre(r: &mut Renderer, ed: &Editor, v: &mut Vista, x: f32, y: f32) -> Option<usize> {
    let (col_x, largura, linhas) = faixas(r, ed, v);
    sobre_bloco(col_x, largura, &linhas, x, y, r.scale)
}

/// Vão sob o mouse durante o arrasto.
pub fn vao_sob(r: &mut Renderer, ed: &Editor, v: &mut Vista, y: f32) -> usize {
    let (_, _, linhas) = faixas(r, ed, v);
    vao_em(&linhas, y)
}

/// Atalho de markdown mostrado à direita do item.
pub fn atalho_do_tipo(t: TipoBloco) -> &'static str {
    match t {
        TipoBloco::Titulo1 => "#",
        TipoBloco::Titulo2 => "##",
        TipoBloco::Titulo3 => "###",
        TipoBloco::Titulo4 => "####",
        TipoBloco::Marcador => "-",
        TipoBloco::Numerada => "1.",
        TipoBloco::Tarefa => "[]",
        TipoBloco::Alternar => ">>",
        TipoBloco::Citacao => ">",
        TipoBloco::Codigo => "```",
        TipoBloco::Divisoria => "---",
        TipoBloco::Paragrafo | TipoBloco::Chamada | TipoBloco::Pagina => "",
    }
}

fn descricao(t: TipoBloco) -> &'static str {
    match t {
        TipoBloco::Paragrafo => "Comece a escrever com texto simples.",
        TipoBloco::Titulo1 => "Título grande de uma seção.",
        TipoBloco::Titulo2 => "Título médio de uma seção.",
        TipoBloco::Titulo3 => "Título pequeno de uma seção.",
        TipoBloco::Titulo4 => "Título mínimo, para subdividir.",
        TipoBloco::Marcador => "Lista simples com marcadores.",
        TipoBloco::Numerada => "Lista com números em sequência.",
        TipoBloco::Tarefa => "Acompanhe tarefas com caixas de marcar.",
        TipoBloco::Alternar => "Esconda e mostre o conteúdo recuado logo abaixo.",
        TipoBloco::Pagina => "Crie uma subpágina dentro desta página.",
        TipoBloco::Chamada => "Destaque um texto numa caixa com emoji.",
        TipoBloco::Citacao => "Registre uma citação.",
        TipoBloco::Codigo => "Mostre código em fonte monoespaçada.",
        TipoBloco::Divisoria => "Separe partes da página com uma linha.",
    }
}

// ---------- desenho ----------

fn caixa(r: &mut Renderer, pal: &Pal, rc: Rect) {
    let s = r.scale;
    r.round_rect(Rect::new(rc.x, rc.y + 3.0 * s, rc.w, rc.h), 8.0 * s, [0.0, 0.0, 0.0, 0.07]);
    r.round_rect(rc.inflate(1.0 * s), 9.0 * s, pal.borda);
    r.round_rect(rc, 8.0 * s, pal.barra);
}

/// Ícone do tipo numa grade de 18×18 a partir de (x, y).
pub fn icone_tipo(r: &mut Renderer, t: TipoBloco, x: f32, y: f32, cor: Color) {
    let s = r.scale;
    let box_ = Rect::new(x, y, 18.0 * s, 18.0 * s);
    let pts = |l: &[(f32, f32)]| -> Vec<(f32, f32)> { l.iter().map(|&(a, b)| (x + a * s, y + b * s)).collect() };
    let risco = |r: &mut Renderer, fechado: bool, l: &[(f32, f32)]| r.stroke_poly(&pts(l), fechado, 1.4 * s, cor, 0);
    match t {
        TipoBloco::Paragrafo => r.text("T", box_, 14.0 * s, cor, Align::Center, true),
        TipoBloco::Titulo1 => r.text("H1", box_, 11.0 * s, cor, Align::Center, true),
        TipoBloco::Titulo2 => r.text("H2", box_, 11.0 * s, cor, Align::Center, true),
        TipoBloco::Titulo3 => r.text("H3", box_, 11.0 * s, cor, Align::Center, true),
        TipoBloco::Titulo4 => r.text("H4", box_, 11.0 * s, cor, Align::Center, true),
        TipoBloco::Marcador => {
            for b in [4.0, 9.0, 14.0] {
                r.circle(x + 3.0 * s, y + b * s, 1.4 * s, cor);
                risco(r, false, &[(7.0, b), (16.5, b)]);
            }
        }
        TipoBloco::Numerada => r.text("1.", box_, 13.0 * s, cor, Align::Center, true),
        TipoBloco::Tarefa => {
            risco(r, true, &[(2.5, 2.5), (15.5, 2.5), (15.5, 15.5), (2.5, 15.5)]);
            risco(r, false, &[(5.5, 9.0), (8.0, 11.5), (12.5, 6.0)]);
        }
        TipoBloco::Alternar => r.fill_poly(&pts(&[(5.0, 3.5), (5.0, 14.5), (14.0, 9.0)]), cor),
        TipoBloco::Pagina => {
            risco(r, true, &[(3.5, 1.5), (11.5, 1.5), (15.0, 5.0), (15.0, 16.5), (3.5, 16.5)]);
            risco(r, false, &[(6.0, 9.0), (12.0, 9.0)]);
            risco(r, false, &[(6.0, 12.5), (12.0, 12.5)]);
        }
        TipoBloco::Chamada => {
            risco(r, true, &[(1.5, 3.5), (16.5, 3.5), (16.5, 14.5), (1.5, 14.5)]);
            r.circle(x + 5.5 * s, y + 9.0 * s, 1.7 * s, cor);
            risco(r, false, &[(9.5, 9.0), (14.0, 9.0)]);
        }
        TipoBloco::Citacao => {
            risco(r, false, &[(3.0, 3.0), (3.0, 15.0)]);
            risco(r, false, &[(7.0, 6.0), (15.5, 6.0)]);
            risco(r, false, &[(7.0, 12.0), (13.0, 12.0)]);
        }
        TipoBloco::Codigo => {
            risco(r, false, &[(6.5, 4.0), (2.0, 9.0), (6.5, 14.0)]);
            risco(r, false, &[(11.5, 4.0), (16.0, 9.0), (11.5, 14.0)]);
        }
        TipoBloco::Divisoria => risco(r, false, &[(1.5, 9.0), (16.5, 9.0)]),
    }
}

/// "+" e alça do bloco sob o mouse (ou do menu aberto, ou do arrasto), mais a linha de inserção
/// e o bloco levado pelo arrasto.
pub fn alcas(r: &mut Renderer, pal: &Pal, ed: &Editor, v: &mut Vista, hover: Option<Acao>, hits: &mut Vec<(Rect, Acao)>) {
    let s = r.scale;
    let (col_x, largura, linhas) = faixas(r, ed, v);
    if let Some(a) = v.ui.arrastando {
        if let Some(&(y, h)) = linhas.get(a.linha) {
            let fim = ed.fim_do_bloco(a.linha);
            let fundo = linhas.get(fim).map_or(y + h, |&(y2, h2)| y2 + h2);
            r.round_rect(Rect::new(col_x - 4.0 * s, y - 2.0 * s, largura + 8.0 * s, fundo - y + 4.0 * s), 4.0 * s, with_alpha(pal.destaque, 0.1));
        }
        if destino(ed, a.linha, a.vao).is_some() {
            r.round_rect(Rect::new(col_x, y_do_vao(&linhas, a.vao, s) - 1.5 * s, largura, 3.0 * s), 1.5 * s, pal.destaque);
        }
    }
    let l = v.ui.arrastando.map(|a| a.linha).or(v.ui.acoes.map(|a| a.linha)).or(v.ui.sobre);
    let Some((l, &(y, h))) = l.and_then(|l| linhas.get(l).map(|f| (l, f))).filter(|(l, f)| *l >= 1 && *l < ed.linhas() && f.1 > 0.0) else { return };
    if y + h <= 0.0 || y >= r.height as f32 {
        return;
    }
    let (mais, alca) = botoes(col_x, y, s);
    for (rc, a) in [(mais, Acao::Inserir(l)), (alca, Acao::Alca(l))] {
        if hover == Some(a) {
            r.round_rect(rc, 4.0 * s, pal.selecionado);
        }
        hits.push((rc, a));
    }
    let (c, d) = (mais.x + mais.w / 2.0, mais.y + mais.h / 2.0);
    r.round_rect(Rect::new(c - 5.5 * s, d - 0.8 * s, 11.0 * s, 1.6 * s), 0.8 * s, pal.apagado);
    r.round_rect(Rect::new(c - 0.8 * s, d - 5.5 * s, 1.6 * s, 11.0 * s), 0.8 * s, pal.apagado);
    for (k, j) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (1.0, 1.0)] {
        r.circle(alca.x + alca.w / 2.0 + k * 2.8 * s, alca.y + alca.h / 2.0 + j * 4.5 * s, 1.35 * s, pal.apagado);
    }
}

/// Menu de blocos (do "/" e do "+") abaixo do cursor, com a prévia do item ao lado.
pub fn menu(r: &mut Renderer, pal: &Pal, ed: &Editor, v: &mut Vista, hover: Option<Acao>, hits: &mut Vec<(Rect, Acao)>) {
    let Some(itens) = v.menu_itens(ed) else {
        v.ui.area_menu = None;
        return;
    };
    let s = r.scale;
    let (campo, sel) = v.menu.map_or((false, 0), |m| (m.campo, m.sel));
    let n = itens.len();
    let sel = sel.min(n.saturating_sub(1));
    let vis = n.clamp(1, VISIVEIS);
    if v.ui.ultimo_sel != sel {
        v.ui.topo = topo_visivel(v.ui.topo, sel, vis);
        v.ui.ultimo_sel = sel;
    }
    v.ui.topo = v.ui.topo.min(n.saturating_sub(vis));
    v.ui.visiveis = vis;
    let topo = v.ui.topo;
    let c = rect_cursor(r, ed, v, ed.cursor, v.fim_de_linha);
    let (w, h) = (r.width as f32, r.height as f32);
    let (larg, pad, margem) = (MENU_L * s, 6.0 * s, 8.0 * s);
    let (filtro_h, rodape) = (if campo { FILTRO_H * s } else { 0.0 }, RODAPE_H * s);
    let alt = filtro_h + vis as f32 * LINHA * s + 2.0 * pad + rodape;
    let minx = LATERAL * s + margem;
    let previa = n > 0 && w - minx - margem >= larg + (8.0 + PREVIA_L) * s;
    let total = larg + if previa { (8.0 + PREVIA_L) * s } else { 0.0 };
    let x = c.x.min(w - total - margem).max(minx);
    let abaixo = c.y + c.h + 6.0 * s;
    let y = if abaixo + alt <= h - margem { abaixo } else { (c.y - 6.0 * s - alt).max(margem) };
    let rc = Rect::new(x, y, larg, alt);
    caixa(r, pal, rc);
    v.ui.area_menu = Some(rc);
    hits.push((rc, Acao::Nada));
    let mut topo_y = y + pad;
    if campo {
        let f = Rect::new(x + pad, topo_y, larg - 2.0 * pad, filtro_h - 4.0 * s);
        r.round_rect(f.inflate(1.0 * s), 6.0 * s, pal.borda);
        r.round_rect(f, 6.0 * s, pal.fundo);
        let digitado = v.filtro_texto(ed).unwrap_or_default();
        let (texto, cor) = if digitado.is_empty() { ("Digite para filtrar…".to_string(), pal.apagado) } else { (digitado, pal.texto) };
        r.text(&texto, Rect::new(f.x + 10.0 * s, f.y, f.w - 20.0 * s, f.h), 14.0 * s, cor, Align::Left, false);
        topo_y += filtro_h;
    }
    if n == 0 {
        r.text("Nenhum resultado", Rect::new(x + pad + 10.0 * s, topo_y, larg - 2.0 * pad, LINHA * s), 14.0 * s, pal.apagado, Align::Left, false);
    }
    let mut sob = None;
    for (linha, (k, t)) in itens.iter().enumerate().skip(topo).take(vis).enumerate() {
        let a = Acao::Menu(k);
        let rl = Rect::new(x + pad, topo_y + linha as f32 * LINHA * s, larg - 2.0 * pad - 6.0 * s, LINHA * s);
        if k == sel {
            r.round_rect(rl, 5.0 * s, pal.selecionado);
        } else if hover == Some(a) {
            r.round_rect(rl, 5.0 * s, pal.sobre);
        }
        if hover == Some(a) {
            sob = Some(*t);
        }
        icone_tipo(r, *t, rl.x + 8.0 * s, rl.y + (rl.h - 18.0 * s) / 2.0, pal.icone);
        r.text(t.nome(), Rect::new(rl.x + 36.0 * s, rl.y, rl.w - 90.0 * s, rl.h), 14.0 * s, pal.texto, Align::Left, false);
        r.text(atalho_do_tipo(*t), Rect::new(rl.x + rl.w - 70.0 * s, rl.y, 62.0 * s, rl.h), 12.0 * s, pal.apagado, Align::Right, false);
        hits.push((rl, a));
    }
    if n > vis {
        // barra de rolagem fina à direita
        let trilho = Rect::new(x + larg - pad - 4.0 * s, topo_y, 3.0 * s, vis as f32 * LINHA * s);
        let (alt_b, ini) = (trilho.h * vis as f32 / n as f32, trilho.h * topo as f32 / n as f32);
        r.round_rect(Rect::new(trilho.x, trilho.y + ini, trilho.w, alt_b), 1.5 * s, pal.divisoria);
    }
    let base = y + alt - rodape;
    r.round_rect(Rect::new(x + pad, base, larg - 2.0 * pad, 1.0 * s), 0.0, pal.borda);
    r.text("Fechar menu", Rect::new(x + pad + 10.0 * s, base, 140.0 * s, rodape), 12.0 * s, pal.apagado, Align::Left, false);
    r.text("esc", Rect::new(x + larg - pad - 70.0 * s, base, 62.0 * s, rodape), 12.0 * s, pal.apagado, Align::Right, false);
    if previa {
        if let Some(&t) = sob.as_ref().or_else(|| itens.get(sel)) {
            let pr = Rect::new(x + larg + 8.0 * s, y, PREVIA_L * s, PREVIA_H * s);
            caixa(r, pal, pr);
            hits.push((pr, Acao::Nada));
            mini(r, pal, t, Rect::new(pr.x + 8.0 * s, pr.y + 8.0 * s, pr.w - 16.0 * s, 104.0 * s));
            r.text(t.nome(), Rect::new(pr.x + 14.0 * s, pr.y + 118.0 * s, pr.w - 28.0 * s, 24.0 * s), 14.0 * s, pal.texto, Align::Left, true);
            r.text_wrap_left(descricao(t), Rect::new(pr.x + 14.0 * s, pr.y + 142.0 * s, pr.w - 28.0 * s, 34.0 * s), 12.0 * s, pal.apagado, false);
            r.text(t.dica(), Rect::new(pr.x + 14.0 * s, pr.y + 174.0 * s, pr.w - 28.0 * s, 20.0 * s), 11.0 * s, pal.apagado, Align::Left, false);
        }
    }
}

/// Mini-desenho do bloco, dentro de `rc`.
fn mini(r: &mut Renderer, pal: &Pal, t: TipoBloco, rc: Rect) {
    let s = r.scale;
    r.round_rect(rc, 6.0 * s, pal.fundo);
    let (x, mut y) = (rc.x + 16.0 * s, rc.y + 16.0 * s);
    let barra = |r: &mut Renderer, x: f32, y: f32, w: f32| r.round_rect(Rect::new(x, y, w * s, 6.0 * s), 3.0 * s, pal.divisoria);
    match t {
        TipoBloco::Paragrafo => {
            for w in [170.0, 140.0, 156.0] {
                barra(r, x, y, w);
                y += 16.0 * s;
            }
        }
        TipoBloco::Titulo1 | TipoBloco::Titulo2 | TipoBloco::Titulo3 | TipoBloco::Titulo4 => {
            let (nome, tam) = match t {
                TipoBloco::Titulo1 => ("Título 1", 24.0),
                TipoBloco::Titulo2 => ("Título 2", 20.0),
                TipoBloco::Titulo3 => ("Título 3", 17.0),
                _ => ("Título 4", 14.0),
            };
            r.text(nome, Rect::new(x, y - 4.0 * s, rc.w - 32.0 * s, 32.0 * s), tam * s, pal.texto, Align::Left, true);
            barra(r, x, y + 40.0 * s, 160.0);
            barra(r, x, y + 56.0 * s, 120.0);
        }
        TipoBloco::Marcador | TipoBloco::Numerada | TipoBloco::Tarefa => {
            for (i, w) in [120.0, 150.0, 100.0].into_iter().enumerate() {
                let (cy, ix) = (y + 4.0 * s, x + 4.0 * s);
                match t {
                    TipoBloco::Marcador => r.circle(ix + 2.0 * s, cy, 2.0 * s, pal.texto),
                    TipoBloco::Numerada => r.text(&format!("{}.", i + 1), Rect::new(x - 4.0 * s, y - 6.0 * s, 20.0 * s, 16.0 * s), 11.0 * s, pal.texto, Align::Right, false),
                    _ => {
                        let c = Rect::new(ix - 2.0 * s, cy - 6.0 * s, 12.0 * s, 12.0 * s);
                        r.round_rect(c, 3.0 * s, if i == 0 { pal.destaque } else { pal.icone });
                        r.round_rect(c.inflate(-1.3 * s), 2.0 * s, if i == 0 { pal.destaque } else { pal.fundo });
                    }
                }
                barra(r, x + 24.0 * s, y + 1.0 * s, w);
                y += 20.0 * s;
            }
        }
        TipoBloco::Alternar => {
            r.fill_poly(&[(x + 2.0 * s, y - 1.0 * s), (x + 2.0 * s, y + 9.0 * s), (x + 9.0 * s, y + 4.0 * s)], pal.texto);
            barra(r, x + 18.0 * s, y + 1.0 * s, 110.0);
            for k in 1..3 {
                barra(r, x + 36.0 * s, y + (1.0 + 18.0 * k as f32) * s, 100.0 - 20.0 * k as f32);
            }
        }
        TipoBloco::Pagina => {
            let p = |a: f32, b: f32| (x + a * s, y + b * s);
            r.stroke_poly(&[p(0.0, 0.0), p(10.0, 0.0), p(14.0, 4.0), p(14.0, 20.0), p(0.0, 20.0)], true, 1.4 * s, pal.icone, 0);
            barra(r, x + 24.0 * s, y + 7.0 * s, 110.0);
        }
        TipoBloco::Chamada => {
            let caixa = Rect::new(x - 6.0 * s, y - 4.0 * s, rc.w - 20.0 * s, 44.0 * s);
            r.round_rect(caixa, 4.0 * s, pal.sobre);
            r.circle(caixa.x + 16.0 * s, caixa.y + 16.0 * s, 6.0 * s, rgb(0xF2C94C));
            barra(r, caixa.x + 32.0 * s, caixa.y + 8.0 * s, 110.0);
            barra(r, caixa.x + 32.0 * s, caixa.y + 24.0 * s, 80.0);
        }
        TipoBloco::Citacao => {
            r.round_rect(Rect::new(x, y - 2.0 * s, 3.0 * s, 28.0 * s), 1.5 * s, pal.texto);
            barra(r, x + 14.0 * s, y + 2.0 * s, 150.0);
            barra(r, x + 14.0 * s, y + 18.0 * s, 110.0);
        }
        TipoBloco::Codigo => {
            let caixa = Rect::new(x - 6.0 * s, y - 6.0 * s, rc.w - 20.0 * s, 56.0 * s);
            r.round_rect(caixa, 4.0 * s, pal.selecionado);
            barra(r, caixa.x + 12.0 * s, caixa.y + 10.0 * s, 70.0);
            barra(r, caixa.x + 28.0 * s, caixa.y + 26.0 * s, 100.0);
            barra(r, caixa.x + 12.0 * s, caixa.y + 42.0 * s, 40.0);
        }
        TipoBloco::Divisoria => {
            barra(r, x, y, 120.0);
            r.round_rect(Rect::new(x, y + 20.0 * s, rc.w - 32.0 * s, 1.5 * s), 0.0, pal.divisoria);
            barra(r, x, y + 34.0 * s, 150.0);
        }
    }
}

/// Menu de ações da alça (Duplicar, Excluir, Virar em…) e a lista de tipos de "Virar em".
pub fn acoes(r: &mut Renderer, pal: &Pal, ed: &Editor, v: &Vista, hover: Option<Acao>, hits: &mut Vec<(Rect, Acao)>) {
    let Some(a) = v.ui.acoes else { return };
    let s = r.scale;
    let (w, h) = (r.width as f32, r.height as f32);
    let (pad, margem) = (6.0 * s, 8.0 * s);
    let (larg, alt) = (ACOES_L * s, 3.0 * ACAO_H * s + 2.0 * pad);
    let rc = Rect::new(a.x.min(w - larg - margem).max(margem), a.y.min(h - alt - margem).max(margem), larg, alt);
    caixa(r, pal, rc);
    hits.push((rc, Acao::Nada));
    for (k, (nome, cor)) in [("Duplicar", pal.texto), ("Excluir", pal.vermelho), ("Virar em", pal.texto)].into_iter().enumerate() {
        let ac = Acao::AcaoBloco(k);
        let rl = Rect::new(rc.x + pad, rc.y + pad + k as f32 * ACAO_H * s, rc.w - 2.0 * pad, ACAO_H * s);
        if hover == Some(ac) || (k == 2 && a.virar) {
            r.round_rect(rl, 5.0 * s, pal.sobre);
        }
        r.text(nome, Rect::new(rl.x + 10.0 * s, rl.y, rl.w - 30.0 * s, rl.h), 14.0 * s, cor, Align::Left, false);
        if k == 2 {
            let (cx, cy) = (rl.x + rl.w - 14.0 * s, rl.y + rl.h / 2.0);
            r.stroke_poly(&[(cx - 2.0 * s, cy - 4.0 * s), (cx + 2.0 * s, cy), (cx - 2.0 * s, cy + 4.0 * s)], false, 1.4 * s, pal.apagado, 0);
        }
        hits.push((rl, ac));
    }
    if !a.virar {
        return;
    }
    let (larg2, alt2) = (VIRAR_L * s, MENU.len() as f32 * VIRAR_H * s + 2.0 * pad);
    let x2 = if rc.x + rc.w + 4.0 * s + larg2 + margem <= w { rc.x + rc.w + 4.0 * s } else { (rc.x - 4.0 * s - larg2).max(margem) };
    let r2 = Rect::new(x2, rc.y.min(h - alt2 - margem).max(margem), larg2, alt2);
    caixa(r, pal, r2);
    hits.push((r2, Acao::Nada));
    let atual = ed.tipo(a.linha);
    for (k, t) in MENU.into_iter().enumerate() {
        let ac = Acao::Virar(k);
        let rl = Rect::new(r2.x + pad, r2.y + pad + k as f32 * VIRAR_H * s, r2.w - 2.0 * pad, VIRAR_H * s);
        if hover == Some(ac) {
            r.round_rect(rl, 5.0 * s, pal.sobre);
        }
        icone_tipo(r, t, rl.x + 8.0 * s, rl.y + (rl.h - 18.0 * s) / 2.0, pal.icone);
        r.text(t.nome(), Rect::new(rl.x + 36.0 * s, rl.y, rl.w - 60.0 * s, rl.h), 14.0 * s, pal.texto, Align::Left, false);
        if t == atual {
            let (cx, cy) = (rl.x + rl.w - 16.0 * s, rl.y + rl.h / 2.0);
            r.stroke_poly(&[(cx - 4.0 * s, cy), (cx - 1.0 * s, cy + 3.0 * s), (cx + 4.0 * s, cy - 3.0 * s)], false, 1.5 * s, pal.texto, 0);
        }
        hits.push((rl, ac));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paginas::modelo::{Bloco, Pagina, Pos};

    fn editor(textos: &[&str]) -> Editor {
        let blocos = textos.iter().map(|t| Bloco { texto: (*t).into(), ..Default::default() }).collect();
        Editor::novo(Pagina { blocos, ..Default::default() })
    }

    fn textos(ed: &Editor) -> Vec<String> {
        (1..ed.linhas()).map(|l| ed.texto(l).to_string()).collect()
    }

    /// Título + 4 blocos de altura 20 com vão de 6, a partir de y = 100.
    fn linhas() -> Vec<(f32, f32)> {
        vec![(40.0, 40.0), (100.0, 20.0), (126.0, 20.0), (152.0, 20.0), (178.0, 20.0)]
    }

    #[test]
    fn hover_acha_o_bloco_pela_faixa_dos_botoes_e_pela_coluna() {
        let l = linhas();
        let (col, larg) = (300.0, 400.0);
        assert_eq!(sobre_bloco(col, larg, &l, 400.0, 110.0, 1.0), Some(1));
        assert_eq!(sobre_bloco(col, larg, &l, 400.0, 122.0, 1.0), Some(1)); // no vão, ainda do de cima
        assert_eq!(sobre_bloco(col, larg, &l, 400.0, 124.0, 1.0), Some(2));
        // a faixa dos botões à esquerda conta; mais longe, não
        assert_eq!(sobre_bloco(col, larg, &l, 260.0, 135.0, 1.0), Some(2));
        assert_eq!(sobre_bloco(col, larg, &l, 240.0, 135.0, 1.0), None);
        assert_eq!(sobre_bloco(col, larg, &l, 710.0, 135.0, 1.0), None);
        // o título (linha 0) e fora das linhas não têm botões
        assert_eq!(sobre_bloco(col, larg, &l, 400.0, 50.0, 1.0), None);
        assert_eq!(sobre_bloco(col, larg, &l, 400.0, 500.0, 1.0), None);
        // linha escondida (altura 0) não vale
        let mut e = l.clone();
        e[2].1 = 0.0;
        assert_eq!(sobre_bloco(col, larg, &e, 400.0, 130.0, 1.0), None);
    }

    #[test]
    fn botoes_ficam_fora_do_texto_e_nao_se_sobrepoem() {
        let (mais, alca) = botoes(300.0, 100.0, 1.0);
        assert!(mais.x + mais.w <= alca.x && alca.x + alca.w <= 300.0);
        assert!(!mais.contains(300.0, 110.0) && !alca.contains(300.0, 110.0));
        let (m2, a2) = botoes(300.0, 100.0, 2.0);
        assert!(m2.x + m2.w <= a2.x && a2.x + a2.w <= 300.0 && a2.w == 2.0 * alca.w);
    }

    #[test]
    fn vao_e_destino_do_arrastar() {
        let l = linhas();
        assert_eq!(vao_em(&l, 0.0), 1);
        assert_eq!(vao_em(&l, 105.0), 1);
        assert_eq!(vao_em(&l, 115.0), 2);
        assert_eq!(vao_em(&l, 135.0), 2);
        assert_eq!(vao_em(&l, 140.0), 3);
        assert_eq!(vao_em(&l, 400.0), 5);
        assert_eq!(y_do_vao(&l, 2, 1.0), 123.0);
        assert_eq!(y_do_vao(&l, 5, 1.0), 201.0);

        let ed = editor(&["a", "b", "c", "d"]);
        // levar o 1 para depois do 3: ele termina na linha 3
        assert_eq!(destino(&ed, 1, 4), Some(3));
        assert_eq!(destino(&ed, 1, 5), Some(4));
        // levar o 3 para antes do 1: linha 1
        assert_eq!(destino(&ed, 3, 1), Some(1));
        assert_eq!(destino(&ed, 3, 2), Some(2));
        // vão colado ao próprio bloco não muda nada
        assert_eq!(destino(&ed, 2, 2), None);
        assert_eq!(destino(&ed, 2, 3), None);
        assert_eq!(destino(&ed, 0, 3), None);
    }

    #[test]
    fn destino_com_filhos_e_aplicado_pelo_editor() {
        let mut ed = editor(&["a", "b", "c", "d"]);
        assert!(ed.recuar(2)); // b é filho de a
        assert_eq!(ed.fim_do_bloco(1), 2);
        // soltar dentro dos filhos ou colado: nada
        assert_eq!(destino(&ed, 1, 2), None);
        assert_eq!(destino(&ed, 1, 3), None);
        // a (com b) para depois de d: termina nas linhas 3 e 4
        let d = destino(&ed, 1, 5).unwrap();
        assert_eq!(d, 3);
        assert!(ed.mover_bloco(1, d));
        assert_eq!(textos(&ed), ["c", "d", "a", "b"]);
    }

    #[test]
    fn rolagem_e_visibilidade_do_menu() {
        assert_eq!(rolar(0, -1.0, 14, 8), 3);
        assert_eq!(rolar(3, -1.0, 14, 8), 6);
        assert_eq!(rolar(6, -1.0, 14, 8), 6); // fim da lista
        assert_eq!(rolar(2, 1.0, 14, 8), 0);
        assert_eq!(rolar(0, -1.0, 5, 8), 0); // cabe tudo
        assert_eq!(topo_visivel(0, 3, 8), 0);
        assert_eq!(topo_visivel(0, 8, 8), 1);
        assert_eq!(topo_visivel(5, 2, 8), 2);
        assert_eq!(topo_visivel(2, 13, 8), 6);
    }

    #[test]
    fn atalhos_de_teclado() {
        assert_eq!(atalho(0x44, true, false, false), Some(Atalho::Duplicar));
        assert_eq!(atalho(0x44, true, true, false), None); // AltGr
        assert_eq!(atalho(0x44, false, false, false), None);
        assert_eq!(atalho(0x44, true, false, true), None);
        assert_eq!(atalho(0x26, true, false, true), Some(Atalho::Subir));
        assert_eq!(atalho(0x28, true, false, true), Some(Atalho::Descer));
        assert_eq!(atalho(0x28, true, false, false), None);

        let mut ed = editor(&["a", "b", "c"]);
        ed.ir_para(Pos { linha: 2, car: 1 }, false);
        assert!(aplicar_atalho(&mut ed, Atalho::Duplicar));
        assert_eq!(textos(&ed), ["a", "b", "b", "c"]);
        assert_eq!(ed.cursor.linha, 3);
        assert!(aplicar_atalho(&mut ed, Atalho::Descer));
        assert_eq!(textos(&ed), ["a", "b", "c", "b"]);
        assert!(aplicar_atalho(&mut ed, Atalho::Subir));
        assert!(aplicar_atalho(&mut ed, Atalho::Subir));
        assert_eq!(textos(&ed), ["a", "b", "b", "c"]);
        // no título nada acontece
        ed.ir_para(Pos { linha: 0, car: 0 }, false);
        assert!(!aplicar_atalho(&mut ed, Atalho::Duplicar));
        assert!(!aplicar_atalho(&mut ed, Atalho::Subir));
    }

    #[test]
    fn mais_insere_paragrafo_abaixo_e_abre_o_menu_com_campo() {
        let mut ed = editor(&["a", "b"]);
        let mut v = Vista::default();
        assert!(abrir_pelo_mais(&mut ed, &mut v, 1));
        assert_eq!(textos(&ed), ["a", "/", "b"]);
        assert_eq!(ed.cursor, Pos { linha: 2, car: 1 });
        let m = v.menu.unwrap();
        assert!(m.campo && m.linha == 2);
        assert_eq!(v.menu_itens(&ed).map(|i| i.len()), Some(MENU.len()));
        // digitar filtra
        ed.inserir("toggle");
        v.atualizar_menu(&ed);
        assert_eq!(v.menu_itens(&ed), Some(vec![TipoBloco::Alternar]));
        // fechar sem escolher deixa o bloco vazio
        assert!(fechar(&mut ed, &mut v));
        assert!(v.menu.is_none());
        assert_eq!(textos(&ed), ["a", "", "b"]);
        assert_eq!(ed.tipo(2), TipoBloco::Paragrafo);
        // menu do "/" (sem campo) fecha sem mexer no texto
        let mut ed = editor(&["a", "/x"]);
        ed.ir_para(Pos { linha: 2, car: 2 }, false);
        v.abrir_menu(&ed);
        v.menu = Some(crate::paginas::desenho::Menu { linha: 2, ..Default::default() });
        assert!(!fechar(&mut ed, &mut v));
        assert_eq!(textos(&ed), ["a", "/x"]);
        assert!(!abrir_pelo_mais(&mut ed, &mut v, 0));
        assert!(!abrir_pelo_mais(&mut ed, &mut v, 99));
    }

    #[test]
    fn todo_tipo_do_menu_tem_atalho_ou_nao_e_markdown_e_descricao() {
        for t in MENU {
            assert!(!descricao(t).is_empty());
            let a = atalho_do_tipo(t);
            if !a.is_empty() {
                assert!(crate::paginas::blocos::tipo_do_atalho(a).is_some() || t == TipoBloco::Divisoria, "{t:?}");
            }
        }
    }
}
