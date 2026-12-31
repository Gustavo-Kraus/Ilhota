//! Desenho (puro) da página de desenho, no jeito do excalidraw.com: formas, barra de
//! ferramentas, painel de estilo, zoom, seleção com alças e as áreas clicáveis.
//! Não trata evento nem muda o `Quadro`.
//!
//! `area` é o retângulo da tela de desenho em pixels da janela; `s` é a escala do monitor.
//! px = canto de `area` + `camera.tela(p) * s`.

use super::campo::Campo;
use super::cores::{Pal, TINTA};
use super::quadro::{angulo_de, caixa, caixa_girada, contorno, girar, nome_de_imagem_ok, rabisco, Caixa, Camera, Figura, Forma, Ponto, Quadro, Traco};
use crate::render::{with_alpha, Align, Color, Rect, Renderer, Shape, TextoLayout};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Ferramenta {
    Mao,
    #[default]
    Selecionar,
    Retangulo,
    Losango,
    Elipse,
    Seta,
    Linha,
    Caneta,
    Texto,
    Nota,
    Borracha,
}

/// Botões da barra, na ordem: (ferramenta, letra, número). Serve também para os atalhos.
pub const FERRAMENTAS: [(Ferramenta, char, Option<char>); 11] = [
    (Ferramenta::Mao, 'H', None),
    (Ferramenta::Selecionar, 'V', Some('1')),
    (Ferramenta::Retangulo, 'R', Some('2')),
    (Ferramenta::Losango, 'D', Some('3')),
    (Ferramenta::Elipse, 'O', Some('4')),
    (Ferramenta::Seta, 'A', Some('5')),
    (Ferramenta::Linha, 'L', Some('6')),
    (Ferramenta::Caneta, 'P', Some('7')),
    (Ferramenta::Texto, 'T', Some('8')),
    (Ferramenta::Nota, 'N', Some('9')),
    (Ferramenta::Borracha, 'E', Some('0')),
];

impl Ferramenta {
    /// Cria forma: mostra o painel de estilo.
    fn desenha(self) -> bool {
        match self {
            Ferramenta::Mao | Ferramenta::Selecionar | Ferramenta::Borracha => false,
            Ferramenta::Retangulo
            | Ferramenta::Losango
            | Ferramenta::Elipse
            | Ferramenta::Seta
            | Ferramenta::Linha
            | Ferramenta::Caneta
            | Ferramenta::Texto
            | Ferramenta::Nota => true,
        }
    }

    fn dica(self) -> &'static str {
        match self {
            Ferramenta::Mao => "Arraste para mover a tela · Ctrl + roda dá zoom",
            Ferramenta::Selecionar => "Clique ou arraste um laço para selecionar · espaço + arrastar move a tela",
            Ferramenta::Retangulo | Ferramenta::Losango | Ferramenta::Elipse => "Arraste para desenhar · Shift mantém os lados iguais",
            Ferramenta::Seta | Ferramenta::Linha => "Arraste de uma forma até outra para prender · Shift trava o ângulo",
            Ferramenta::Caneta => "Arraste para desenhar à mão livre",
            Ferramenta::Texto => "Clique para escrever · duplo clique numa forma escreve dentro dela",
            Ferramenta::Nota => "Clique para colar uma nota adesiva",
            Ferramenta::Borracha => "Passe por cima das formas para apagar",
        }
    }
}

/// O que cada área clicável faz. As de estilo valem para a seleção e para as próximas formas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AcaoQuadro {
    /// Mantém a ferramenta depois de criar uma forma.
    Travar,
    Ferramenta(Ferramenta),
    Cor(u32),
    Fundo(Option<u32>),
    Espessura(f32),
    Traco(Traco),
    /// `true`: traço à mão.
    Rabisco(bool),
    /// `true`: cantos redondos.
    Cantos(bool),
    Opacidade(f32),
    /// `Quadro::subir(tudo)`.
    Subir(bool),
    /// `Quadro::descer(tudo)`.
    Descer(bool),
    ZoomMenos,
    /// Volta a 100%.
    ZoomZero,
    ZoomMais,
    Desfazer,
    Refazer,
    /// Cópia da seleção, um pouco deslocada.
    Duplicar,
    Agrupar,
    Desagrupar,
    /// 0 esquerda, 1 centro, 2 direita, 3 topo, 4 meio, 5 base.
    Alinhar(u8),
    /// Salvar como PNG.
    Exportar,
    /// Inserir uma imagem de arquivo.
    Imagem,
    /// Alça de redimensionar, em volta de `caixa_sel` no sentido do relógio:
    /// 0 NO, 1 N, 2 NE, 3 L, 4 SE, 5 S, 6 SO, 7 O.
    Alca(u8),
    /// Alça redonda de girar, acima da moldura.
    Girar,
    /// Ponta de uma linha ou seta selecionada sozinha: 0 a primeira, 1 a última.
    Ponta(u8),
    /// Fundo de barra ou painel: o clique não passa para o desenho.
    Painel,
    /// A tela de desenho: o ponto vai para `para_mundo`.
    Quadro,
}

/// Estado de vista da página de desenho (o conteúdo fica no `Quadro`).
pub struct VistaQuadro {
    pub ferramenta: Ferramenta,
    pub travada: bool,
    pub camera: Camera,
    pub hover: Option<AcaoQuadro>,
    /// Laço de seleção em andamento, em coordenadas do mundo.
    pub laco: Option<(Ponto, Ponto)>,
    /// Estilo das próximas formas: é o modelo para `Quadro::criar`.
    pub estilo: Forma,
    /// Texto sendo digitado dentro de uma forma; o conteúdo vai ao vivo para `Forma::texto`.
    pub edicao: Option<Edicao>,
    /// Pasta das imagens da página aberta (vazia: nenhuma é lida).
    pub pasta: PathBuf,
    /// Giro da moldura da seleção no último desenho (o cursor das alças gira junto).
    pub giro_sel: f32,
    textos: Vec<Escrito>,
}

pub struct Edicao {
    pub id: u64,
    pub campo: Campo,
    /// O cursor fica no fim da linha quebrada (vem do clique e do End).
    pub depois: bool,
    /// Coluna que cima/baixo tentam manter.
    pub x_desejado: Option<f32>,
    /// Fase acesa da piscada.
    pub aceso: bool,
}

impl Default for VistaQuadro {
    fn default() -> Self {
        VistaQuadro {
            ferramenta: Ferramenta::default(),
            travada: false,
            camera: Camera::default(),
            hover: None,
            laco: None,
            estilo: Forma::default(),
            edicao: None,
            pasta: PathBuf::new(),
            giro_sel: 0.0,
            textos: Vec::new(),
        }
    }
}

/// Layout de texto em cache, com a chave (id, texto, largura, tamanho).
struct Escrito {
    id: u64,
    texto: String,
    largura: f32,
    tamanho: f32,
    t: TextoLayout,
}

pub fn para_tela(camera: Camera, area: Rect, s: f32, p: Ponto) -> Ponto {
    let q = camera.tela(p);
    (area.x + q.0 * s, area.y + q.1 * s)
}

pub fn para_mundo(camera: Camera, area: Rect, s: f32, px: Ponto) -> Ponto {
    camera.mundo(((px.0 - area.x) / s, (px.1 - area.y) / s))
}

const FOLGA_SEL: f32 = 6.0;
const ALCA: f32 = 9.0;
/// Quanto a alça de girar fica acima do meio do topo da moldura.
const GIRO: f32 = 20.0;
const FONTE: &str = "Ink Free";
const LETRA: f32 = 20.0;

const CORES: [u32; 5] = [TINTA, 0xE03131, 0x2F9E44, 0x1971C2, 0xF08C00];
const FUNDOS: [Option<u32>; 5] = [None, Some(0xFFC9C9), Some(0xB2F2BB), Some(0xA5D8FF), Some(0xFFEC99)];
const NOTA_PADRAO: u32 = 0xFFEC99;

