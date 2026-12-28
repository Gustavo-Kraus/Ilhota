//! Base visual do gerenciador de tarefas: paleta, `Ui`, identificadores de clique,
//! componentes reutilizáveis e números em português. Só desenho: nada daqui mexe
//! no sistema. Posições e retângulos são em pixels da janela; tamanhos de fonte e
//! larguras de coluna são lógicos (`Ui::px` converte).

// kit para as páginas: nem toda peça já tem quem use
#![allow(dead_code)]

use crate::render::{with_alpha, Align, Color, Rect, Renderer};
use std::collections::VecDeque;

const fn hex(v: u32) -> Color {
    [(v >> 16 & 0xff) as f32 / 255.0, (v >> 8 & 0xff) as f32 / 255.0, (v & 0xff) as f32 / 255.0, 1.0]
}

const fn branco(a: f32) -> Color {
    [1.0, 1.0, 1.0, a]
}

/// Paleta escura.
pub mod cor {
    use super::{branco, hex, Color};
    pub const FUNDO: Color = hex(0x202020);
    pub const CARTAO: Color = hex(0x272727);
    pub const BORDA: Color = hex(0x353535);
    pub const TRACO: Color = branco(0.07);
    pub const HOVER: Color = branco(0.045);
    pub const HOVER_FORTE: Color = branco(0.08);
    pub const CONTROLE: Color = branco(0.06);
    pub const MARCADO: Color = branco(0.12);
    pub const TEXTO: Color = hex(0xf1f2f6);
    pub const TEXTO2: Color = hex(0xa9adbb);
    pub const TEXTO3: Color = hex(0x6f7384);
    pub const DESTAQUE: Color = hex(0x4cc2ff);
    pub const PERIGO: Color = hex(0xff6a5c);
    pub const SOBRE_PERIGO: Color = hex(0x2a0400);
    pub const CALOR: Color = hex(0xf4aa3c);
    pub const POLEGAR: Color = branco(0.2);
    pub const CPU: Color = hex(0x46cff4);
    pub const MEM: Color = hex(0x9b8cff);
    pub const DISCO: Color = hex(0xf4b446);
    pub const REDE: Color = hex(0x4fd18b);
    pub const GPU: Color = hex(0xff7aa8);
    pub const BATERIA: Color = hex(0xb6dc4b);
    pub const TEMPERATURA: Color = hex(0xff8b66);
}

/// Alturas (lógicas) da tabela.
pub const LINHA_H: f32 = 30.0;
pub const CAB_H: f32 = 38.0;
pub const CAB_TOTAL_H: f32 = 53.0;

/// O que há num ponto clicável.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Id {
    // da janela (a página não recebe)
    Aba(usize),
    Busca,
    Fixar,
    Minimizar,
    Maximizar,
    Fechar,
    Intervalo,
    Pausa,
    // das páginas
    Linha(usize),
    /// Seta de abrir/recolher da linha.
    Abrir(usize),
    Coluna(usize),
    Botao(u16),
    Item(u16),
    Alterna(u16),
    /// Barra de rolagem (arrastável).
    Barra(u8),
}

/// Botão (ícone e, se houver, texto) à direita das abas; o clique chega em `Pagina::clicar` com `Id::Botao(id)`.
pub struct BotaoBarra {
    pub id: u16,
    /// Glifo da Segoe Fluent Icons.
    pub icone: char,
    /// Vazio = só o ícone.
    pub texto: &'static str,
    pub marcado: bool,
    pub ativo: bool,
}

/// Rolagem vertical de uma lista. Quem desenha a tabela preenche as medidas.
#[derive(Default)]
pub struct Rolagem {
    pub pos: f32,
    max: f32,
    vis: f32,
    linha: f32,
    trilho: Rect,
}

impl Rolagem {
    /// Roda do mouse: `d` em pixels, positivo desce.
    pub fn rolar(&mut self, d: f32) {
        self.pos = (self.pos + d).clamp(0.0, self.max);
    }

    /// Rola o bastante para a linha `i` aparecer.
    pub fn mostrar(&mut self, i: usize) {
        let topo = i as f32 * self.linha;
        self.pos = self.pos.min(topo).max(topo + self.linha - self.vis).max(0.0);
    }

