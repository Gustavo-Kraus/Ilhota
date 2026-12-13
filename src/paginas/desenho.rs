//! Desenho (puro) das Páginas, no tema claro do Notion: barra lateral com a lista e
//! a página numa coluna central. Também responde onde um clique cai e onde o cursor
//! está. Nada aqui muda o `Editor`: as funções devolvem a `Pos` e a janela a aplica.
//!
//! Coordenadas em pixels da janela; os tamanhos são multiplicados por `r.scale`.

use super::blocos::{filtrar_menu, TipoBloco};
use super::campo::Campo;
use super::menu_blocos::{self, Ui};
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
const LIXEIRA_H: f32 = 30.0;
/// Altura do rodapé da barra: "Lixeira" e "+ Nova página".
const RODAPE: f32 = NOVA_H + LIXEIRA_H;
const PAG_MENU_L: f32 = 170.0;
const LIX_L: f32 = 440.0;
const LIX_LINHA: f32 = 36.0;
pub(super) const VERMELHO: Color = rgb(0xD44C47);
/// Recuo do texto dos itens de lista e da citação.
const RECUO_ITEM: f32 = 28.0;
const RECUO_CITACAO: f32 = 18.0;
const ALTURA_DIVISORIA: f32 = 20.0;
const CAIXA: f32 = 16.0;
const MENU_LINHA: f32 = 30.0;

pub(super) const FUNDO: Color = [1.0, 1.0, 1.0, 1.0];
const BARRA: Color = rgb(0xF7F6F3);
pub(super) const SELECIONADO: Color = rgb(0xEBEAE7);
pub(super) const SOBRE: Color = rgb(0xF0EFEC);
pub(super) const TEXTO: Color = rgb(0x37352F);
pub(super) const APAGADO: Color = rgb(0x9B9A97);
pub(super) const BORDA: Color = rgb(0xE3E2E0);
const CAIXA_BORDA: Color = rgb(0x6F6E69);
const DIVISORIA: Color = rgb(0xD3D1CB);

pub(super) const fn rgb(c: u32) -> Color {
    [(c >> 16) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, 1.0]
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Acao {
    /// Item da barra lateral.
    Pagina(usize),
    Nova,
    /// Botão "⋯" do item `i` (aparece com o mouse sobre ele).
    Mais(usize),
    /// Rodapé "Lixeira".
    Lixeira,
    /// Item do menu da página: 0 Duplicar, 1 Excluir.
    Opcao(usize),
    /// Na lixeira, o item `k`: Restaurar e "Excluir de vez".
    Restaurar(usize),
    DeVez(usize),
    /// Fundo de um menu ou painel: o clique não passa para o que está embaixo.
    Nada,
    /// A área da página: o ponto vai para `pos_em`.
    Texto,
    /// Caixa de uma tarefa; o número é a linha do editor (1 = primeiro bloco).
    Marcar(usize),
    /// Item `k` do menu `/` (índice na lista já filtrada).
    Menu(usize),
    /// "+" do bloco da linha: parágrafo abaixo e menu de blocos com filtro.
    Inserir(usize),
    /// Alça "⋮⋮" do bloco da linha: clique abre as ações, arrastar reordena.
    Alca(usize),
    /// Item do menu da alça: 0 Duplicar, 1 Excluir, 2 Virar em.
    AcaoBloco(usize),
    /// Tipo `k` de `blocos::MENU` na lista "Virar em".
    Virar(usize),
}

/// O menu `/` aberto: a `/` está no char `barra` do bloco da `linha`; o filtro é o que
/// vem depois dela até o cursor. Só a `Vista` guarda isso (nunca o desenho).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Menu {
    pub linha: usize,
    pub barra: usize,
    /// Item escolhido na lista filtrada.
    pub sel: usize,
    /// Tamanho do filtro na última checagem: mudou, a escolha volta ao primeiro.
    pub n: usize,
    /// Aberto pelo "+": mostra o campo "Digite para filtrar…".
    pub campo: bool,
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
    pub menu: Option<Menu>,
    /// Menu da página `i` (botão direito ou "⋯"), aberto no ponto (x, y).
    pub menu_pag: Option<(usize, f32, f32)>,
    /// Lixeira aberta, com as páginas apagadas.
    pub lixeira: Option<Vec<Pagina>>,
    /// "Excluir de vez" do item `k` da lixeira espera o segundo clique.
    pub confirmar: Option<usize>,
    /// "+", alça, menu de ações e arrasto dos blocos (`menu_blocos`).
    pub ui: Ui,
    blocos: Vec<Option<Pronto>>,
    titulos: Vec<Option<Pronto>>,
}

impl Vista {
    /// O que foi digitado depois da `/`; `None` se o menu está fechado ou o cursor saiu do trecho.
    pub(super) fn filtro_texto(&self, ed: &Editor) -> Option<String> {
        self.filtro(ed)
    }

    pub(super) fn filtro_texto_de(&self, m: &Menu, ed: &Editor) -> Option<String> {
        Self::filtro_do(*m, ed)
    }

    fn filtro(&self, ed: &Editor) -> Option<String> {
        Self::filtro_do(self.menu?, ed)
    }

    fn filtro_do(m: Menu, ed: &Editor) -> Option<String> {
        let c = ed.cursor;
        let ok = c.linha == m.linha && m.linha >= 1 && m.linha < ed.linhas() && c.car > m.barra && ed.texto(m.linha).chars().nth(m.barra) == Some('/');
        ok.then(|| ed.texto(m.linha).chars().skip(m.barra + 1).take(c.car - m.barra - 1).collect())
    }

    /// Itens do menu aberto (pode ser vazio: "Nenhum resultado"); `None` se fechado.
    pub fn menu_itens(&self, ed: &Editor) -> Option<Vec<TipoBloco>> {
        self.filtro(ed).map(|f| filtrar_menu(&f))
    }

    /// Chamar depois de digitar `/`: abre se o bloco era vazio e agora é só a `/`.
    pub fn abrir_menu(&mut self, ed: &Editor) {
        let l = ed.cursor.linha;
        if l >= 1 && ed.cursor.car == 1 && ed.texto(l) == "/" && ed.tipo(l) != TipoBloco::Divisoria {
            self.menu = Some(Menu { linha: l, ..Default::default() });
            self.ui.zerar_menu();
        }
    }

    /// Fecha o menu se o cursor saiu do trecho `/filtro`; filtro novo volta ao primeiro item.
    pub fn atualizar_menu(&mut self, ed: &Editor) {
        let Some(f) = self.filtro(ed) else {
            self.menu = None;
            return;
        };
        let n = f.chars().count();
        if let Some(m) = self.menu.as_mut().filter(|m| m.n != n) {
            (m.n, m.sel) = (n, 0);
            self.ui.zerar_menu();
        }
    }