/// A seleção é uma linha ou seta sozinha: ganha alças só nas pontas.
fn linha_sozinha(quadro: &Quadro) -> Option<&Forma> {
    let [id] = quadro.sel[..] else { return None };
    quadro.formas.iter().find(|f| f.id == id && matches!(f.figura, Figura::Linha | Figura::Seta))
}

/// A caixa tracejada na tela: `caixa_sel` com uma folga em px (só visual).
fn moldura(area: Rect, s: f32, camera: Camera, quadro: &Quadro) -> Option<Rect> {
    let (a, b) = quadro.caixa_sel()?;
    let (a, b) = (para_tela(camera, area, s, a), para_tela(camera, area, s, b));
    Some(Rect::new(a.0, a.1, b.0 - a.0, b.1 - a.1).inflate(FOLGA_SEL * s))
}

/// As alças da seleção, nos mesmos retângulos que `desenhar` pinta. Quem redimensiona usa
/// `caixa_sel()` (sem a folga da moldura) como a caixa `de`.
pub fn alcas(area: Rect, s: f32, camera: Camera, quadro: &Quadro) -> Vec<(Rect, AcaoQuadro)> {
    let em = |p: Ponto| Rect::new(p.0, p.1, 0.0, 0.0).inflate(ALCA * s / 2.0);
    if let Some(f) = linha_sozinha(quadro) {
        let pontas = [f.pontos.first(), f.pontos.last()];
        return pontas.iter().flatten().enumerate().map(|(i, &&p)| (em(para_tela(camera, area, s, p)), AcaoQuadro::Ponta(i as u8))).collect();
    }
    let Some(m) = moldura(area, s, camera, quadro) else { return Vec::new() };
    let (x0, x1, x2) = (m.x, m.x + m.w / 2.0, m.x + m.w);
    let (y0, y1, y2) = (m.y, m.y + m.h / 2.0, m.y + m.h);
    let volta = [(x0, y0), (x1, y0), (x2, y0), (x2, y1), (x2, y2), (x1, y2), (x0, y2), (x0, y1)];
    // proporção presa: só os cantos (um lado não encolheria)
    let presa = quadro.so_proporcional();
    // forma girada sozinha: as alças giram junto, em torno do mesmo centro
    let girada = |p: Ponto| em(girar(p, (x1, y1), quadro.angulo_sel()));
    let cantos = volta.iter().enumerate().filter(|(i, _)| !presa || i % 2 == 0).map(|(i, &p)| (girada(p), AcaoQuadro::Alca(i as u8)));
    cantos.chain([(girada((x1, y0 - GIRO * s)), AcaoQuadro::Girar)]).collect()
}

/// Desenha a tela de desenho em `area` (chame depois de `r.begin()`; não apresenta).
/// Devolve as áreas clicáveis em ordem de prioridade: vale a primeira que contém o ponto
/// (barras e painéis, depois as alças, por último a tela inteira).
pub fn desenhar(r: &mut Renderer, pal: &Pal, area: Rect, quadro: &Quadro, v: &mut VistaQuadro) -> Vec<(Rect, AcaoQuadro)> {
    let s = r.scale;
    let mut hits = Vec::new();
    v.giro_sel = quadro.angulo_sel();
    r.push_clip(area);
    r.round_rect(area, 0.0, pal.fundo);
    formas(r, pal, area, quadro, v);
    cursor_do_texto(r, pal, area, quadro, v);
    // escrevendo, a moldura e as alças saem da frente
    let alcas = if v.edicao.is_some() { Vec::new() } else { alcas(area, s, v.camera, quadro) };
    if v.edicao.is_none() {
        selecao(r, pal, area, quadro, v, &alcas);
    }
    barra(r, pal, area, v, &mut hits);
    let mut do_painel = Vec::new();
    if v.ferramenta.desenha() || !quadro.sel.is_empty() {
        painel(r, pal, area, quadro, v, &mut do_painel);
    }
    rodape(r, pal, area, v, &mut hits);
    // o rodapé é pintado por cima do painel (janela baixa): o clique é dele
    hits.append(&mut do_painel);
    r.pop_clip();
    hits.extend(alcas);
    hits.push((area, AcaoQuadro::Quadro));
    hits
}

// ---------- formas ----------

fn formas(r: &mut Renderer, pal: &Pal, area: Rect, quadro: &Quadro, v: &mut VistaQuadro) {
    let s = r.scale;
    let camera = v.camera;
    let z = camera.zoom * s;
    let tela = |p: &Ponto| para_tela(camera, area, s, *p);
    let mut antigos = std::mem::take(&mut v.textos);
    for f in &quadro.formas {
        if f.pontos.is_empty() {
            continue;
        }
        let (a, b) = caixa_girada(f);
        let (a, b) = (tela(&a), tela(&b));
        // folga para a ponta da seta, o tremido e o traço grosso
        let folga = (24.0 + f.espessura) * z;
        if b.0 + folga < area.x || a.0 - folga > area.x + area.w || b.1 + folga < area.y || a.1 - folga > area.y + area.h {
            continue;
        }
        let (a, b) = caixa(f);
        let (a, b) = (tela(&a), tela(&b));
        let alfa = f.opacidade.clamp(0.0, 1.0);
        let (giro, meio) = (angulo_de(f), ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0));
        if f.figura == Figura::Imagem {
            r.push_rotacao(meio, giro);
            imagem(r, pal, &v.pasta, &f.arquivo, Rect::new(a.0, a.1, b.0 - a.0, b.1 - a.1), alfa);
            r.pop_rotacao();
            continue;
        }
        let tinta = with_alpha(pal.no_quadro(f.cor), alfa);
        let limpos = contorno(f, z);
        if f.figura == Figura::Nota {
            if let Some((c, _)) = limpos.first() {
                let sombra = Shape { rect: Rect::new(a.0, a.1, b.0 - a.0, b.1 - a.1), top_r: 8.0 * z, bottom_r: 8.0 * z, ear_r: 0.0 };
                r.push_rotacao(meio, giro);
                r.shadow(&sombra, 7.0 * z, 0.22 * alfa);
                r.pop_rotacao();
                let c: Vec<Ponto> = c.iter().map(tela).collect();
                r.fill_poly(&c, with_alpha(pal.no_quadro(f.fundo.unwrap_or(NOTA_PADRAO)), alfa));
            }
        } else {
            if let (Some(fundo), Some((c, true))) = (f.fundo, limpos.first()) {
                let c: Vec<Ponto> = c.iter().map(tela).collect();
                r.fill_poly(&c, with_alpha(pal.no_quadro(fundo), alfa));
            }
            let a_mao = f.rabisco && f.figura != Figura::Caneta;
            // duas passadas dão o traço duplo; tracejado e pontilhado ficariam borrados
            let sementes: &[u64] = if a_mao && f.traco == Traco::Continuo { &[f.id, f.id.rotate_left(17)] } else { &[f.id] };
            let largura = f.espessura * z * if sementes.len() > 1 { 0.8 } else { 1.0 };
            for (pontos, fechado) in limpos {
                for &semente in sementes {
                    let torto = if a_mao {
                        let mut p = pontos.clone();
                        if fechado {
                            p.push(p[0]);
                        }
                        rabisco(&p, semente)
                    } else {
                        pontos.clone()
                    };
                    let torto: Vec<Ponto> = torto.iter().map(tela).collect();
                    r.stroke_poly(&torto, fechado, largura, tinta, f.traco as u8);
                }
            }
        }
        if f.texto.is_empty() || matches!(f.figura, Figura::Linha | Figura::Seta | Figura::Caneta) {
            continue;
        }
        let lugar = lugar_texto(area, s, camera, f);
        let (largura, tamanho) = (lugar.largura, lugar.tamanho);
        let vale = |e: &Escrito| e.id == f.id && e.texto == f.texto && e.largura == largura && e.tamanho == tamanho;
        let pronto = match antigos.iter().position(vale) {
            Some(i) => Some(antigos.swap_remove(i)),
            None => lugar
                .layout(r, &f.texto)
                .map(|t| Escrito { id: f.id, texto: f.texto.clone(), largura, tamanho, t }),
        };
        if let Some(e) = pronto {
            let (x, y) = lugar.origem(&e.t);
            r.push_rotacao(lugar.centro, giro);
            r.desenhar_layout(&e.t, x, y, tinta);
            r.pop_rotacao();
            v.textos.push(e);
        }
    }
}