    /// Arrasto da barra: o meio do polegar vai para `y`.
    pub fn arrastar(&mut self, y: f32) {
        if self.max <= 0.0 || self.trilho.h <= 0.0 {
            return;
        }
        let h = self.polegar();
        let f = (y - self.trilho.y - h / 2.0) / (self.trilho.h - h).max(1.0);
        self.pos = f.clamp(0.0, 1.0) * self.max;
    }

    fn polegar(&self) -> f32 {
        (self.trilho.h * self.vis / (self.vis + self.max)).max(24.0).min(self.trilho.h)
    }

    /// Medidas do quadro atual: conteúdo de `total` px numa área `trilho`.
    pub fn medir(&mut self, total: f32, trilho: Rect, linha: f32) {
        (self.vis, self.linha, self.trilho) = (trilho.h, linha, trilho);
        self.max = (total - trilho.h).max(0.0);
        self.pos = self.pos.clamp(0.0, self.max);
    }
}

pub struct Coluna<'a> {
    pub titulo: &'a str,
    /// Número grande acima do nome (ex.: "41%"). Uma coluna com total aumenta o cabeçalho.
    pub total: Option<String>,
    /// Largura lógica; 0 = ocupa o que sobrar.
    pub largura: f32,
    pub alinhar: Align,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Estado {
    Normal,
    Marcada,
    /// Título de grupo: sem realce nem clique.
    Secao,
}

pub struct Grafico<'a> {
    pub dados: &'a VecDeque<f32>,
    /// Segunda série, tracejada e sem preenchimento.
    pub tracejado: Option<&'a VecDeque<f32>>,
    pub max: f32,
    pub cor: Color,
    /// Grade de 4 x 6 ao fundo.
    pub grade: bool,
}

/// Pontos de cada gráfico.
pub const PONTOS: usize = 60;

pub struct Ui {
    pub r: Renderer,
    /// Linux: arquivo do tema de cada ícone; é lido na primeira vez que aparece.
    #[cfg(not(windows))]
    icones: std::collections::HashMap<String, std::path::PathBuf>,
    /// Áreas clicáveis do quadro; a última pintada ganha.
    pub hits: Vec<(Rect, Id)>,
    pub hover: Option<Id>,
}

impl Ui {
    pub fn new(r: Renderer) -> Ui {
        Ui {
            #[cfg(not(windows))]
            icones: Default::default(),
            r,
            hits: Vec::new(),
            hover: None,
        }
    }

    /// Guarda um ícone de programa para o `draw_image` com a mesma chave.
    #[cfg(windows)]
    pub fn por_icone(&mut self, chave: &str, i: super::tipos::Icone) {
        let h = windows::Win32::UI::WindowsAndMessaging::HICON(i as _);
        self.r.add_hicon(chave, h);
        crate::explorer::shell::destroy_icon(h);
    }

    #[cfg(not(windows))]
    pub fn por_icone(&mut self, chave: &str, i: super::tipos::Icone) {
        self.icones.insert(chave.into(), i);
    }

    /// Ícone de programa em `rc`, no tamanho exato (sem borrar). Falso = não tem.
    pub fn icone_de(&mut self, chave: &str, rc: Rect) -> bool {
        #[cfg(windows)]
        let k = chave;
        #[cfg(not(windows))]
        let k = &format!("{chave}\0{}", rc.w);
        #[cfg(not(windows))]
        if !self.r.has_image(k) {
            let Some(i) = self.icones.get(chave) else { return false };
            if !self.r.add_icone(k, i, rc.w as u32) {
                self.icones.remove(chave);
                return false;
            }
        }
        if !self.r.has_image(k) {
            return false;
        }
        self.r.draw_image(k, rc, 1.0);
        true
    }

    /// Lógico → pixels, em valor inteiro (para traço não borrar).
    pub fn px(&self, v: f32) -> f32 {
        (v * self.r.scale).round()
    }

    pub fn id_em(&self, x: f32, y: f32) -> Option<Id> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    pub fn hit(&mut self, rc: Rect, id: Id) {
        self.hits.push((rc, id));
    }

    pub fn sobre(&self, id: Id) -> bool {
        self.hover == Some(id)
    }