    /// Seta para cima/baixo no menu (dá a volta).
    pub fn mover_menu(&mut self, ed: &Editor, desce: bool) {
        let n = self.menu_itens(ed).map_or(0, |i| i.len());
        if let (Some(m), true) = (self.menu.as_mut(), n > 0) {
            m.sel = if desce { (m.sel + 1) % n } else { (m.sel + n - 1) % n };
        }
    }
}

struct Pronto {
    texto: String,
    largura: f32,
    s: f32,
    tamanho: f32,
    negrito: bool,
    t: TextoLayout,
}

/// Número de cada bloco, numa passada só: 1, 2, 3... dentro de uma sequência de `Numerada`, 0 nos outros.
fn numeros(tipos: impl Iterator<Item = TipoBloco>) -> Vec<usize> {
    let mut n = 0;
    tipos
        .map(|t| {
            n = if t == TipoBloco::Numerada { n + 1 } else { 0 };
            n
        })
        .collect()
}

/// Refaz o layout `i` só se a chave (texto, largura, escala, tamanho, negrito) mudou.
fn garantir<'a>(cache: &'a mut [Option<Pronto>], i: usize, r: &mut Renderer, texto: &str, largura: f32, tamanho: f32, negrito: bool) -> Option<&'a TextoLayout> {
    let s = r.scale;
    let vale = cache[i].as_ref().is_some_and(|p| p.texto == texto && p.largura == largura && p.s == s && p.tamanho == tamanho && p.negrito == negrito);
    if !vale {
        cache[i] = r.layout_texto(texto, largura, tamanho * s, negrito).map(|t| Pronto { texto: texto.into(), largura, s, tamanho, negrito, t });
    }
    cache[i].as_ref().map(|p| &p.t)
}

/// Onde cada linha da página fica, sem a rolagem.
struct Folha {
    x: f32,
    largura: f32,
    /// (topo, altura) de cada linha do editor.
    linhas: Vec<(f32, f32)>,
    /// Recuo do texto de cada linha (já com a escala).
    recuos: Vec<f32>,
    /// Número de cada linha numerada (0 nas outras).
    numeros: Vec<usize>,
}

fn tamanho(linha: usize, t: TipoBloco) -> f32 {
    match (linha, t) {
        (0, _) => 40.0,
        (_, TipoBloco::Titulo1) => 30.0,
        (_, TipoBloco::Titulo2) => 24.0,
        (_, TipoBloco::Titulo3) => 20.0,
        _ => 16.0,
    }
}

fn negrito(linha: usize, t: TipoBloco) -> bool {
    linha == 0 || t.e_titulo()
}

fn recuo(t: TipoBloco) -> f32 {
    match t {
        TipoBloco::Marcador | TipoBloco::Numerada | TipoBloco::Tarefa => RECUO_ITEM,
        TipoBloco::Citacao => RECUO_CITACAO,
        _ => 0.0,
    }
}

/// Espaço extra acima de um título (menos logo depois do título da página).
fn folga_acima(linha: usize, t: TipoBloco) -> f32 {
    match t {
        _ if linha < 2 => 0.0,
        TipoBloco::Titulo1 => 14.0,
        TipoBloco::Titulo2 => 10.0,
        TipoBloco::Titulo3 => 6.0,
        _ => 0.0,
    }
}

fn montar(r: &mut Renderer, ed: &Editor, v: &mut Vista) -> Folha {
    let s = r.scale;
    let area = r.width as f32 - LATERAL * s;
    let largura = (area - 2.0 * MARGEM * s).min(COLUNA * s).max(1.0);
    let x = (LATERAL * s + (area - largura) / 2.0).round();
    let n = ed.linhas();
    v.blocos.resize_with(n, || None);
    let tipos: Vec<TipoBloco> = (0..n).map(|i| ed.tipo(i)).collect();
    let mut y = TOPO * s;
    let mut linhas = Vec::with_capacity(n);
    let mut recuos = Vec::with_capacity(n);
    for (i, &t) in tipos.iter().enumerate() {
        let rec = recuo(t) * s;
        y += folga_acima(i, t) * s;
        let h = if t == TipoBloco::Divisoria {
            v.blocos[i] = None;
            ALTURA_DIVISORIA * s
        } else {
            let tam = tamanho(i, t);
            garantir(&mut v.blocos, i, r, ed.texto(i), (largura - rec).max(1.0), tam, negrito(i, t)).map_or(tam * 1.33 * s, TextoLayout::altura)
        };
        linhas.push((y, h));
        recuos.push(rec);
        y += h + if i == 0 { VAO_TITULO } else { VAO } * s;
    }
    Folha { x, largura, linhas, recuos, numeros: numeros(tipos.into_iter()) }
}

fn layout(v: &Vista, i: usize) -> Option<&TextoLayout> {
    v.blocos.get(i)?.as_ref().map(|p| &p.t)
}

/// Posição sob o ponto (x, y) do bloco `i`, `y` relativo ao topo dele e `x` ao começo do texto.
fn no_bloco(v: &Vista, i: usize, x: f32, y: f32) -> (Pos, bool) {
    let (car, depois) = layout(v, i).map_or((0, false), |t| t.indice_em(x, y));
    (Pos { linha: i, car }, depois)
}

/// Cursor em `p` relativo ao bloco dele (sem o recuo). A divisória não tem layout: o cursor
/// dela é uma barra do tamanho do bloco.
fn no_cursor(v: &Vista, f: &Folha, p: Pos, depois: bool) -> Rect {
    layout(v, p.linha).map_or_else(|| Rect::new(0.0, 0.0, 0.0, f.linhas[p.linha].1), |t| t.cursor(p.car, depois))
}

/// Clique ou arrasto: a posição mais próxima e o `fim_de_linha` que vem com ela.
/// Aplicar com `Editor::ir_para`.
pub fn pos_em(r: &mut Renderer, ed: &Editor, v: &mut Vista, x: f32, y: f32) -> (Pos, bool) {
    let f = montar(r, ed, v);
    v.x_desejado = None;
    let y = y + v.rolagem;
    // cada linha leva metade do vão de baixo (o do título é maior)
    let meio_vao = |i| if i == 0 { VAO_TITULO } else { VAO } * r.scale / 2.0;
    let i = f.linhas.iter().enumerate().position(|(i, &(ly, h))| y < ly + h + meio_vao(i)).unwrap_or(f.linhas.len() - 1);
    let (ly, h) = f.linhas[i];
    no_bloco(v, i, x - f.x - f.recuos[i], (y - ly).min(h - 1.0).max(0.0))
}