/// Chave do bitmap no cache do `Renderer` (o prefixo `pagimg:` é limpo na troca de página).
pub fn chave_imagem(path: &Path) -> String {
    format!("pagimg:{}", path.display())
}

/// A imagem na caixa `q`; nome ruim, arquivo ausente ou corrompido viram um aviso.
fn imagem(r: &mut Renderer, pal: &Pal, pasta: &Path, arquivo: &str, q: Rect, alfa: f32) {
    if !pasta.as_os_str().is_empty() && nome_de_imagem_ok(arquivo) {
        let path = pasta.join(arquivo);
        let chave = chave_imagem(&path);
        if !r.has_image(&chave) && r.add_arquivo(&chave, &path).is_none() {
            r.add_marker(&chave);
        }
        if r.tem_bitmap(&chave) {
            r.draw_image(&chave, q, alfa);
            return;
        }
    }
    r.round_rect(q, 0.0, with_alpha(pal.borda, alfa));
    r.stroke_poly(&cantos(q), true, r.scale, with_alpha(pal.apagado, alfa), 1);
    r.text("Imagem indisponível", q, 12.0 * r.scale, with_alpha(pal.texto, alfa), Align::Center, false);
}

/// Onde o texto de uma forma de caixa fica na tela: centrado nela, na largura que não vaza.
pub struct Lugar {
    pub centro: Ponto,
    /// Giro da forma: o texto gira com ela, em torno de `centro`.
    pub angulo: f32,
    pub largura: f32,
    pub tamanho: f32,
}

pub fn lugar_texto(area: Rect, s: f32, camera: Camera, f: &Forma) -> Lugar {
    let (a, b) = caixa(f);
    let (a, b) = (para_tela(camera, area, s, a), para_tela(camera, area, s, b));
    // quanto da caixa o texto pode usar sem vazar do contorno
    let parte = match f.figura {
        Figura::Elipse => 0.75,
        Figura::Losango => 0.65,
        Figura::Texto => 1.0,
        Figura::Retangulo | Figura::Nota | Figura::Linha | Figura::Seta | Figura::Caneta | Figura::Imagem => 0.9,
    };
    Lugar { centro: ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), angulo: angulo_de(f), largura: ((b.0 - a.0) * parte).max(1.0), tamanho: LETRA * camera.zoom * s }
}

impl Lugar {
    /// Ponto da tela no referencial do texto (sem o giro).
    pub fn ao_local(&self, p: Ponto) -> Ponto {
        girar(p, self.centro, -self.angulo)
    }

    /// Ponto do referencial do texto na tela.
    pub fn na_tela(&self, p: Ponto) -> Ponto {
        girar(p, self.centro, self.angulo)
    }

    pub fn layout(&self, r: &mut Renderer, texto: &str) -> Option<TextoLayout> {
        r.layout_texto_fonte(texto, self.largura, self.tamanho, FONTE, true)
    }

    /// O canto onde o layout é desenhado.
    pub fn origem(&self, t: &TextoLayout) -> Ponto {
        (self.centro.0 - self.largura / 2.0, self.centro.1 - t.altura() / 2.0)
    }
}

/// Tamanho do texto sem quebra de linha, em unidades do mundo.
pub fn medir_texto(r: &mut Renderer, texto: &str) -> Ponto {
    let t = r.layout_texto_fonte(texto, 100_000.0, LETRA, FONTE, false);
    t.map_or((0.0, LETRA), |t| (t.largura(), t.altura()))
}

/// O cursor do texto em edição, na tela (largura zero), com o layout e o canto dele.
pub fn cursor_na_forma(r: &mut Renderer, area: Rect, camera: Camera, quadro: &Quadro, e: &Edicao) -> Option<(Rect, TextoLayout, Ponto)> {
    let f = quadro.formas.iter().find(|f| f.id == e.id)?;
    let lugar = lugar_texto(area, r.scale, camera, f);
    let t = lugar.layout(r, e.campo.texto())?;
    let o = lugar.origem(&t);
    let c = t.cursor(e.campo.cursor(), e.depois);
    Some((Rect::new(o.0 + c.x, o.1 + c.y, 0.0, c.h), t, o))
}

/// Seleção e cursor do texto em edição.
fn cursor_do_texto(r: &mut Renderer, pal: &Pal, area: Rect, quadro: &Quadro, v: &VistaQuadro) {
    let Some(e) = &v.edicao else { return };
    let Some((c, t, o)) = cursor_na_forma(r, area, v.camera, quadro, e) else { return };
    let Some(f) = quadro.formas.iter().find(|f| f.id == e.id) else { return };
    let lugar = lugar_texto(area, r.scale, v.camera, f);
    r.push_rotacao(lugar.centro, lugar.angulo);
    if let Some((de, ate)) = e.campo.selecao() {
        for q in t.selecao(de, ate) {
            r.round_rect(Rect::new(o.0 + q.x, o.1 + q.y, q.w, q.h), 0.0, with_alpha(pal.destaque, 0.3));
        }
    }
    if e.aceso {
        r.round_rect(Rect::new(c.x, c.y, (1.5 * r.scale).max(1.0), c.h), 0.0, pal.texto);
    }
    r.pop_rotacao();
}

fn cantos(q: Rect) -> [Ponto; 4] {
    [(q.x, q.y), (q.x + q.w, q.y), (q.x + q.w, q.y + q.h), (q.x, q.y + q.h)]
}

fn selecao(r: &mut Renderer, pal: &Pal, area: Rect, quadro: &Quadro, v: &VistaQuadro, alcas: &[(Rect, AcaoQuadro)]) {
    let s = r.scale;
    let sozinha = linha_sozinha(quadro).is_some();
    if let Some(m) = moldura(area, s, v.camera, quadro).filter(|_| !sozinha) {
        let c = (m.x + m.w / 2.0, m.y + m.h / 2.0);
        let girados: Vec<Ponto> = cantos(m).iter().map(|&p| girar(p, c, quadro.angulo_sel())).collect();
        r.stroke_poly(&girados, true, 1.0 * s, pal.destaque, 1);
    }
    for &(q, a) in alcas {
        let (borda, dentro) = (q.w / 2.0, q.inflate(-1.2 * s));
        // quadradinho nas caixas, bolinha nas pontas e no giro
        let redonda = sozinha || a == AcaoQuadro::Girar;
        r.round_rect(q, if redonda { borda } else { 2.5 * s }, pal.destaque);
        r.round_rect(dentro, if redonda { dentro.w / 2.0 } else { 1.5 * s }, pal.fundo);
    }
    if let Some((a, b)) = v.laco {
        let (a, b) = (para_tela(v.camera, area, s, a), para_tela(v.camera, area, s, b));
        let q = Rect::new(a.0.min(b.0), a.1.min(b.1), (b.0 - a.0).abs(), (b.1 - a.1).abs());
        r.round_rect(q, 0.0, with_alpha(pal.destaque, 0.08));
        r.stroke_poly(&cantos(q), true, 1.0 * s, pal.destaque, 0);
    }
}

// ---------- interface ----------