    pub fn texto(&mut self, s: &str, rc: Rect, tam: f32, cor: Color, al: Align) {
        let t = tam * self.r.scale;
        self.r.text(s, rc, t, cor, al, false);
    }

    pub fn forte(&mut self, s: &str, rc: Rect, tam: f32, cor: Color, al: Align) {
        let t = tam * self.r.scale;
        self.r.text(s, rc, t, cor, al, true);
    }

    /// Fonte de largura fixa (caminhos, linhas de comando, endereços).
    pub fn mono(&mut self, s: &str, rc: Rect, tam: f32, cor: Color, al: Align) {
        let t = tam * self.r.scale;
        self.r.text_mono(s, rc, t, cor, al);
    }

    /// Largura em pixels de um texto normal.
    pub fn largura(&mut self, s: &str, tam: f32) -> f32 {
        let t = tam * self.r.scale;
        self.r.text_width(s, t, false)
    }

    pub fn icone(&mut self, glifo: char, rc: Rect, tam: f32, cor: Color) {
        let t = tam * self.r.scale;
        self.r.icon(glifo, rc, t, cor);
    }

    pub fn traco_h(&mut self, x: f32, y: f32, w: f32) {
        let h = self.px(1.0);
        self.r.round_rect(Rect::new(x, y.round(), w, h), 0.0, cor::TRACO);
    }

    /// Retângulo com cantos arredondados e borda de 1 px.
    pub fn moldura(&mut self, rc: Rect, raio: f32, fundo: Color, borda: Color) {
        let (r, um) = (self.px(raio), self.px(1.0));
        self.r.round_rect(rc, r, borda);
        self.r.round_rect(rc.inflate(-um), r - um, fundo);
    }

    pub fn cartao(&mut self, rc: Rect) {
        self.moldura(rc, 8.0, cor::CARTAO, cor::BORDA);
    }

    /// Com `texto`, o ícone fica à esquerda (o retângulo tem de caber os dois).
    pub fn botao_icone(&mut self, rc: Rect, glifo: char, texto: &str, id: Id, marcado: bool, ativo: bool) {
        let raio = self.px(5.0);
        if marcado {
            self.r.round_rect(rc, raio, cor::MARCADO);
        } else if ativo && self.sobre(id) {
            self.r.round_rect(rc, raio, cor::HOVER_FORTE);
        } else {
            self.r.round_rect(rc, raio, cor::HOVER);
        }
        let c = if ativo { cor::TEXTO } else { cor::TEXTO3 };
        if texto.is_empty() {
            self.icone(glifo, rc, 14.0, c);
        } else {
            self.icone(glifo, Rect::new(rc.x + self.px(8.0), rc.y, self.px(16.0), rc.h), 12.0, c);
            self.texto(texto, Rect::new(rc.x + self.px(30.0), rc.y, rc.w - self.px(30.0), rc.h), 13.0, c, Align::Left);
        }
        if ativo {
            self.hit(rc, id);
        }
    }

    /// Botão com texto; `perigo` pinta de vermelho.
    pub fn botao(&mut self, rc: Rect, texto: &str, id: Id, perigo: bool) {
        let raio = self.px(4.0);
        let fundo = match (perigo, self.sobre(id)) {
            (true, false) => cor::PERIGO,
            (true, true) => with_alpha(cor::PERIGO, 0.88),
            (false, false) => cor::CONTROLE,
            (false, true) => cor::HOVER_FORTE,
        };
        self.r.round_rect(rc, raio, fundo);
        self.texto(texto, rc, 13.0, if perigo { cor::SOBRE_PERIGO } else { cor::TEXTO }, Align::Center);
        self.hit(rc, id);
    }