/// Cursor (largura zero) na posição `p`, já com a rolagem.
pub fn rect_cursor(r: &mut Renderer, ed: &Editor, v: &mut Vista, p: Pos, depois: bool) -> Rect {
    let f = montar(r, ed, v);
    let c = no_cursor(v, &f, p, depois);
    Rect::new(f.x + f.recuos[p.linha] + c.x, f.linhas[p.linha].0 + c.y - v.rolagem, 0.0, c.h)
}

/// Seta para cima/baixo por linha visual, atravessando blocos. No topo vai para o
/// começo do título; embaixo, para o fim da última linha.
pub fn cima_baixo(r: &mut Renderer, ed: &Editor, v: &mut Vista, desce: bool) -> (Pos, bool) {
    let f = montar(r, ed, v);
    let p = ed.cursor;
    let c = no_cursor(v, &f, p, v.fim_de_linha);
    // a coluna guardada é a da página (com o recuo): vale entre blocos de recuos diferentes
    let x = *v.x_desejado.get_or_insert(c.x + f.recuos[p.linha]);
    let em = |v: &Vista, i: usize, y: f32| no_bloco(v, i, x - f.recuos[i], y);
    let altura = |v: &Vista, i| layout(v, i).map_or(0.0, TextoLayout::altura);
    let y = if desce { c.y + c.h + 1.0 } else { c.y - 1.0 };
    if y >= 0.0 && y < altura(v, p.linha) {
        em(v, p.linha, y)
    } else if desce && p.linha + 1 < ed.linhas() {
        em(v, p.linha + 1, 1.0)
    } else if desce {
        (Pos { car: ed.texto(p.linha).chars().count(), ..p }, false)
    } else if p.linha > 0 {
        em(v, p.linha - 1, altura(v, p.linha - 1) - 1.0)
    } else {
        (Pos { linha: 0, car: 0 }, false)
    }
}

fn ponta_da_linha(r: &mut Renderer, ed: &Editor, v: &mut Vista, x: f32) -> (Pos, bool) {
    let f = montar(r, ed, v);
    v.x_desejado = None;
    let c = no_cursor(v, &f, ed.cursor, v.fim_de_linha);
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
    (paginas as f32 * ITEM * r.scale - (r.height as f32 - (LISTA_Y + RODAPE) * r.scale)).max(0.0)
}

/// Desenha a janela inteira (sem apresentar) e devolve as áreas clicáveis; vale a última
/// que contém o ponto (o menu `/` fica por cima da caixa de marcar, que fica por cima do texto).
pub fn desenhar(r: &mut Renderer, destaque: Color, paginas: &[Pagina], ed: &Editor, v: &mut Vista, hover: Option<Acao>) -> Vec<(Rect, Acao)> {
    let s = r.scale;
    let (w, h) = (r.width as f32, r.height as f32);
    let mut hits = Vec::new();
    r.begin();
    r.round_rect(Rect::new(0.0, 0.0, w, h), 0.0, FUNDO);
    barra(r, paginas, ed.texto(0), v, hover, &mut hits);
    let caixas = pagina(r, destaque, ed, v);
    hits.push((Rect::new(LATERAL * s, 0.0, w - LATERAL * s, h), Acao::Texto));
    hits.extend(caixas);
    menu_blocos::alcas(r, destaque, ed, v, hover, &mut hits);
    menu_blocos::menu(r, ed, v, hover, &mut hits);
    menu_blocos::acoes(r, ed, v, hover, &mut hits);
    sobrepor(r, v, hover, &mut hits);
    hits
}

/// A barra lateral; `aberto` é o título da página aberta, como está sendo digitado.
pub fn barra(r: &mut Renderer, paginas: &[Pagina], aberto: &str, v: &mut Vista, hover: Option<Acao>, hits: &mut Vec<(Rect, Acao)>) {
    let s = r.scale;
    let (lado, h) = (LATERAL * s, r.height as f32);
    r.round_rect(Rect::new(0.0, 0.0, lado, h), 0.0, BARRA);
    let (topo, base) = (LISTA_Y * s, h - RODAPE * s);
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
        let visivel = Rect::new(rc.x, rc.y.max(topo), rc.w, (rc.y + rc.h).min(base) - rc.y.max(topo));
        hits.push((visivel, a));
        let mais = Acao::Mais(i);
        if [Some(a), Some(mais)].contains(&hover) || v.menu_pag.is_some_and(|m| m.0 == i) {
            let bt = Rect::new(rc.x + rc.w - 26.0 * s, rc.y + 3.0 * s, 22.0 * s, rc.h - 6.0 * s);
            if hover == Some(mais) || v.menu_pag.is_some_and(|m| m.0 == i) {
                r.round_rect(bt, 4.0 * s, BORDA);
            }
            for k in 0..3 {
                r.circle(bt.x + bt.w / 2.0 + (k as f32 - 1.0) * 5.0 * s, bt.y + bt.h / 2.0, 1.4 * s, APAGADO);
            }
            let (y0, y1) = (bt.y.max(visivel.y), (bt.y + bt.h).min(visivel.y + visivel.h));
            if y1 > y0 {
                hits.push((Rect::new(bt.x, y0, bt.w, y1 - y0), mais));
            }
        }
    }
    r.pop_clip();
    let lix = Rect::new(8.0 * s, base + 2.0 * s, lado - 16.0 * s, (LIXEIRA_H - 2.0) * s);
    if hover == Some(Acao::Lixeira) || v.lixeira.is_some() {
        r.round_rect(lix, 4.0 * s, if v.lixeira.is_some() { SELECIONADO } else { SOBRE });
    }
    r.text("Lixeira", Rect::new(lix.x + 10.0 * s, lix.y, lix.w - 10.0 * s, lix.h), 14.0 * s, APAGADO, Align::Left, false);
    hits.push((lix, Acao::Lixeira));
    let nova = Rect::new(8.0 * s, base + (LIXEIRA_H + 6.0) * s, lado - 16.0 * s, 32.0 * s);
    if hover == Some(Acao::Nova) {
        r.round_rect(nova, 4.0 * s, SELECIONADO);
    }
    r.text("+  Nova página", Rect::new(nova.x + 10.0 * s, nova.y, nova.w - 10.0 * s, nova.h), 14.0 * s, APAGADO, Align::Left, false);
    hits.push((nova, Acao::Nova));
}