/// Cartão flutuante.
fn ilha(r: &mut Renderer, pal: &Pal, q: Rect) {
    let s = r.scale;
    let raio = 10.0 * s;
    r.shadow(&Shape { rect: q, top_r: raio, bottom_r: raio, ear_r: 0.0 }, 8.0 * s, 0.18);
    r.round_rect(q.inflate(1.0), raio + 1.0, pal.borda);
    r.round_rect(q, raio, pal.barra);
}

/// Fundo de um botão (marcado ou sob o mouse) e a área dele.
fn botao(r: &mut Renderer, pal: &Pal, q: Rect, a: AcaoQuadro, marcado: bool, v: &VistaQuadro, hits: &mut Vec<(Rect, AcaoQuadro)>) {
    if marcado || v.hover == Some(a) {
        r.round_rect(q, 7.0 * r.scale, if marcado { pal.marcado } else { pal.selecionado });
    }
    hits.push((q, a));
}

/// Traço de um ícone desenhado numa grade de 20×20 centrada em `c`.
fn risco(r: &mut Renderer, c: Ponto, cor: Color, fechado: bool, pontos: &[Ponto]) {
    let s = r.scale;
    let p: Vec<Ponto> = pontos.iter().map(|&(x, y)| (c.0 + (x - 10.0) * s, c.1 + (y - 10.0) * s)).collect();
    r.stroke_poly(&p, fechado, 1.5 * s, cor, 0);
}

/// Pontos de um arco (graus, no sentido do relógio a partir da direita).
fn arco(centro: Ponto, rx: f32, ry: f32, de: f32, ate: f32) -> Vec<Ponto> {
    (0..=16)
        .map(|i| {
            let (s, c) = (de + (ate - de) * i as f32 / 16.0).to_radians().sin_cos();
            (centro.0 + c * rx, centro.1 + s * ry)
        })
        .collect()
}

fn icone(r: &mut Renderer, f: Ferramenta, c: Ponto, cor: Color) {
    let linha = |r: &mut Renderer, p: &[Ponto]| risco(r, c, cor, false, p);
    let forma = |r: &mut Renderer, p: &[Ponto]| risco(r, c, cor, true, p);
    match f {
        Ferramenta::Mao => {
            for (x, y) in [(6.5, 5.0), (9.5, 3.0), (12.5, 4.0), (15.5, 6.0)] {
                linha(r, &[(x, y), (x, 11.0)]);
            }
            linha(r, &[(15.5, 11.0), (15.0, 15.0), (12.5, 18.0), (9.0, 18.0), (6.5, 15.5), (3.0, 10.5), (4.5, 9.5), (6.5, 12.0), (6.5, 5.0)]);
        }
        Ferramenta::Selecionar => forma(r, &[(5.0, 3.0), (16.0, 11.5), (11.0, 12.0), (13.5, 17.0), (11.0, 18.0), (8.5, 13.0), (5.0, 16.0)]),
        Ferramenta::Retangulo => forma(r, &[
            (5.0, 4.0), (15.0, 4.0), (17.0, 6.0), (17.0, 14.0), (15.0, 16.0), (5.0, 16.0), (3.0, 14.0), (3.0, 6.0),
        ]),
        Ferramenta::Losango => forma(r, &[(10.0, 2.0), (18.0, 10.0), (10.0, 18.0), (2.0, 10.0)]),
        Ferramenta::Elipse => forma(r, &arco((10.0, 10.0), 7.5, 7.5, 0.0, 337.5)),
        Ferramenta::Seta => {
            linha(r, &[(3.0, 10.0), (17.0, 10.0)]);
            linha(r, &[(12.5, 5.5), (17.0, 10.0), (12.5, 14.5)]);
        }
        Ferramenta::Linha => linha(r, &[(3.0, 10.0), (17.0, 10.0)]),
        Ferramenta::Caneta => {
            forma(r, &[(3.0, 17.0), (4.0, 13.0), (14.0, 3.0), (17.0, 6.0), (7.0, 16.0)]);
            linha(r, &[(12.0, 5.0), (15.0, 8.0)]);
        }
        Ferramenta::Texto => {
            linha(r, &[(4.0, 17.0), (10.0, 3.0), (16.0, 17.0)]);
            linha(r, &[(6.5, 12.0), (13.5, 12.0)]);
        }
        Ferramenta::Nota => {
            forma(r, &[(4.0, 3.0), (16.0, 3.0), (16.0, 12.0), (11.0, 17.0), (4.0, 17.0)]);
            linha(r, &[(16.0, 12.0), (11.0, 12.0), (11.0, 17.0)]);
        }
        Ferramenta::Borracha => {
            forma(r, &[(2.5, 12.5), (11.5, 3.5), (17.0, 9.0), (9.0, 17.0), (7.0, 17.0)]);
            linha(r, &[(7.0, 8.0), (13.0, 14.0)]);
            linha(r, &[(9.0, 17.0), (17.0, 17.0)]);
        }
    }
}

fn barra(r: &mut Renderer, pal: &Pal, area: Rect, v: &VistaQuadro, hits: &mut Vec<(Rect, AcaoQuadro)>) {
    let s = r.scale;
    // 37: com o botão de imagem, a barra ainda cabe na janela mínima
    let (lado, vao, borda, risca) = (37.0 * s, 2.0 * s, 4.0 * s, 9.0 * s);
    let n = FERRAMENTAS.len() as f32 + 2.0;
    let largura = n * lado + (n - 1.0) * vao + risca + 2.0 * borda;
    let q = Rect::new((area.x + (area.w - largura) / 2.0).round(), area.y + 12.0 * s, largura, lado + 2.0 * borda);
    ilha(r, pal, q);
    let mut x = q.x + borda;
    let y = q.y + borda;
    let rotulo = |r: &mut Renderer, b: Rect, t: &str, marcado: bool| {
        let cor = if marcado { pal.destaque } else { pal.apagado };
        r.text(t, Rect::new(b.x, b.y + b.h - 12.0 * s, b.w - 3.0 * s, 11.0 * s), 8.5 * s, cor, Align::Right, false);
    };

    let b = Rect::new(x, y, lado, lado);
    botao(r, pal, b, AcaoQuadro::Travar, v.travada, v, hits);
    let cor = if v.travada { pal.destaque } else { pal.texto };
    let c = (b.x + lado / 2.0, b.y + 16.0 * s);
    risco(r, c, cor, true, &[(5.0, 9.0), (15.0, 9.0), (15.0, 17.0), (5.0, 17.0)]);
    // aberto solta a haste de um lado
    let pe = if v.travada { 9.0 } else { 6.0 };
    let mut haste = vec![(7.0, 9.0)];
    haste.extend(arco((10.0, 6.0), 3.0, 3.0, 180.0, 360.0));
    haste.push((13.0, pe));
    risco(r, c, cor, false, &haste);
    rotulo(r, b, "Q", v.travada);
    x += lado + vao;
    r.round_rect(Rect::new(x + risca / 2.0 - vao, y + 8.0 * s, s.max(1.0), lado - 16.0 * s), 0.0, pal.borda);
    x += risca;

    for (f, letra, numero) in FERRAMENTAS {
        let b = Rect::new(x, y, lado, lado);
        let marcado = v.ferramenta == f;
        botao(r, pal, b, AcaoQuadro::Ferramenta(f), marcado, v, hits);
        icone(r, f, (b.x + lado / 2.0, b.y + 16.0 * s), if marcado { pal.destaque } else { pal.texto });
        let t = numero.map_or_else(|| letra.to_string(), |n| format!("{letra} {n}"));
        rotulo(r, b, &t, marcado);
        x += lado + vao;
    }
    // inserir imagem: uma ação, não uma ferramenta
    let b = Rect::new(x, y, lado, lado);
    botao(r, pal, b, AcaoQuadro::Imagem, false, v, hits);
    let c = (b.x + lado / 2.0, b.y + 19.0 * s);
    risco(r, c, pal.texto, true, &[(3.0, 4.0), (17.0, 4.0), (17.0, 16.0), (3.0, 16.0)]);
    risco(r, c, pal.texto, false, &[(3.0, 14.0), (8.0, 9.0), (12.0, 13.0), (14.0, 11.0), (17.0, 14.0)]);
    risco(r, c, pal.texto, true, &arco((13.0, 7.5), 1.3, 1.3, 0.0, 337.5));
    hits.push((q, AcaoQuadro::Painel));
    let dica = Rect::new(area.x, q.y + q.h + 6.0 * s, area.w, 18.0 * s);
    r.text(v.ferramenta.dica(), dica, 12.0 * s, pal.apagado, Align::Center, false);
}