    /// Controle segmentado a partir de (x, y); devolve a área total.
    pub fn segmentado(&mut self, x: f32, y: f32, itens: &[(&str, Id)], marcado: usize) -> Rect {
        let (h, um) = (self.px(30.0), self.px(1.0));
        let larguras: Vec<f32> = itens.iter().map(|(t, _)| self.largura(t, 13.0).ceil() + self.px(26.0)).collect();
        let total = Rect::new(x, y, larguras.iter().sum::<f32>() + 4.0 * um, h);
        self.moldura(total, 6.0, cor::CARTAO, cor::BORDA);
        let mut cx = x + 2.0 * um;
        for (i, ((t, id), w)) in itens.iter().zip(larguras).enumerate() {
            let rc = Rect::new(cx, y + 2.0 * um, w, h - 4.0 * um);
            if i == marcado || self.sobre(*id) {
                let raio = self.px(4.0);
                self.r.round_rect(rc, raio, if i == marcado { cor::MARCADO } else { cor::HOVER });
            }
            self.texto(t, rc, 13.0, if i == marcado { cor::TEXTO } else { cor::TEXTO2 }, Align::Center);
            self.hit(rc, *id);
            cx += w;
        }
        total
    }

    /// Etiqueta arredondada com o centro vertical em `cy`; devolve a largura.
    pub fn pilula(&mut self, x: f32, cy: f32, texto: &str, c: Color) -> f32 {
        let w = self.largura(texto, 12.0).ceil() + self.px(18.0);
        let h = self.px(20.0);
        let rc = Rect::new(x, (cy - h / 2.0).round(), w, h);
        self.moldura(rc, 10.0, cor::CARTAO, cor::BORDA);
        self.texto(texto, rc, 12.0, c, Align::Center);
        w
    }

    /// Chave liga/desliga de 40 x 20 com o canto em (x, y).
    pub fn alterna(&mut self, x: f32, y: f32, ligado: bool, id: Id) {
        let rc = Rect::new(x, y, self.px(40.0), self.px(20.0));
        let raio = rc.h / 2.0;
        if ligado {
            self.r.round_rect(rc, raio, cor::DESTAQUE);
        } else {
            self.moldura(rc, 10.0, cor::CARTAO, cor::TEXTO3);
        }
        let cx = if ligado { rc.x + rc.w - raio } else { rc.x + raio };
        let rad = self.px(if self.sobre(id) { 7.0 } else { 6.0 });
        self.r.circle(cx, rc.y + raio, rad, if ligado { cor::FUNDO } else { cor::TEXTO2 });
        self.hit(rc, id);
    }