/// Menu da página e painel da lixeira, por cima de tudo.
pub fn sobrepor(r: &mut Renderer, v: &Vista, hover: Option<Acao>, hits: &mut Vec<(Rect, Acao)>) {
    let s = r.scale;
    let (w, h) = (r.width as f32, r.height as f32);
    let (pad, margem) = (6.0 * s, 8.0 * s);
    let caixa = |r: &mut Renderer, rc: Rect| {
        r.round_rect(Rect::new(rc.x, rc.y + 3.0 * s, rc.w, rc.h), 8.0 * s, [0.0, 0.0, 0.0, 0.07]);
        r.round_rect(rc.inflate(1.0 * s), 9.0 * s, BORDA);
        r.round_rect(rc, 8.0 * s, FUNDO);
    };
    if let Some(itens) = &v.lixeira {
        let cab = 40.0 * s;
        let max = (((h - 2.0 * margem - cab - pad) / (LIX_LINHA * s)) as usize).max(1);
        // shortcut: passando do que cabe na janela o resto não aparece; rolar se alguém tiver tantas apagadas
        let n = itens.len().min(max);
        let alt = cab + n.max(1) as f32 * LIX_LINHA * s + pad;
        let larg = (LIX_L * s).min(w - LATERAL * s - 2.0 * margem);
        let rc = Rect::new(LATERAL * s + margem, h - margem - alt, larg, alt);
        caixa(r, rc);
        hits.push((rc, Acao::Nada));
        r.text("Lixeira", Rect::new(rc.x + 16.0 * s, rc.y, rc.w - 32.0 * s, cab), 14.0 * s, TEXTO, Align::Left, true);
        if itens.is_empty() {
            r.text("A lixeira está vazia", Rect::new(rc.x + 16.0 * s, rc.y + cab, rc.w - 32.0 * s, LIX_LINHA * s), 14.0 * s, APAGADO, Align::Left, false);
        }
        for (k, p) in itens.iter().take(n).enumerate() {
            let y = rc.y + cab + k as f32 * LIX_LINHA * s;
            let (de_vez, rest) = (Rect::new(rc.x + rc.w - 12.0 * s - 104.0 * s, y + 4.0 * s, 104.0 * s, 28.0 * s), Rect::new(rc.x + rc.w - 12.0 * s - 104.0 * s - 74.0 * s, y + 4.0 * s, 70.0 * s, 28.0 * s));
            icone(r, p.tipo, rc.x + 16.0 * s, y + LIX_LINHA * s / 2.0 - 7.0 * s);
            let tx = Rect::new(rc.x + 38.0 * s, y, rest.x - rc.x - 44.0 * s, LIX_LINHA * s);
            let (titulo, cor) = if p.titulo.is_empty() { ("Sem título", APAGADO) } else { (p.titulo.as_str(), TEXTO) };
            r.push_clip(tx);
            r.text(titulo, tx, 14.0 * s, cor, Align::Left, false);
            r.pop_clip();
            let confirma = v.confirmar == Some(k);
            for (bt, a, nome, cor) in [(rest, Acao::Restaurar(k), "Restaurar", TEXTO), (de_vez, Acao::DeVez(k), if confirma { "Confirmar" } else { "Excluir de vez" }, VERMELHO)] {
                if confirma && a == Acao::DeVez(k) {
                    r.round_rect(bt, 5.0 * s, with_alpha(VERMELHO, 0.14));
                } else if hover == Some(a) {
                    r.round_rect(bt, 5.0 * s, SOBRE);
                }
                r.text(nome, bt, 13.0 * s, cor, Align::Center, false);
                hits.push((bt, a));
            }
        }
    }
    if let Some((_, x0, y0)) = v.menu_pag {
        let (larg, alt) = (PAG_MENU_L * s, 2.0 * MENU_LINHA * s + 2.0 * pad);
        let rc = Rect::new(x0.min(w - larg - margem).max(margem), y0.min(h - alt - margem).max(margem), larg, alt);
        caixa(r, rc);
        hits.push((rc, Acao::Nada));
        for (k, (nome, cor)) in [("Duplicar", TEXTO), ("Excluir", VERMELHO)].into_iter().enumerate() {
            let a = Acao::Opcao(k);
            let linha = Rect::new(rc.x + pad, rc.y + pad + k as f32 * MENU_LINHA * s, rc.w - 2.0 * pad, MENU_LINHA * s);
            if hover == Some(a) {
                r.round_rect(linha, 5.0 * s, SOBRE);
            }
            r.text(nome, Rect::new(linha.x + 10.0 * s, linha.y, linha.w - 10.0 * s, linha.h), 14.0 * s, cor, Align::Left, false);
            hits.push((linha, a));
        }
    }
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

/// Texto cinza do bloco vazio onde está o cursor.
fn dica(linha: usize, t: TipoBloco) -> &'static str {
    match (linha, t) {
        (0, _) => "Sem título",
        (_, TipoBloco::Titulo1) => "Título 1",
        (_, TipoBloco::Titulo2) => "Título 2",
        (_, TipoBloco::Titulo3) => "Título 3",
        (_, TipoBloco::Marcador | TipoBloco::Numerada) => "Item da lista",
        (_, TipoBloco::Tarefa) => "Tarefa",
        (_, TipoBloco::Citacao) => "Citação",
        _ => "Digite / para escolher um bloco",
    }
}