const PAINEL: f32 = 188.0;

fn painel(r: &mut Renderer, pal: &Pal, area: Rect, quadro: &Quadro, v: &VistaQuadro, hits: &mut Vec<(Rect, AcaoQuadro)>) {
    let s = r.scale;
    // mostra o estilo da primeira selecionada; sem seleção, o das próximas formas
    let marcada = quadro.formas.iter().find(|f| quadro.sel.contains(&f.id));
    let e = marcada.unwrap_or(&v.estilo);
    let alinha = quadro.unidades().len() > 1;
    let secoes = if marcada.is_some() { 9.0 + f32::from(u8::from(alinha)) } else { 7.0 };
    // shortcut: janela baixa corta o painel; rolar ou compactar se incomodar
    let q = Rect::new(area.x + 12.0 * s, area.y + 90.0 * s, PAINEL * s, (secoes * 52.0 + 14.0) * s);
    ilha(r, pal, q);
    let x = q.x + 12.0 * s;
    let mut y = q.y + 10.0 * s;
    let (lado, passo) = (28.0 * s, 34.0 * s);
    let titulo = |r: &mut Renderer, y: &mut f32, t: &str| {
        r.text(t, Rect::new(x, *y, q.w - 24.0 * s, 16.0 * s), 11.5 * s, pal.texto, Align::Left, false);
        *y += 18.0 * s;
    };
    let casa = |i: usize, y: f32| Rect::new(x + i as f32 * passo, y, lado, lado);
    let meio = |b: Rect| (b.x + b.w / 2.0, b.y + b.h / 2.0);

    // amostra de cor: anel na cor de destaque na escolhida
    let amostra = |r: &mut Renderer, b: Rect, a: AcaoQuadro, cor: Option<u32>, marcada: bool, hits: &mut Vec<(Rect, AcaoQuadro)>| {
        if marcada || v.hover == Some(a) {
            r.round_rect(b.inflate(2.5 * s), 7.0 * s, if marcada { pal.destaque } else { pal.marcado });
            r.round_rect(b.inflate(1.2 * s), 6.0 * s, pal.barra);
        }
        let dentro = b.inflate(-1.5 * s);
        match cor {
            Some(c) => r.round_rect(dentro, 4.0 * s, pal.no_quadro(c)),
            None => {
                // transparente: risco vermelho num quadrado vazio
                r.round_rect(dentro, 4.0 * s, pal.borda);
                r.round_rect(dentro.inflate(-s), 3.0 * s, pal.barra);
                let (a, z) = ((dentro.x + 3.0 * s, dentro.y + dentro.h - 3.0 * s), (dentro.x + dentro.w - 3.0 * s, dentro.y + 3.0 * s));
                r.stroke_poly(&[a, z], false, 1.5 * s, pal.vermelho, 0);
            }
        }
        hits.push((b, a));
    };

    titulo(r, &mut y, "Traço");
    for (i, c) in CORES.into_iter().enumerate() {
        amostra(r, casa(i, y), AcaoQuadro::Cor(c), Some(c), e.cor == c, hits);
    }
    y += 34.0 * s;
    titulo(r, &mut y, "Fundo");
    for (i, c) in FUNDOS.into_iter().enumerate() {
        amostra(r, casa(i, y), AcaoQuadro::Fundo(c), c, e.fundo == c, hits);
    }
    y += 34.0 * s;

    // botão de opção, com fundo cinza para parecer clicável
    let opcao = |r: &mut Renderer, b: Rect, a: AcaoQuadro, marcada: bool, hits: &mut Vec<(Rect, AcaoQuadro)>| {
        r.round_rect(b, 7.0 * s, pal.sobre);
        botao(r, pal, b, a, marcada, v, hits);
        meio(b)
    };

    titulo(r, &mut y, "Espessura");
    for (i, (w, grossura)) in [(1.0, 1.2), (2.0, 2.6), (4.0, 4.5)].into_iter().enumerate() {
        let c = opcao(r, casa(i, y), AcaoQuadro::Espessura(w), e.espessura == w, hits);
        r.stroke_poly(&[(c.0 - 7.0 * s, c.1), (c.0 + 7.0 * s, c.1)], false, grossura * s, pal.texto, 0);
    }
    y += 34.0 * s;
    titulo(r, &mut y, "Estilo do traço");
    for (i, t) in [Traco::Continuo, Traco::Tracejado, Traco::Pontilhado].into_iter().enumerate() {
        let c = opcao(r, casa(i, y), AcaoQuadro::Traco(t), e.traco == t, hits);
        r.stroke_poly(&[(c.0 - 8.0 * s, c.1), (c.0 + 8.0 * s, c.1)], false, 2.0 * s, pal.texto, t as u8);
    }
    y += 34.0 * s;
    titulo(r, &mut y, "Desenho: limpo ou à mão");
    for (i, a_mao) in [false, true].into_iter().enumerate() {
        let c = opcao(r, casa(i, y), AcaoQuadro::Rabisco(a_mao), e.rabisco == a_mao, hits);
        if a_mao {
            risco(r, c, pal.texto, false, &[(3.0, 12.0), (5.0, 9.0), (7.0, 8.0), (9.0, 10.0), (11.0, 12.0), (13.0, 12.0), (15.0, 10.0), (17.0, 8.0)]);
        } else {
            risco(r, c, pal.texto, false, &[(3.0, 10.0), (17.0, 10.0)]);
        }
    }
    y += 34.0 * s;
    titulo(r, &mut y, "Cantos");
    for (i, redondo) in [false, true].into_iter().enumerate() {
        let c = opcao(r, casa(i, y), AcaoQuadro::Cantos(redondo), e.arredondado == redondo, hits);
        if redondo {
            let mut p = vec![(5.0, 16.0)];
            p.extend(arco((12.0, 11.0), 7.0, 7.0, 180.0, 270.0));
            p.push((16.0, 4.0));
            risco(r, c, pal.texto, false, &p);
        } else {
            risco(r, c, pal.texto, false, &[(5.0, 16.0), (5.0, 4.0), (16.0, 4.0)]);
        }
    }
    y += 34.0 * s;
    titulo(r, &mut y, "Opacidade");
    for (i, o) in [0.2, 0.4, 0.6, 0.8, 1.0].into_iter().enumerate() {
        let b = casa(i, y);
        opcao(r, b, AcaoQuadro::Opacidade(o), (e.opacidade - o).abs() < 0.05, hits);
        r.text(&format!("{:.0}", o * 100.0), b, 11.0 * s, pal.texto, Align::Center, false);
    }
    y += 34.0 * s;
    if marcada.is_some() {
        titulo(r, &mut y, "Camadas");
        // para o fundo, descer, subir, para a frente
        let acoes = [AcaoQuadro::Descer(true), AcaoQuadro::Descer(false), AcaoQuadro::Subir(false), AcaoQuadro::Subir(true)];
        for (i, a) in acoes.into_iter().enumerate() {
            let c = opcao(r, casa(i, y), a, false, hits);
            let (sentido, barra) = (if i < 2 { 1.0 } else { -1.0 }, i == 0 || i == 3);
            let em = |dx: f32, dy: f32| (10.0 + dx, 10.0 + dy * sentido);
            risco(r, c, pal.texto, false, &[em(0.0, -6.0), em(0.0, 3.0)]);
            risco(r, c, pal.texto, false, &[em(-4.0, -1.0), em(0.0, 3.0), em(4.0, -1.0)]);
            if barra {
                risco(r, c, pal.texto, false, &[em(-6.0, 6.5), em(6.0, 6.5)]);
            }
        }
        y += 34.0 * s;
        titulo(r, &mut y, "Ações");
        let quadrado = |x: f32, y: f32, l: f32| [(x, y), (x + l, y), (x + l, y + l), (x, y + l)];
        let c = opcao(r, casa(0, y), AcaoQuadro::Duplicar, false, hits);
        risco(r, c, pal.texto, true, &quadrado(3.0, 3.0, 10.0));
        risco(r, c, pal.texto, true, &quadrado(7.0, 7.0, 10.0));
        let mut i = 1;
        if quadro.pode_agrupar() {
            let c = opcao(r, casa(i, y), AcaoQuadro::Agrupar, false, hits);
            // dois quadrados dentro de uma moldura
            risco(r, c, pal.texto, true, &quadrado(2.0, 2.0, 16.0));
            risco(r, c, pal.texto, true, &quadrado(5.0, 5.0, 5.0));
            risco(r, c, pal.texto, true, &quadrado(10.0, 10.0, 5.0));
            i += 1;
        }
        if quadro.formas.iter().any(|f| f.grupo.is_some() && quadro.sel.contains(&f.id)) {
            let c = opcao(r, casa(i, y), AcaoQuadro::Desagrupar, false, hits);
            // os dois soltos
            risco(r, c, pal.texto, true, &quadrado(3.0, 3.0, 6.0));
            risco(r, c, pal.texto, true, &quadrado(11.0, 11.0, 6.0));
        }
        if alinha {
            y += 34.0 * s;
            titulo(r, &mut y, "Alinhar");
            // seis botões na largura de cinco
            for modo in 0..6u8 {
                let b = Rect::new(x + f32::from(modo) * 28.0 * s, y, 24.0 * s, lado);
                let c = opcao(r, b, AcaoQuadro::Alinhar(modo), false, hits);
                // a guia e duas barras encostadas nela; do 3 em diante, deitado
                let em = |a: f32, b: f32| if modo < 3 { (a, b) } else { (b, a) };
                let p = f32::from(modo % 3);
                let guia = 4.0 + 6.0 * p;
                risco(r, c, pal.texto, false, &[em(guia, 3.0), em(guia, 17.0)]);
                for (altura, largo) in [(7.0, 10.0), (13.0, 6.0)] {
                    let de = guia - largo * p / 2.0;
                    risco(r, c, pal.destaque, false, &[em(de, altura), em(de + largo, altura)]);
                }
            }
        }
    }
    hits.push((q, AcaoQuadro::Painel));
}