    /// Cabeçalho + linhas (só as visíveis são desenhadas) + barra de rolagem.
    /// `ordem` = (coluna ordenada, crescente). `linha` recebe o índice, a área da
    /// linha e a célula de cada coluna (já com a margem interna).
    /// Cliques: `Id::Coluna(i)`, `Id::Linha(i)` e `Id::Barra(0)`.
    #[allow(clippy::too_many_arguments)]
    pub fn tabela(&mut self, area: Rect, colunas: &[Coluna], ordem: (usize, bool), n: usize, rol: &mut Rolagem, estado: &dyn Fn(usize) -> Estado, linha: &mut dyn FnMut(&mut Ui, usize, Rect, &[Rect])) {
        let com_total = colunas.iter().any(|c| c.total.is_some());
        let cab = self.px(if com_total { CAB_TOTAL_H } else { CAB_H });
        let (margem, pad, lh) = (self.px(8.0), self.px(10.0), self.px(LINHA_H));
        let fixas: f32 = colunas.iter().map(|c| self.px(c.largura)).sum();
        let flex = colunas.iter().filter(|c| c.largura == 0.0).count().max(1) as f32;
        let sobra = ((area.w - fixas - margem) / flex).max(0.0);
        let mut x = area.x;
        let faixas: Vec<(f32, f32)> = colunas
            .iter()
            .map(|c| {
                let w = if c.largura == 0.0 { sobra } else { self.px(c.largura) };
                x += w;
                (x - w, w)
            })
            .collect();
        for (i, (c, &(x, w))) in colunas.iter().zip(&faixas).enumerate() {
            let rc = Rect::new(x, area.y, w, cab);
            if self.sobre(Id::Coluna(i)) {
                self.r.round_rect(rc, 0.0, cor::HOVER);
            }
            let dentro = Rect::new(x + pad, area.y, (w - 2.0 * pad).max(0.0), cab);
            let ry = if com_total { area.y + self.px(27.0) } else { area.y };
            let rh = if com_total { self.px(20.0) } else { cab };
            if let Some(t) = &c.total {
                self.texto(t, Rect::new(dentro.x, area.y + self.px(6.0), dentro.w, self.px(22.0)), 15.0, cor::TEXTO, c.alinhar);
            }
            let marcada = ordem.0 == i;
            // alinhado à direita, o rótulo abre lugar para a seta depois dele
            let folga = if marcada && matches!(c.alinhar, Align::Right) { self.px(13.0) } else { 0.0 };
            self.texto(c.titulo, Rect::new(dentro.x, ry, dentro.w - folga, rh), 12.5, if marcada { cor::TEXTO } else { cor::TEXTO2 }, c.alinhar);
            if marcada {
                let tw = self.largura(c.titulo, 12.5);
                let ix = match c.alinhar {
                    Align::Left => dentro.x + tw + self.px(3.0),
                    Align::Right => dentro.x + dentro.w - self.px(10.0),
                    Align::Center => dentro.x + (dentro.w + tw) / 2.0 + self.px(3.0),
                };
                self.icone(if ordem.1 { '\u{E70E}' } else { '\u{E70D}' }, Rect::new(ix, ry, self.px(10.0), rh), 7.0, cor::TEXTO2);
            }
            self.hit(rc, Id::Coluna(i));
        }
        self.traco_h(area.x, area.y + cab, area.w);

        let topo = area.y + cab + self.px(4.0);
        let corpo = Rect::new(area.x, topo, area.w, (area.y + area.h - topo).max(0.0));
        rol.medir(n as f32 * lh, corpo, lh);
        self.r.push_clip(corpo);
        let primeira = (rol.pos / lh.max(1.0)) as usize;
        for i in primeira..n {
            let y = (corpo.y + i as f32 * lh - rol.pos).round();
            if y >= corpo.y + corpo.h {
                break;
            }
            let rc = Rect::new(area.x, y, area.w, lh);
            match estado(i) {
                Estado::Marcada => {
                    self.r.round_rect(rc, 0.0, with_alpha(cor::DESTAQUE, 0.14));
                    let barra = Rect::new(area.x, y + self.px(7.0), self.px(3.0), lh - self.px(14.0));
                    let raio = self.px(1.5);
                    self.r.round_rect(barra, raio, cor::DESTAQUE);
                }
                Estado::Normal if matches!(self.hover, Some(Id::Linha(j) | Id::Abrir(j)) if j == i) => self.r.round_rect(rc, 0.0, cor::HOVER),
                _ => {}
            }
            // só a parte visível responde ao clique
            let visivel = Rect::new(rc.x, y.max(corpo.y), rc.w, (y + lh).min(corpo.y + corpo.h) - y.max(corpo.y));
            if estado(i) != Estado::Secao {
                self.hit(visivel, Id::Linha(i));
            }
            let celulas: Vec<Rect> = faixas.iter().map(|&(x, w)| Rect::new(x + pad, y, (w - 2.0 * pad).max(0.0), lh)).collect();
            let ja = self.hits.len();
            linha(self, i, rc, &celulas);
            // o que a linha registrou fora da área visível não vale
            for h in &mut self.hits[ja..] {
                let (a, b) = (h.0.y.max(corpo.y), (h.0.y + h.0.h).min(corpo.y + corpo.h));
                (h.0.y, h.0.h) = (a, (b - a).max(0.0));
            }
        }
        self.r.pop_clip();
        self.barra_rolagem(rol, 0);
    }

    /// Polegar da rolagem no canto direito da área medida em `rol`.
    pub fn barra_rolagem(&mut self, rol: &Rolagem, n: u8) {
        if rol.max <= 0.0 {
            return;
        }
        let (t, h) = (rol.trilho, rol.polegar());
        let y = t.y + (t.h - h) * rol.pos / rol.max;
        let w = self.px(if self.sobre(Id::Barra(n)) { 6.0 } else { 3.0 });
        let rc = Rect::new(t.x + t.w - w - self.px(2.0), y, w, h);
        self.r.round_rect(rc, w / 2.0, cor::POLEGAR);
        self.hit(Rect::new(t.x + t.w - self.px(10.0), t.y, self.px(10.0), t.h), Id::Barra(n));
    }