/// A página de texto; devolve as caixas de marcar (áreas clicáveis, na ordem do desenho).
fn pagina(r: &mut Renderer, destaque: Color, ed: &Editor, v: &mut Vista) -> Vec<(Rect, Acao)> {
    let s = r.scale;
    let (w, h) = (r.width as f32, r.height as f32);
    let max = rolagem_max(r, ed, v);
    v.rolagem = v.rolagem.clamp(0.0, max);
    let f = montar(r, ed, v);
    let selecao = ed.selecao();
    let mut caixas = Vec::new();
    r.push_clip(Rect::new(LATERAL * s, 0.0, w - LATERAL * s, h));
    for (i, &(y, alt)) in f.linhas.iter().enumerate() {
        let y = y - v.rolagem;
        if y + alt <= 0.0 || y >= h {
            continue;
        }
        let texto = ed.texto(i);
        let t = ed.tipo(i);
        let (rec, tx) = (f.recuos[i], f.x + f.recuos[i]);
        let (neg, tam) = (negrito(i, t), tamanho(i, t) * s);
        if let Some((de, ate)) = selecao.filter(|(de, ate)| (de.linha..=ate.linha).contains(&i)) {
            let cor = with_alpha(destaque, 0.3);
            if t == TipoBloco::Divisoria {
                r.round_rect(Rect::new(f.x, y, f.largura, alt), 0.0, cor);
            } else if texto.is_empty() {
                let espaco = r.text_width(" ", tam, neg);
                r.round_rect(Rect::new(tx, y, espaco, alt), 0.0, cor);
            } else if let Some(l) = layout(v, i) {
                let ini = if i == de.linha { de.car } else { 0 };
                let fim = if i == ate.linha { ate.car } else { usize::MAX };
                for q in l.selecao(ini, fim) {
                    r.round_rect(Rect::new(tx + q.x, y + q.y, q.w, q.h), 0.0, cor);
                }
            }
        }
        // a primeira linha do texto: onde o marcador e a caixa se alinham
        let l1 = layout(v, i).map_or(Rect::new(0.0, 0.0, 0.0, alt), |l| l.cursor(0, false));
        let (ly, lh) = (y + l1.y, l1.h);
        let marca = Rect::new(f.x, ly, rec - 8.0 * s, lh);
        let feita = t == TipoBloco::Tarefa && ed.marcado(i);
        match t {
            TipoBloco::Divisoria => {
                let (cor, esp) = if ed.cursor.linha == i { (destaque, 2.0) } else { (DIVISORIA, 1.0) };
                r.round_rect(Rect::new(f.x, y + (alt - esp * s) / 2.0, f.largura, esp * s), 0.0, cor);
            }
            TipoBloco::Marcador => r.text("•", marca, tam, TEXTO, Align::Right, false),
            TipoBloco::Numerada => r.text(&format!("{}.", f.numeros[i]), marca, tam, TEXTO, Align::Right, false),
            TipoBloco::Citacao => r.round_rect(Rect::new(f.x, y, 3.0 * s, alt), 1.5 * s, TEXTO),
            TipoBloco::Tarefa => {
                let c = Rect::new(f.x + 3.0 * s, ly + (lh - CAIXA * s) / 2.0, CAIXA * s, CAIXA * s);
                if feita {
                    r.round_rect(c, 3.0 * s, destaque);
                    let p = |a: f32, b: f32| (c.x + a * c.w, c.y + b * c.h);
                    r.stroke_poly(&[p(0.24, 0.52), p(0.43, 0.72), p(0.78, 0.3)], false, 2.0 * s, FUNDO, 0);
                } else {
                    r.round_rect(c, 3.0 * s, CAIXA_BORDA);
                    r.round_rect(c.inflate(-1.5 * s), 2.0 * s, FUNDO);
                }
                caixas.push((c.inflate(4.0 * s), Acao::Marcar(i)));
            }
            _ => {}
        }
        if t != TipoBloco::Divisoria {
            if !texto.is_empty() {
                if let Some(l) = layout(v, i) {
                    r.desenhar_layout(l, tx, y, if feita { APAGADO } else { TEXTO });
                    if feita {
                        // risca cada linha visual
                        for q in l.selecao(0, usize::MAX) {
                            r.round_rect(Rect::new(tx + q.x, y + q.y + q.h * 0.55, q.w, (1.2 * s).max(1.0)), 0.0, APAGADO);
                        }
                    }
                }
            } else if i == 0 || ed.cursor.linha == i {
                r.text(dica(i, t), Rect::new(tx, y, f.largura - rec, alt), tam, APAGADO, Align::Left, neg);
            }
            if v.cursor_visivel && ed.cursor.linha == i {
                let c = no_cursor(v, &f, ed.cursor, v.fim_de_linha);
                r.round_rect(Rect::new(tx + c.x, y + c.y, (1.5 * s).max(1.0), c.h), 0.0, TEXTO);
            }
        }
    }
    r.pop_clip();
    caixas
}

/// Onde fica cada linha na janela (já com a rolagem): x e largura da coluna e (topo, altura) de cada linha.
pub fn faixas(r: &mut Renderer, ed: &Editor, v: &mut Vista) -> (f32, f32, Vec<(f32, f32)>) {
    let f = montar(r, ed, v);
    let rolagem = v.rolagem;
    (f.x, f.largura, f.linhas.iter().map(|&(y, h)| (y - rolagem, h)).collect())
}

fn pagina_falsa(titulo: &str, blocos: &[(TipoBloco, bool, &str)]) -> Pagina {
    Pagina {
        id: String::new(),
        titulo: titulo.into(),
        blocos: blocos.iter().map(|&(tipo, marcado, texto)| Bloco { tipo, marcado, texto: texto.into(), ..Default::default() }).collect(),
        ..Default::default()
    }
}

fn dados_falsos() -> (Vec<Pagina>, Editor) {
    use TipoBloco::*;
    let aberta = pagina_falsa(
        "🌱 Anotações da semana",
        &[
            (Titulo1, false, "Planejamento do trimestre"),
            (Paragrafo, false, "Reunião de alinhamento às 14h: revisão do orçamento e próximos passos. Parágrafos longos quebram sozinhos dentro da coluna central, com acentuação (ação, café, coração) e emoji colorido 🎉 👍🏽 ❤️."),
            (Titulo2, false, "Prioridades"),
            (Marcador, false, "Fechar o orçamento com o financeiro"),
            (Marcador, false, "Revisar as metas de cada equipe, com um item longo o bastante para quebrar de linha e mostrar o recuo dentro da coluna"),
            (Numerada, false, "Enviar o convite da reunião"),
            (Numerada, false, "Preparar os slides"),
            (Titulo3, false, "Para esta semana"),
            (Tarefa, true, "Comprar pão, maçã e açaí 🍓"),
            (Tarefa, false, "Marcar o dentista"),
            (Tarefa, false, "Responder a Ana sobre o orçamento"),
            (Citacao, false, "O segredo de ir em frente é começar."),
            (Divisoria, false, ""),
            (Paragrafo, false, "Fim das anotações."),
        ],
    );
    let mut ed = Editor::novo(aberta.clone());
    ed.ir_para(Pos { linha: 4, car: 9 }, false);
    ed.ir_para(Pos { linha: 6, car: 6 }, true);
    let lista = vec![
        aberta,
        pagina_falsa("Receitas 🍲", &[]),
        pagina_falsa("", &[]),
        pagina_falsa("Planejamento da viagem de férias para a Chapada Diamantina", &[]),
    ];
    (lista, ed)
}