/// Zoom e desfazer/refazer, embaixo à esquerda.
fn rodape(r: &mut Renderer, pal: &Pal, area: Rect, v: &VistaQuadro, hits: &mut Vec<(Rect, AcaoQuadro)>) {
    let s = r.scale;
    let (lado, y) = (34.0 * s, area.y + area.h - 46.0 * s);
    let zoom = Rect::new(area.x + 12.0 * s, y, 2.0 * lado + 56.0 * s, lado);
    ilha(r, pal, zoom);
    let meio = |b: Rect| (b.x + b.w / 2.0, b.y + b.h / 2.0);
    let menos = Rect::new(zoom.x, y, lado, lado);
    let valor = Rect::new(menos.x + lado, y, 56.0 * s, lado);
    let mais = Rect::new(valor.x + valor.w, y, lado, lado);
    botao(r, pal, menos, AcaoQuadro::ZoomMenos, false, v, hits);
    risco(r, meio(menos), pal.texto, false, &[(5.0, 10.0), (15.0, 10.0)]);
    botao(r, pal, valor, AcaoQuadro::ZoomZero, false, v, hits);
    r.text(&format!("{:.0}%", v.camera.zoom * 100.0), valor, 12.0 * s, pal.texto, Align::Center, false);
    botao(r, pal, mais, AcaoQuadro::ZoomMais, false, v, hits);
    risco(r, meio(mais), pal.texto, false, &[(5.0, 10.0), (15.0, 10.0)]);
    risco(r, meio(mais), pal.texto, false, &[(10.0, 5.0), (10.0, 15.0)]);

    let hist = Rect::new(zoom.x + zoom.w + 10.0 * s, y, 2.0 * lado, lado);
    ilha(r, pal, hist);
    for (i, a) in [AcaoQuadro::Desfazer, AcaoQuadro::Refazer].into_iter().enumerate() {
        let b = Rect::new(hist.x + i as f32 * lado, y, lado, lado);
        botao(r, pal, b, a, false, v, hits);
        // seta curva; a de refazer é a de desfazer no espelho
        let lado_x = |x: f32| if i == 0 { x } else { 20.0 - x };
        let mut curva = vec![(lado_x(4.0), 8.0)];
        curva.extend(arco((12.0, 12.5), 4.5, 4.5, 270.0, 450.0).into_iter().map(|(x, y)| (lado_x(x), y)));
        curva.push((lado_x(8.0), 17.0));
        risco(r, meio(b), pal.texto, false, &curva);
        risco(r, meio(b), pal.texto, false, &[(lado_x(7.5), 4.5), (lado_x(4.0), 8.0), (lado_x(7.5), 11.5)]);
    }
    hits.push((zoom, AcaoQuadro::Painel));
    hits.push((hist, AcaoQuadro::Painel));

    let png = Rect::new(hist.x + hist.w + 10.0 * s, y, lado, lado);
    ilha(r, pal, png);
    botao(r, pal, png, AcaoQuadro::Exportar, false, v, hits);
    risco(r, meio(png), pal.texto, false, &[(10.0, 3.0), (10.0, 12.0)]);
    risco(r, meio(png), pal.texto, false, &[(6.0, 8.5), (10.0, 12.5), (14.0, 8.5)]);
    risco(r, meio(png), pal.texto, false, &[(4.0, 13.0), (4.0, 17.0), (16.0, 17.0), (16.0, 13.0)]);
    hits.push((png, AcaoQuadro::Painel));
}

// ---------- exportar ----------

const MARGEM: f32 = 24.0;
const ESCALA_PNG: f32 = 2.0;
const LADO_PNG: f32 = 8192.0;
/// 4 bytes por pixel: uns 128 MB de bitmap.
const PIXELS_PNG: f32 = 32_000_000.0;

/// `(largura, altura, escala)` do PNG de uma caixa do mundo com `folga` em volta.
fn medida_png((a, b): Caixa, folga: f32) -> Option<(i32, i32, f32)> {
    let (w, h) = (b.0 - a.0 + 2.0 * folga, b.1 - a.1 + 2.0 * folga);
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return None;
    }
    let k = ESCALA_PNG.min(LADO_PNG / w.max(h)).min((PIXELS_PNG / w / h).sqrt());
    Some((((w * k) as i32).max(1), ((h * k) as i32).max(1), k))
}