    /// Fundo âmbar proporcional ao uso (ver `calor`).
    pub fn celula_calor(&mut self, linha: Rect, celula: Rect, alfa: f32) {
        if alfa <= 0.0 {
            return;
        }
        let pad = self.px(10.0);
        let raio = self.px(2.0);
        let um = self.px(1.0);
        self.r.round_rect(Rect::new(celula.x - pad + um, linha.y + um, celula.w + 2.0 * pad - 2.0 * um, linha.h - 2.0 * um), raio, with_alpha(cor::CALOR, alfa));
    }

    pub fn grafico(&mut self, rc: Rect, g: &Grafico) {
        if g.grade {
            for k in 1..4 {
                self.traco_h(rc.x, rc.y + rc.h * k as f32 / 4.0, rc.w);
            }
            let um = self.px(1.0);
            for k in 1..6 {
                self.r.round_rect(Rect::new((rc.x + rc.w * k as f32 / 6.0).round(), rc.y, um, rc.h), 0.0, cor::TRACO);
            }
        }
        let traco = 1.4 * self.r.scale;
        let pts = curva(rc, g.dados, g.max);
        if let (Some(&a), Some(&b)) = (pts.first(), pts.last()) {
            #[cfg(windows)]
            {
                let mut area = pts.clone();
                area.push((b.0, rc.y + rc.h));
                area.push((a.0, rc.y + rc.h));
                self.r.fill_poly(&area, with_alpha(g.cor, 0.13));
                self.r.stroke_poly(&pts, false, traco, g.cor, 0);
            }
            #[cfg(not(windows))]
            if a.0 < b.0 {
                self.r.sob_curva(&pts, rc.y + rc.h, with_alpha(g.cor, 0.13));
                self.r.risca_curva(&pts, traco, g.cor, false);
            }
        }
        if let Some(t) = g.tracejado {
            let pts = curva(rc, t, g.max);
            if pts.len() > 1 {
                #[cfg(windows)]
                self.r.stroke_poly(&pts, false, traco, g.cor, 1);
                #[cfg(not(windows))]
                self.r.risca_curva(&pts, traco, g.cor, true);
            }
        }
    }

    /// Rótulo pequeno em cima de um número grande ("3,94 GHz": a unidade sai menor).
    pub fn estatistica(&mut self, x: f32, y: f32, w: f32, rotulo: &str, valor: &str) {
        self.texto(rotulo, Rect::new(x, y, w, self.px(18.0)), 12.0, cor::TEXTO2, Align::Left);
        self.figura(x, y + self.px(18.0), w, self.px(30.0), valor, 20.0);
    }

    /// Número de tamanho `tam` seguido da unidade em tamanho menor.
    pub fn figura(&mut self, x: f32, y: f32, w: f32, h: f32, valor: &str, tam: f32) {
        let (num, unidade) = partes(valor);
        self.texto(num, Rect::new(x, y, w, h), tam, cor::TEXTO, Align::Left);
        if !unidade.is_empty() {
            let nw = self.largura(num, tam) + self.px(3.0);
            let desce = self.px((tam - 13.0) * 0.32);
            self.texto(unidade, Rect::new(x + nw, y + desce, (w - nw).max(0.0), h), 13.0, cor::TEXTO2, Align::Left);
        }
    }

    pub fn em_construcao(&mut self, area: Rect, titulo: &str) {
        self.cartao(area);
        let meio = area.y + area.h / 2.0;
        self.forte(titulo, Rect::new(area.x, meio - self.px(34.0), area.w, self.px(30.0)), 20.0, cor::TEXTO, Align::Center);
        self.texto("Em construção", Rect::new(area.x, meio, area.w, self.px(20.0)), 13.0, cor::TEXTO2, Align::Center);
    }
}

/// Quebra de linha dos textos copiados.
pub const NL: &str = crate::platform::por_sistema("\r\n", "\n");