/// Parte do `--snapshot`: `90-paginas.png` (todos os tipos de bloco) e `92-paginas-menu.png`
/// (o menu `/` aberto).
pub fn snapshot(dir: &str) -> Result<(), String> {
    use TipoBloco::{Marcador, Paragrafo, Titulo2};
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
    let aberta = pagina_falsa(
        "Ideias do projeto",
        &[(Titulo2, false, "Próximos passos"), (Marcador, false, "Montar o painel com os blocos novos"), (Paragrafo, false, "A ideia é escolher o tipo do bloco sem tirar a mão do teclado."), (Paragrafo, false, "/")],
    );
    let mut ed = Editor::novo(aberta.clone());
    ed.ir_para(Pos { linha: 4, car: 1 }, false);
    let paginas = vec![aberta, pagina_falsa("Receitas 🍲", &[]), pagina_falsa("", &[])];
    let mut v = Vista { cursor_visivel: true, ..Default::default() };
    v.abrir_menu(&ed);
    if let Some(m) = v.menu.as_mut() {
        m.sel = 2;
    }
    for _ in 0..2 {
        desenhar(&mut r, crate::ui::COR_DESTAQUE_PADRAO, &paginas, &ed, &mut v, None);
        r.save_png(&format!("{dir}/92-paginas-menu.png")).map_err(|e| format!("{e:?}"))?;
    }
    // 93: menu da página (clicou no "⋯" da segunda); 94: lixeira com um "Excluir de vez" esperando confirmação
    let (paginas, ed) = dados_falsos();
    let mut v = Vista { cursor_visivel: true, menu_pag: Some((1, (LATERAL - 70.0) * s, 76.0 * s)), ..Default::default() };
    for _ in 0..2 {
        desenhar(&mut r, crate::ui::COR_DESTAQUE_PADRAO, &paginas, &ed, &mut v, Some(Acao::Opcao(0)));
        r.save_png(&format!("{dir}/93-paginas-menu-pagina.png")).map_err(|e| format!("{e:?}"))?;
    }
    let apagadas = vec![
        pagina_falsa("Receitas de domingo 🍝", &[]),
        Pagina { tipo: Tipo::Desenho, ..pagina_falsa("Mapa da casa", &[]) },
        pagina_falsa("", &[]),
        pagina_falsa("Planejamento da viagem de férias para a Chapada Diamantina", &[]),
    ];
    let mut v = Vista { cursor_visivel: true, lixeira: Some(apagadas), confirmar: Some(1), ..Default::default() };
    for _ in 0..2 {
        desenhar(&mut r, crate::ui::COR_DESTAQUE_PADRAO, &paginas, &ed, &mut v, Some(Acao::Restaurar(0)));
        r.save_png(&format!("{dir}/94-paginas-lixeira.png")).map_err(|e| format!("{e:?}"))?;
    }
    // 95: "+" e alça do bloco sob o mouse (mouse na alça); 96: menu aberto pelo "+", com prévia;
    // 97: menu de ações da alça com "Virar em" aberto
    let (paginas, ed) = dados_falsos();
    let mut v = Vista { cursor_visivel: true, ..Default::default() };
    v.ui.sobre = Some(5);
    for _ in 0..2 {
        desenhar(&mut r, crate::ui::COR_DESTAQUE_PADRAO, &paginas, &ed, &mut v, Some(Acao::Alca(5)));
        r.save_png(&format!("{dir}/95-paginas-alca.png")).map_err(|e| format!("{e:?}"))?;
    }
    let (paginas, mut ed) = dados_falsos();
    let mut v = Vista { cursor_visivel: true, ..Default::default() };
    menu_blocos::abrir_pelo_mais(&mut ed, &mut v, 3);
    if let Some(m) = v.menu.as_mut() {
        m.sel = 9;
    }
    for _ in 0..2 {
        desenhar(&mut r, crate::ui::COR_DESTAQUE_PADRAO, &paginas, &ed, &mut v, Some(Acao::Menu(9)));
        r.save_png(&format!("{dir}/96-paginas-menu-mais.png")).map_err(|e| format!("{e:?}"))?;
    }
    let (paginas, ed) = dados_falsos();
    let mut v = Vista { cursor_visivel: true, ..Default::default() };
    let (col_x, _, linhas) = faixas(&mut r, &ed, &mut v);
    v.ui.acoes = Some(menu_blocos::Acoes { linha: 4, x: col_x - 18.0 * s, y: linhas[4].0 + 20.0 * s, virar: true });
    for _ in 0..2 {
        desenhar(&mut r, crate::ui::COR_DESTAQUE_PADRAO, &paginas, &ed, &mut v, Some(Acao::Virar(5)));
        r.save_png(&format!("{dir}/97-paginas-acoes-bloco.png")).map_err(|e| format!("{e:?}"))?;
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

    fn editor_tipos(blocos: &[(TipoBloco, &str)]) -> Editor {
        let blocos = blocos.iter().map(|&(tipo, t)| Bloco { tipo, texto: t.into(), ..Default::default() }).collect();
        Editor::novo(Pagina { id: "p".into(), blocos, ..Default::default() })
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
    fn cursor_e_clique_em_bloco_de_lista_usam_o_recuo_e_o_tamanho() {
        use TipoBloco::*;
        for s in [1.0, 1.5] {
            let mut r = renderer(s);
            let longo = "palavra ".repeat(30);
            let ed = editor_tipos(&[(Paragrafo, "texto"), (Marcador, "item um"), (Titulo1, "Título grande"), (Divisoria, ""), (Tarefa, &longo), (Citacao, "dito")]);
            let mut v = Vista::default();
            let x0 = rect_cursor(&mut r, &ed, &mut v, pos(1, 0), false).x;
            // o recuo é o da lista, e o texto vai até o fim da coluna menos ele
            assert!((rect_cursor(&mut r, &ed, &mut v, pos(2, 0), false).x - (x0 + 28.0 * s)).abs() <= 1.0);
            assert!((rect_cursor(&mut r, &ed, &mut v, pos(6, 0), false).x - (x0 + 18.0 * s)).abs() <= 1.0);
            assert!((rect_cursor(&mut r, &ed, &mut v, pos(3, 0), false).x - x0).abs() <= 1.0);
            // título maior que o parágrafo; divisória tem a altura dela
            let h = |r: &mut Renderer, v: &mut Vista, l| rect_cursor(r, &ed, v, pos(l, 0), false).h;
            assert!(h(&mut r, &mut v, 3) > h(&mut r, &mut v, 1) * 1.5);
            assert!((h(&mut r, &mut v, 4) - ALTURA_DIVISORIA * s).abs() <= 1.0);
            // ida e volta, inclusive na tarefa quebrada em várias linhas
            for p in [pos(2, 0), pos(2, 4), pos(3, 6), pos(5, 0), pos(5, 100), pos(6, 2)] {
                let c = rect_cursor(&mut r, &ed, &mut v, p, false);
                assert_eq!(pos_em(&mut r, &ed, &mut v, c.x, c.y + c.h / 2.0).0, p, "s = {s}");
            }
            // clicar na divisória cai nela (car 0)
            let c = rect_cursor(&mut r, &ed, &mut v, pos(4, 0), false);
            assert_eq!(pos_em(&mut r, &ed, &mut v, x0, c.y + c.h / 2.0).0, pos(4, 0));
        }
    }

    #[test]
    fn cima_baixo_atravessa_item_divisoria_e_paragrafo() {
        use TipoBloco::*;
        let mut r = renderer(1.5);
        let mut ed = editor_tipos(&[(Paragrafo, "uma linha bem comprida aqui"), (Marcador, "item da lista com texto"), (Divisoria, ""), (Paragrafo, "depois da divisória")]);
        let mut v = Vista::default();
        ed.ir_para(pos(1, 12), false);
        for linha in [2, 3, 4] {
            let p = cima_baixo(&mut r, &ed, &mut v, true);
            ir(&mut ed, &mut v, p);
            assert_eq!(ed.cursor.linha, linha);
        }
        for linha in [3, 2, 1] {
            let p = cima_baixo(&mut r, &ed, &mut v, false);
            ir(&mut ed, &mut v, p);
            assert_eq!(ed.cursor.linha, linha);
        }
        // a coluna da página foi mantida apesar do recuo do item
        let (a, b) = (rect_cursor(&mut r, &ed, &mut v, pos(1, 12), false).x, rect_cursor(&mut r, &ed, &mut v, ed.cursor, false).x);
        assert!((a - b).abs() < 25.0, "{a} {b}");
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
    fn rodape_mais_menu_e_lixeira() {
        let mut r = renderer(1.0);
        let (paginas, ed) = dados_falsos();
        let mut v = Vista::default();
        let cor = [0.0, 0.0, 1.0, 1.0];
        let achar = |hits: &[(Rect, Acao)], a| hits.iter().find(|h| h.1 == a).map(|h| h.0);
        let em = |hits: &[(Rect, Acao)], rc: Rect| hits.iter().rev().find(|(h, _)| h.contains(rc.x + rc.w / 2.0, rc.y + rc.h / 2.0)).map(|h| h.1);
        let hits = { let h = desenhar(&mut r, cor, &paginas, &ed, &mut v, None); r.end_pixels(); h };
        assert!(achar(&hits, Acao::Mais(1)).is_none());
        let (lix, nova) = (achar(&hits, Acao::Lixeira).unwrap(), achar(&hits, Acao::Nova).unwrap());
        assert!(lix.y + lix.h <= nova.y && em(&hits, lix) == Some(Acao::Lixeira));
        // com o mouse sobre o item, o "⋯" vale mais que ele; o resto da linha continua sendo a página
        let hits = { let h = desenhar(&mut r, cor, &paginas, &ed, &mut v, Some(Acao::Pagina(1))); r.end_pixels(); h };
        let m = achar(&hits, Acao::Mais(1)).unwrap();
        let pg = achar(&hits, Acao::Pagina(1)).unwrap();
        assert_eq!(em(&hits, m), Some(Acao::Mais(1)));
        assert_eq!(em(&hits, Rect::new(pg.x, pg.y, 2.0, pg.h)), Some(Acao::Pagina(1)));
        // menu da página: dois itens e um fundo que segura o clique
        v.menu_pag = Some((1, 100.0, 60.0));
        let hits = { let h = desenhar(&mut r, cor, &paginas, &ed, &mut v, None); r.end_pixels(); h };
        for k in 0..2 {
            assert_eq!(em(&hits, achar(&hits, Acao::Opcao(k)).unwrap()), Some(Acao::Opcao(k)));
        }
        let o = achar(&hits, Acao::Opcao(0)).unwrap();
        assert_eq!(em(&hits, Rect::new(o.x - 3.0, o.y - 3.0, 1.0, 1.0)), Some(Acao::Nada));
        // lixeira: Restaurar e Excluir de vez por item; vazia só mostra o painel
        v.menu_pag = None;
        v.lixeira = Some(vec![pagina_falsa("a", &[]), pagina_falsa("", &[])]);
        let hits = { let h = desenhar(&mut r, cor, &paginas, &ed, &mut v, None); r.end_pixels(); h };
        for k in 0..2 {
            for a in [Acao::Restaurar(k), Acao::DeVez(k)] {
                assert_eq!(em(&hits, achar(&hits, a).unwrap()), Some(a));
            }
        }
        assert!(achar(&hits, Acao::Restaurar(2)).is_none());
        assert_eq!(em(&hits, Rect::new(600.0, 20.0, 1.0, 1.0)), Some(Acao::Texto));
        v.lixeira = Some(Vec::new());
        let hits = { let h = desenhar(&mut r, cor, &paginas, &ed, &mut v, None); r.end_pixels(); h };
        assert!(!hits.iter().any(|h| matches!(h.1, Acao::Restaurar(_) | Acao::DeVez(_))) && hits.iter().any(|h| h.1 == Acao::Nada));
    }

    #[test]
    fn areas_clicaveis_e_cache() {
        let mut r = renderer(1.0);
        let (paginas, mut ed) = dados_falsos();
        let mut v = Vista { rolagem: 9999.0, ..Default::default() };
        let hits = desenhar(&mut r, [0.0, 0.0, 1.0, 1.0], &paginas, &ed, &mut v, None);
        assert!(r.end_pixels().is_some());
        // a rolagem é limitada ao que existe
        let max = rolagem_max(&mut r, &ed, &mut v);
        assert_eq!(v.rolagem, max);
        let em = |x, y| hits.iter().rev().find(|(rc, _)| rc.contains(x, y)).map(|h| h.1);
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

    #[test]
    fn clique_no_centro_da_caixa_marca_e_o_texto_continua_texto() {
        use TipoBloco::*;
        for s in [1.0, 1.5] {
            let mut r = renderer(s);
            let ed = editor_tipos(&[(Paragrafo, "antes"), (Tarefa, "uma tarefa"), (Tarefa, "outra"), (Marcador, "item")]);
            let mut v = Vista::default();
            let (paginas, _) = dados_falsos();
            let hits = desenhar(&mut r, [0.0, 0.0, 1.0, 1.0], &paginas, &ed, &mut v, None);
        assert!(r.end_pixels().is_some());
            // a ordem é a da janela: vale a última que contém o ponto
            let em = |x, y| hits.iter().rev().find(|(rc, _)| rc.contains(x, y)).map(|h| h.1);
            let caixas: Vec<_> = hits.iter().filter_map(|&(rc, a)| matches!(a, Acao::Marcar(_)).then_some((rc, a))).collect();
            assert_eq!(caixas.len(), 2);
            for &(rc, a) in &caixas {
                assert_eq!(em(rc.x + rc.w / 2.0, rc.y + rc.h / 2.0), Some(a), "s = {s}");
            }
            assert_eq!(caixas[0].1, Acao::Marcar(2));
            assert_eq!(caixas[1].1, Acao::Marcar(3));
            // o texto da tarefa, ao lado, não marca
            let c = rect_cursor(&mut r, &ed, &mut v, pos(2, 3), false);
            assert_eq!(em(c.x, c.y + c.h / 2.0), Some(Acao::Texto));
        }
    }

    #[test]
    fn numeracao_em_uma_passada_igual_a_do_editor() {
        use TipoBloco::*;
        let ed = editor_tipos(&[(Numerada, "a"), (Numerada, "b"), (Paragrafo, "x"), (Numerada, "c"), (Marcador, "m"), (Numerada, "d"), (Numerada, "e"), (Numerada, "f")]);
        let tipos: Vec<_> = (0..ed.linhas()).map(|l| ed.tipo(l)).collect();
        let n = numeros(tipos.into_iter());
        assert_eq!(n, [0, 1, 2, 0, 1, 0, 1, 2, 3]);
        for l in (1..ed.linhas()).filter(|&l| ed.tipo(l) == Numerada) {
            assert_eq!(n[l], ed.numero(l), "linha {l}");
        }
    }

    #[test]
    fn menu_abre_filtra_navega_e_fecha_pela_vista() {
        let mut ed = editor("", &["oi", ""]);
        let mut v = Vista::default();
        ed.ir_para(pos(2, 0), false);
        // "/" em bloco vazio abre; em bloco com texto, não
        ed.inserir("/");
        v.abrir_menu(&ed);
        assert_eq!(v.menu_itens(&ed).map(|i| i.len()), Some(crate::paginas::blocos::MENU.len()));
        ed.ir_para(pos(1, 2), false);
        v.menu = None;
        ed.inserir("/");
        v.abrir_menu(&ed);
        assert!(v.menu.is_none());
        // filtro: o que vem depois da "/" até o cursor
        ed.ir_para(pos(2, 1), false);
        v.abrir_menu(&ed);
        ed.inserir("t");
        ed.inserir("i");
        v.atualizar_menu(&ed);
        assert_eq!(v.menu_itens(&ed).unwrap()[..3], [TipoBloco::Titulo1, TipoBloco::Titulo2, TipoBloco::Titulo3]);
        // setas dão a volta; filtro novo volta ao primeiro
        v.mover_menu(&ed, false);
        let n = v.menu_itens(&ed).unwrap().len();
        assert_eq!(v.menu.unwrap().sel, n - 1);
        v.mover_menu(&ed, true);
        assert_eq!(v.menu.unwrap().sel, 0);
        v.mover_menu(&ed, true);
        ed.inserir("t");
        v.atualizar_menu(&ed);
        assert_eq!(v.menu.unwrap().sel, 0);
        // sem resultado continua aberto (mostra "Nenhum resultado")
        ed.inserir("zzz");
        v.atualizar_menu(&ed);
        assert_eq!(v.menu_itens(&ed), Some(vec![]));
        // cursor para fora do trecho fecha
        ed.ir_para(pos(2, 0), false);
        v.atualizar_menu(&ed);
        assert!(v.menu.is_none());
        // apagar a "/" (aqui, tudo) também fecha
        v.menu = Some(Menu { linha: 2, ..Default::default() });
        ed.selecionar_tudo();
        ed.apagar_atras();
        v.atualizar_menu(&ed);
        assert!(v.menu.is_none());
    }

    #[test]
    fn menu_aparece_no_desenho_e_clica_por_item() {
        let mut r = renderer(1.0);
        let mut ed = editor("T", &["a", "/"]);
        let mut v = Vista::default();
        ed.ir_para(pos(2, 1), false);
        v.abrir_menu(&ed);
        let (paginas, _) = dados_falsos();
        let hits = desenhar(&mut r, [0.0, 0.0, 1.0, 1.0], &paginas, &ed, &mut v, None);
        assert!(r.end_pixels().is_some());
        let itens: Vec<_> = hits.iter().filter_map(|&(rc, a)| matches!(a, Acao::Menu(_)).then_some((rc, a))).collect();
        assert_eq!(itens.len(), menu_blocos::VISIVEIS); // o resto rola
        let em = |x, y| hits.iter().rev().find(|(rc, _)| rc.contains(x, y)).map(|h| h.1);
        for (k, &(rc, _)) in itens.iter().enumerate() {
            assert_eq!(em(rc.x + rc.w / 2.0, rc.y + rc.h / 2.0), Some(Acao::Menu(k)));
        }
        // fechado, some
        v.menu = None;
        let hits = desenhar(&mut r, [0.0, 0.0, 1.0, 1.0], &paginas, &ed, &mut v, None);
        assert!(r.end_pixels().is_some());
        assert!(!hits.iter().any(|h| matches!(h.1, Acao::Menu(_))));
    }

    #[test]
    fn mais_e_alca_aparecem_so_no_bloco_sob_o_mouse_e_ficam_fora_do_texto() {
        let mut r = renderer(1.0);
        let ed = editor("T", &["a", "b", "c"]);
        let (paginas, _) = dados_falsos();
        let mut v = Vista::default();
        let hits = desenhar(&mut r, [0.0, 0.0, 1.0, 1.0], &paginas, &ed, &mut v, None);
        assert!(r.end_pixels().is_some());
        assert!(!hits.iter().any(|h| matches!(h.1, Acao::Inserir(_) | Acao::Alca(_))));
        v.ui.sobre = Some(2);
        let hits = desenhar(&mut r, [0.0, 0.0, 1.0, 1.0], &paginas, &ed, &mut v, None);
        assert!(r.end_pixels().is_some());
        let (col_x, _, linhas) = faixas(&mut r, &ed, &mut v);
        let em = |x, y| hits.iter().rev().find(|(rc, _)| rc.contains(x, y)).map(|h| h.1);
        let achar = |a| hits.iter().find(|h| h.1 == a).map(|h| h.0).unwrap();
        let (mais, alca) = (achar(Acao::Inserir(2)), achar(Acao::Alca(2)));
        assert!(mais.x >= LATERAL && mais.x + mais.w <= alca.x && alca.x + alca.w <= col_x);
        for rc in [mais, alca] {
            assert!(em(rc.x + rc.w / 2.0, rc.y + rc.h / 2.0).is_some_and(|a| matches!(a, Acao::Inserir(2) | Acao::Alca(2))));
        }
        // o texto do bloco continua sendo texto, e a vizinha não tem botões
        assert_eq!(em(col_x + 10.0, linhas[2].0 + 4.0), Some(Acao::Texto));
        assert!(!hits.iter().any(|h| matches!(h.1, Acao::Inserir(1 | 3) | Acao::Alca(1 | 3))));
    }
}