/// Salva `formas` num PNG de fundo branco. Grava num `.tmp` ao lado e renomeia: uma falha não
/// estraga o arquivo que já existia.
// shortcut: texto que transborda a forma além da margem sai cortado
pub fn exportar(lista: Vec<Forma>, pasta: PathBuf, destino: &Path) -> Result<(), String> {
    let folga = MARGEM + lista.iter().map(|f| f.espessura).fold(0.0, f32::max).min(100.0);
    let mut q = Quadro::novo(lista);
    q.sel = q.formas.iter().map(|f| f.id).collect();
    let cx = q.limites_sel().ok_or("Não há nada para exportar.")?;
    let (w, h, k) = medida_png(cx, folga).ok_or("O desenho tem coordenadas inválidas.")?;
    fn erro(e: impl std::fmt::Display) -> String {
        format!("Não consegui gravar o PNG ({e}).")
    }
    let mut r = Renderer::new(w, h, k, "Segoe UI Variable Text").map_err(erro)?;
    let area = Rect::new(0.0, 0.0, w as f32, h as f32);
    let camera = Camera { origem: (cx.0 .0 - folga, cx.0 .1 - folga), zoom: 1.0 };
    let mut v = VistaQuadro { camera, pasta, ..Default::default() };
    let mut tmp = destino.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let pal = &Pal::papel();
    r.begin();
    r.round_rect(area, 0.0, pal.fundo);
    formas(&mut r, pal, area, &q, &mut v);
    let gravado = r
        .save_png(&tmp.to_string_lossy())
        .map_err(erro)
        .and_then(|()| std::fs::rename(&tmp, destino).map_err(erro));
    if gravado.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    gravado
}

// ---------- imagem de teste ----------

/// Um fluxograma, com uma forma selecionada.
fn dados_falsos() -> Quadro {
    let forma = |figura, a: Ponto, b: Ponto, texto: &str, fundo| Forma { figura, pontos: vec![a, b], texto: texto.into(), fundo, ..Default::default() };
    let mut q = Quadro::novo(Vec::new());
    let mut por = |f: Forma| q.criar(&f);
    por(forma(Figura::Texto, (250.0, 105.0), (500.0, 135.0), "Fluxo de um pedido", None));
    por(forma(Figura::Retangulo, (250.0, 180.0), (430.0, 270.0), "Receber o pedido", Some(0xA5D8FF)));
    por(forma(Figura::Losango, (545.0, 160.0), (765.0, 290.0), "Tem em estoque?", Some(0xFFEC99)));
    por(forma(Figura::Elipse, (565.0, 395.0), (745.0, 485.0), "Enviar 📦", Some(0xB2F2BB)));
    let avisar = por(Forma { angulo: -0.14, ..forma(Figura::Retangulo, (270.0, 400.0), (440.0, 480.0), "Avisar o cliente", Some(0xFFC9C9)) });
    let setas = [
        por(forma(Figura::Seta, (400.0, 225.0), (600.0, 225.0), "", None)),
        por(forma(Figura::Seta, (655.0, 260.0), (655.0, 430.0), "", None)),
        por(forma(Figura::Seta, (600.0, 260.0), (400.0, 420.0), "", None)),
    ];
    por(forma(Figura::Texto, (660.0, 325.0), (710.0, 355.0), "sim", None));
    por(forma(Figura::Texto, (455.0, 305.0), (505.0, 335.0), "não", None));
    por(Forma { angulo: 0.1, ..forma(Figura::Nota, (590.0, 530.0), (760.0, 640.0), "Conferir o frete antes de enviar!", None) });
    por(Forma {
        traco: Traco::Tracejado,
        cor: 0x1971C2,
        ..forma(Figura::Linha, (655.0, 487.0), (672.0, 528.0), "", None)
    });
    por(Forma {
        figura: Figura::Caneta,
        cor: 0xE03131,
        pontos: (0..=40).map(|i| (258.0 + i as f32 * 5.6, 144.0 + (i as f32 * 0.33).sin() * 3.0)).collect(),
        ..Default::default()
    });
    for id in setas {
        q.ligar(id);
    }
    q.sel = vec![avisar];
    q
}