/// Pontos da curva suave (Catmull-Rom) de um histórico, o mais novo à direita.
fn curva(rc: Rect, h: &VecDeque<f32>, max: f32) -> Vec<(f32, f32)> {
    if h.len() < 2 {
        return Vec::new();
    }
    let n = h.len().min(PONTOS);
    let passo = rc.w / (PONTOS - 1) as f32;
    let ini = rc.x + rc.w - passo * (n - 1) as f32;
    let y = |i: usize| rc.y + rc.h - (h[h.len() - n + i] / max.max(f32::EPSILON)).clamp(0.0, 1.0) * rc.h;
    let mut out = vec![(ini, y(0))];
    for i in 0..n - 1 {
        let (a, b, c, d) = (y(i.saturating_sub(1)), y(i), y(i + 1), y((i + 2).min(n - 1)));
        for k in 1..=4 {
            let t = k as f32 / 4.0;
            let v = 0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t);
            out.push((ini + (i as f32 + t) * passo, v.clamp(rc.y, rc.y + rc.h)));
        }
    }
    out
}

/// Tipo do número de uma célula de calor.
#[derive(Clone, Copy)]
pub enum Calor {
    /// 0..100.
    Percentual,
    /// Bytes.
    Memoria,
    /// Bytes/s.
    Taxa,
}

/// Opacidade do fundo âmbar (0 a 0,34).
pub fn calor(v: f64, tipo: Calor) -> f32 {
    const MB: f64 = 1_048_576.0;
    let t = match tipo {
        Calor::Percentual if v >= 1.0 => v / 40.0,
        Calor::Memoria if v >= 200.0 * MB => v / (2048.0 * MB),
        // escala logarítmica: cheio em 100 vezes o mínimo
        Calor::Taxa if v >= MB => ((v / MB).log10() / 2.0).max(0.05),
        _ => return 0.0,
    };
    0.34 * t.min(1.0) as f32
}

/// "12,3 GB" → ("12,3", "GB"); "41%" → ("41", "%").
fn partes(v: &str) -> (&str, &str) {
    if let Some((n, u)) = v.split_once(' ') {
        (n, u)
    } else if let Some(n) = v.strip_suffix('%') {
        (n, "%")
    } else {
        (v, "")
    }
}

/// Inteiro com separador de milhar: "101.267".
pub fn inteiro(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    out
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

/// "640 KB/s", "2,1 MB/s".
pub fn taxa(b: f64) -> String {
    if b < 1_048_576.0 {
        format!("{:.0} KB/s", b / 1024.0)
    } else {
        format!("{:.1} MB/s", b / 1_048_576.0).replace('.', ",")
    }
}

/// Fração 0..1 → "4,1%".
pub fn pct(v: f32) -> String {
    format!("{:.1}%", v * 100.0).replace('.', ",")
}

/// Segundos → "3d 04:12:09".
pub fn duracao(s: u64) -> String {
    let resto = format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60);
    if s >= 86400 {
        format!("{}d {resto}", s / 86400)
    } else {
        resto
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numeros_em_portugues() {
        assert_eq!((inteiro(0), inteiro(999), inteiro(2536), inteiro(1_234_567)), ("0".into(), "999".into(), "2.536".into(), "1.234.567".into()));
        assert_eq!(duracao(3 * 86400 + 4 * 3600 + 12 * 60 + 9), "3d 04:12:09");
        assert_eq!(partes("12,3 GB"), ("12,3", "GB"));
        assert_eq!(partes("41%"), ("41", "%"));
    }

    #[test]
    fn calor_das_celulas() {
        let mb = 1_048_576.0;
        assert_eq!(calor(0.9, Calor::Percentual), 0.0);
        assert_eq!(calor(40.0, Calor::Percentual), 0.34);
        assert_eq!(calor(199.0 * mb, Calor::Memoria), 0.0);
        assert_eq!(calor(4096.0 * mb, Calor::Memoria), 0.34);
        assert_eq!(calor(0.5 * mb, Calor::Taxa), 0.0);
        assert!((calor(10.0 * mb, Calor::Taxa) - 0.17).abs() < 1e-4);
    }

    #[test]
    fn rolagem_mostra_a_linha_e_arrasta() {
        let mut r = Rolagem::default();
        r.medir(1000.0, Rect::new(0.0, 0.0, 10.0, 200.0), 20.0);
        r.mostrar(30);
        assert_eq!(r.pos, 420.0);
        r.mostrar(0);
        assert_eq!(r.pos, 0.0);
        r.arrastar(10_000.0);
        assert_eq!(r.pos, 800.0);
    }
}