/// Parte do `--snapshot`: `91-desenho.png`, no tamanho que a tela terá ao lado da barra lateral.
pub fn snapshot(dir: &str) -> Result<(), String> {
    use super::desenho::{ALTURA, LARGURA, LATERAL};
    let _ = std::fs::create_dir_all(dir);
    let s = 1.25;
    let (w, h) = ((LARGURA - LATERAL) * s, ALTURA * s);
    let mut r = Renderer::new(w as i32, h as i32, s, "Segoe UI Variable Text").map_err(|e| format!("{e:?}"))?;
    let q = dados_falsos();
    // 91b e 91c: num tema com outra fonte e num claro
    for (nome, tema) in [("91-desenho", "Padrão"), ("91b-desenho-retro", "Retrô"), ("91c-desenho-claro", "Claro")] {
        let pal = Pal::de_fabrica(tema);
        r.set_font(&pal.fonte);
        let mut v = VistaQuadro { hover: Some(AcaoQuadro::Ferramenta(Ferramenta::Losango)), ..Default::default() };
        // cada quadro termina no save_png; o primeiro aquece as fontes
        for _ in 0..2 {
            r.begin();
            desenhar(&mut r, &pal, Rect::new(0.0, 0.0, w, h), &q, &mut v);
            r.save_png(&format!("{dir}/{nome}.png")).map_err(|e| format!("{e:?}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paginas::desenho::{ALTURA, LARGURA_MIN, LATERAL};

    #[test]
    fn limites_do_png() {
        // escala 2, com a folga
        assert_eq!(medida_png(((0.0, 0.0), (100.0, 50.0)), 25.0), Some((300, 200, 2.0)));
        // lado e área têm teto
        let (w, h, k) = medida_png(((0.0, 0.0), (100_000.0, 10.0)), 25.0).unwrap();
        assert!(w <= LADO_PNG as i32 && h >= 1 && k < 0.1, "{w}x{h} {k}");
        let (w, h, _) = medida_png(((0.0, 0.0), (8000.0, 8000.0)), 25.0).unwrap();
        assert!((w as f32) * (h as f32) <= PIXELS_PNG, "{w}x{h}");
        assert_eq!(medida_png(((0.0, 0.0), (f32::INFINITY, 1.0)), 25.0), None);
        assert_eq!(medida_png(((f32::NAN, 0.0), (1.0, 1.0)), 25.0), None);
        assert!(exportar(Vec::new(), PathBuf::new(), Path::new("nada.png")).is_err());
    }

    #[test]
    fn conversoes_hits_e_alcas() {
        // a fábrica WIC precisa de COM na thread do teste
        crate::paginas::com();
        let s = 1.5;
        let mut r = Renderer::new(1290, 1080, s, "Segoe UI").unwrap();
        let area = Rect::new(360.0, 0.0, 1290.0, 1080.0);
        let camera = Camera { origem: (10.0, -5.0), zoom: 2.0 };
        let p = para_mundo(camera, area, s, para_tela(camera, area, s, (3.0, 7.0)));
        assert!((p.0 - 3.0).abs() < 1e-3 && (p.1 - 7.0).abs() < 1e-3, "{p:?}");
        assert_eq!(para_tela(camera, area, s, camera.origem), (area.x, area.y));

        let mut q = dados_falsos();
        let mut v = VistaQuadro::default();
        r.begin();
        let hits = desenhar(&mut r, &Pal::papel(), area, &q, &mut v);
        let em = |p: Ponto| hits.iter().find(|(rc, _)| rc.contains(p.0, p.1)).map(|h| h.1);
        for (f, ..) in FERRAMENTAS {
            let (rc, _) = hits.iter().find(|h| h.1 == AcaoQuadro::Ferramenta(f)).unwrap();
            assert_eq!(em((rc.x + rc.w / 2.0, rc.y + rc.h / 2.0)), Some(AcaoQuadro::Ferramenta(f)));
            assert!(rc.x >= area.x && rc.x + rc.w <= area.x + area.w);
        }
        assert_eq!(em((area.x + area.w - 5.0, area.y + area.h - 5.0)), Some(AcaoQuadro::Quadro));
        let a = alcas(area, s, v.camera, &q);
        assert_eq!(a.len(), 9);
        assert!(a.iter().all(|h| hits.contains(h)));
        // com imagem na seleção: só os cantos
        let i = q.criar(&Forma { figura: Figura::Imagem, pontos: vec![(0.0, 0.0), (10.0, 10.0)], ..Default::default() });
        q.sel = vec![i];
        let cantos_: Vec<AcaoQuadro> = alcas(area, s, v.camera, &q).iter().map(|h| h.1).collect();
        assert_eq!(cantos_, [0, 2, 4, 6].map(AcaoQuadro::Alca).into_iter().chain([AcaoQuadro::Girar]).collect::<Vec<_>>());
        q.apagar_sel();
        // seta sozinha: só as pontas
        q.sel = vec![q.formas.iter().find(|f| f.figura == Figura::Seta).unwrap().id];
        let pontas: Vec<AcaoQuadro> = alcas(area, s, v.camera, &q).iter().map(|h| h.1).collect();
        assert_eq!(pontas, [AcaoQuadro::Ponta(0), AcaoQuadro::Ponta(1)]);
        // textos em cache: um por forma com texto, e some com a forma
        assert_eq!(v.textos.len(), q.formas.iter().filter(|f| !f.texto.is_empty()).count());
        let mut vazio = Quadro::novo(Vec::new());
        vazio.sel.clear();
        desenhar(&mut r, &Pal::papel(), area, &vazio, &mut v);
        assert!(v.textos.is_empty() && r.end_pixels().is_some());
        assert!(alcas(area, s, v.camera, &vazio).is_empty());
    }

    #[test]
    fn alcas_giram_com_a_forma_sozinha() {
        let mut q = Quadro::novo(Vec::new());
        let f = Forma { pontos: vec![(0.0, 0.0), (100.0, 20.0)], angulo: std::f32::consts::FRAC_PI_2, ..Default::default() };
        q.sel = vec![q.criar(&f)];
        let area = Rect::new(0.0, 0.0, 500.0, 500.0);
        let a = alcas(area, 1.0, Camera::default(), &q);
        let meio = |acao| {
            let r = a.iter().find(|h| h.1 == acao).unwrap().0;
            (r.x + r.w / 2.0, r.y + r.h / 2.0)
        };
        let perto = |p: Ponto, x: f32, y: f32| assert!((p.0 - x).abs() < 0.01 && (p.1 - y).abs() < 0.01, "{p:?}");
        assert_eq!(a.len(), 9);
        // de pé em torno de (50, 10): o topo vai para a direita, e o giro além dele
        perto(meio(AcaoQuadro::Alca(1)), 60.0 + FOLGA_SEL, 10.0);
        perto(meio(AcaoQuadro::Girar), 60.0 + FOLGA_SEL + GIRO, 10.0);
        perto(meio(AcaoQuadro::Alca(4)), 40.0 - FOLGA_SEL, 60.0 + FOLGA_SEL);
    }

    #[test]
    fn texto_de_forma_girada_cai_na_caixa_girada() {
        crate::paginas::com();
        let mut r = Renderer::new(300, 300, 1.0, "Segoe UI").unwrap();
        let area = Rect::new(0.0, 0.0, 300.0, 300.0);
        // deitada 200x40 em volta de (150, 120); girada 90 graus fica de pé em x 130..170
        let f = Forma { pontos: vec![(50.0, 100.0), (250.0, 140.0)], texto: "WWWWWWWW".into(), angulo: std::f32::consts::FRAC_PI_2, ..Default::default() };
        let q = Quadro::novo(vec![f]);
        let mut v = VistaQuadro::default();
        let pal = &Pal::papel();
        let mut escuros = |x: std::ops::Range<usize>, y: std::ops::Range<usize>| {
            let mut n = 0;
            for _ in 0..2 {
                r.begin();
                r.round_rect(area, 0.0, pal.fundo);
                formas(&mut r, pal, area, &q, &mut v);
                let px = r.end_pixels().unwrap();
                n = y.clone().flat_map(|j| x.clone().map(move |i| (i, j))).filter(|&(i, j)| px[(j * 300 + i) * 4] < 100).count();
            }
            n
        };
        // dentro da caixa de pé, longe do contorno: tem letra; onde a deitada estaria, não
        assert!(escuros(134..166, 70..170) > 30);
        assert_eq!(escuros(50..120, 110..130), 0);
    }

    #[test]
    fn botoes_da_selecao_aparecem_e_cabem_na_janela() {
        crate::paginas::com();
        let mut r = Renderer::new(1100, 720, 1.0, "Segoe UI").unwrap();
        // 40 px de barra de título e bordas
        let area = Rect::new(LATERAL, 0.0, 1100.0 - LATERAL, ALTURA - 40.0);
        let mut q = dados_falsos();
        let mut v = VistaQuadro::default();
        let mut hits = |q: &Quadro| {
            r.begin();
            let h = desenhar(&mut r, &Pal::papel(), area, q, &mut v);
            assert!(r.end_pixels().is_some());
            h
        };
        let tem = |h: &[(Rect, AcaoQuadro)], a| h.iter().any(|x| x.1 == a);
        // uma forma: só duplicar
        let h = hits(&q);
        assert!(tem(&h, AcaoQuadro::Duplicar) && !tem(&h, AcaoQuadro::Agrupar) && !tem(&h, AcaoQuadro::Alinhar(0)));
        q.sel = vec![q.formas[1].id, q.formas[2].id];
        let h = hits(&q);
        assert!(tem(&h, AcaoQuadro::Agrupar) && !tem(&h, AcaoQuadro::Desagrupar));
        let topo = h.iter().find(|x| x.1 == AcaoQuadro::ZoomMenos).unwrap().0.y;
        let (b, _) = h.iter().find(|x| x.1 == AcaoQuadro::Alinhar(5)).unwrap();
        let painel = h.iter().filter(|x| x.1 == AcaoQuadro::Painel).map(|x| x.0).find(|p| p.contains(b.x, b.y)).unwrap();
        assert!(painel.y + painel.h <= topo && b.x + b.w <= painel.x + painel.w, "{painel:?} {topo}");
        // um grupo sozinho: desagrupar, sem alinhar
        q.agrupar();
        let h = hits(&q);
        assert!(tem(&h, AcaoQuadro::Desagrupar) && !tem(&h, AcaoQuadro::Agrupar) && !tem(&h, AcaoQuadro::Alinhar(0)));
    }

    #[test]
    fn janela_no_minimo_nao_corta_a_barra_nem_esconde_o_rodape() {
        crate::paginas::com();
        let mut r = Renderer::new(1100, 720, 1.0, "Segoe UI").unwrap();
        // 16 px de moldura da janela
        let area = Rect::new(LATERAL, 0.0, LARGURA_MIN - 16.0 - LATERAL, 400.0);
        let mut v = VistaQuadro { ferramenta: Ferramenta::Retangulo, ..Default::default() };
        r.begin();
        let hits = desenhar(&mut r, &Pal::papel(), area, &Quadro::novo(Vec::new()), &mut v);
        for (rc, a) in &hits {
            if matches!(a, AcaoQuadro::Travar | AcaoQuadro::Ferramenta(_) | AcaoQuadro::Imagem) {
                assert!(rc.x >= area.x && rc.x + rc.w <= area.x + area.w, "{a:?}");
            }
            if matches!(a, AcaoQuadro::ZoomMenos | AcaoQuadro::ZoomZero | AcaoQuadro::ZoomMais | AcaoQuadro::Desfazer | AcaoQuadro::Refazer | AcaoQuadro::Exportar) {
                let (x, y) = (rc.x + rc.w / 2.0, rc.y + rc.h / 2.0);
                assert_eq!(hits.iter().find(|h| h.0.contains(x, y)).map(|h| h.1), Some(*a));
            }
        }
        assert!(r.end_pixels().is_some());
    }
}
