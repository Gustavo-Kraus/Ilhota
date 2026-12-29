//! Desenho puro da galeria de papéis (nada daqui mexe no sistema) e as imagens de teste 95–98.

use super::catalogo::Item;
use super::guarda::SituacaoMotor;
use super::steam::DaSteam;
use super::modelo::{Acao, Ajuste, Alinhamento, Estado, Papel, Tipo, TipoProp, Valor};
use crate::render::{with_alpha, Align, Color, Rect, Renderer};
use crate::tarefas::base::{cor, Id, Rolagem, Ui};

pub const TITULO_H: f32 = 48.0;
const RODAPE_H: f32 = 56.0;
const LADO_W: f32 = 340.0;

// botões (`Id::Botao`)
pub const ADICIONAR: u16 = 1;
pub const APLICAR: u16 = 2;
pub const RESTAURAR: u16 = 3;
pub const REMOVER: u16 = 4;
pub const CONFIG: u16 = 5;
pub const VOLTAR: u16 = 6;
pub const MONITOR: u16 = 7;
pub const PAUSAR: u16 = 8;
pub const MUDO: u16 = 9;
pub const LIGAR: u16 = 10;
pub const TENTAR: u16 = 11;
pub const STEAM: u16 = 12;
pub const CANCELAR: u16 = 13;
/// Botão da linha `n` das listas (Wallpaper Engine ou catálogo, nunca as duas na tela).
pub const DA_LISTA: u16 = 1000;

// Partes de um controle: `Id::Item(linha * 32 + parte)`; `Id::Coluna(linha)` é a linha (foco do teclado).
pub const TRILHO: u16 = 0;
pub const ANTERIOR: u16 = 1;
pub const PROXIMO: u16 = 2;
pub const AMOSTRA: u16 = 8;

pub struct Cartao {
    pub papel: Papel,
    /// O arquivo sumiu ou foi movido.
    pub falta: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Previa {
    Carregando,
    Viva,
    Falhou,
}

/// Tudo o que a janela mostra.
pub struct Vista {
    pub aba: usize,
    pub config: bool,
    pub papeis: Vec<Cartao>,
    pub estado: Estado,
    pub situacao: SituacaoMotor,
    /// `None` = todos.
    pub monitor: Option<usize>,
    /// Id do papel escolhido.
    pub sel: String,
    pub busca: String,
    pub buscando: bool,
    pub foco: Option<Id>,
    /// Rolar até o foco no próximo desenho.
    pub seguir: bool,
    pub grade: Rolagem,
    pub lado: Rolagem,
    /// `None` = ainda carregando.
    pub catalogo: Option<Result<Vec<Item>, String>>,
    /// Id e porcentagem do download em andamento.
    pub baixando: Option<(String, u64)>,
    /// O que há na oficina do Wallpaper Engine (vazio = sem botão).
    pub steam: Vec<DaSteam>,
    pub na_steam: bool,
    pub aviso: Option<String>,
    pub previa: Previa,
    /// Preenchido pelo desenho: onde vai a janela da prévia.
    pub area_previa: Rect,
    /// Preenchido pelo desenho: colunas da grade (para as setas).
    pub colunas: usize,
}

impl Default for Vista {
    fn default() -> Self {
        Vista {
            aba: 0,
            config: false,
            papeis: Vec::new(),
            estado: Estado::default(),
            situacao: SituacaoMotor::Desligado,
            monitor: None,
            sel: String::new(),
            busca: String::new(),
            buscando: false,
            foco: None,
            seguir: false,
            grade: Rolagem::default(),
            lado: Rolagem::default(),
            catalogo: None,
            baixando: None,
            steam: Vec::new(),
            na_steam: false,
            aviso: None,
            previa: Previa::Carregando,
            area_previa: Rect::default(),
            colunas: 1,
        }
    }
}

impl Vista {
    /// Os que passam pela busca (índices de `papeis`).
    pub fn visiveis(&self) -> Vec<usize> {
        (0..self.papeis.len()).filter(|&i| super::acervo::casa(&self.papeis[i].papel, &self.busca)).collect()
    }

    /// A grade dos instalados está na tela (é onde valem busca, setas, Enter e Delete).
    pub fn na_grade(&self) -> bool {
        self.aba == 0 && !self.config && !self.na_steam
    }

    pub fn tem(&self, id: &str) -> bool {
        self.papeis.iter().any(|c| c.papel.id == id)
    }

    pub fn atual(&self) -> Option<&Cartao> {
        self.papeis.iter().find(|c| c.papel.id == self.sel)
    }

    fn em_uso(&self, id: &str) -> bool {
        self.estado.ligado && self.estado.monitores.values().any(|p| p == id)
    }
}

/// Chave do renderizador para a miniatura de um papel.
pub fn chave(id: &str) -> String {
    format!("papel:{id}")
}

// ---------- controles ----------

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ctl {
    Velocidade,
    Volume,
    Alinhamento,
    Zoom,
    PosX,
    PosY,
    Inverter,
    Brilho,
    Contraste,
    Saturacao,
    Matiz,
    Movimento,
    Prop(usize),
    Regra(usize),
    Fps,
    Escala,
    Suavizar,
    VolumeGeral,
    Mudo,
    ComAIlha,
    Reabrir,
    Prioridade,
}

pub enum Forma {
    Barra { v: f32, min: f32, max: f32, passo: f32, texto: String },
    Chave(bool),
    Escolha { opcoes: Vec<String>, i: usize },
    Cor { v: [f32; 3], cores: Vec<[f32; 3]> },
}

pub struct Linha {
    pub ctl: Ctl,
    pub nome: String,
    pub forma: Forma,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Novo {
    Num(f32),
    Indice(usize),
    Chave(bool),
    Cor([f32; 3]),
}

const CORES: [[f32; 3]; 8] = [[1.0, 1.0, 1.0], [1.0, 0.35, 0.3], [1.0, 0.65, 0.15], [0.95, 0.9, 0.3], [0.2, 0.9, 0.45], [0.2, 0.75, 0.95], [0.3, 0.4, 0.95], [0.75, 0.35, 0.9]];
const ACOES: [Acao; 4] = [Acao::Continuar, Acao::Silenciar, Acao::Pausar, Acao::Parar];
const REGRAS: [&str; 6] = ["Outro programa em uso", "Programa maximizado", "Programa em tela cheia", "Outro programa com som", "Tela desligada ou bloqueada", "Notebook na bateria"];
const FPS: [u32; 4] = [15, 30, 60, 120];
const ESCALAS: [f32; 4] = [0.5, 0.75, 0.9, 1.0];
const ALINHAMENTOS: [&str; 5] = ["Cobrir", "Ajustar", "Esticar", "Centralizar", "Livre"];

fn barra(ctl: Ctl, nome: &str, v: f32, min: f32, max: f32, passo: f32, texto: String) -> Linha {
    Linha { ctl, nome: nome.into(), forma: Forma::Barra { v, min, max, passo, texto } }
}

fn porcento(ctl: Ctl, nome: &str, v: f32, max: f32) -> Linha {
    barra(ctl, nome, v, 0.0, max, 0.05, format!("{:.0}%", v * 100.0))
}

fn chave_de(ctl: Ctl, nome: &str, v: bool) -> Linha {
    Linha { ctl, nome: nome.into(), forma: Forma::Chave(v) }
}

fn escolha(ctl: Ctl, nome: &str, opcoes: &[&str], i: usize) -> Linha {
    Linha { ctl, nome: nome.into(), forma: Forma::Escolha { opcoes: opcoes.iter().map(|s| s.to_string()).collect(), i } }
}

fn indice_alinhamento(a: &Alinhamento) -> usize {
    match a {
        Alinhamento::Cobrir => 0,
        Alinhamento::Ajustar => 1,
        Alinhamento::Esticar => 2,
        Alinhamento::Centralizar => 3,
        Alinhamento::Livre { .. } => 4,
    }
}

/// Os ajustes de um papel: só o que o motor faz com o tipo dele.
pub fn linhas_do_papel(p: &Papel, a: &Ajuste) -> Vec<Linha> {
    let mut v = Vec::new();
    for (i, prop) in p.propriedades.iter().enumerate() {
        let valor = a.valores.get(&prop.id).filter(|x| std::mem::discriminant(*x) == std::mem::discriminant(&prop.padrao)).unwrap_or(&prop.padrao);
        v.push(match (&prop.tipo, *valor) {
            (TipoProp::Chave, Valor::Chave(b)) => chave_de(Ctl::Prop(i), &prop.nome, b),
            (TipoProp::Cor, Valor::Cor(c)) => {
                let Valor::Cor(padrao) = prop.padrao else { continue };
                let mut cores = vec![padrao];
                cores.extend(CORES);
                Linha { ctl: Ctl::Prop(i), nome: prop.nome.clone(), forma: Forma::Cor { v: c, cores } }
            }
            (TipoProp::Deslizante { min, max, passo }, Valor::Numero(n)) if max > min => {
                // posição na barra em %, que diz mais que o número cru
                let texto = format!("{:.0}%", (n - min) / (max - min) * 100.0);
                barra(Ctl::Prop(i), &prop.nome, n, *min, *max, passo.max((max - min) / 100.0), texto)
            }
            (TipoProp::Opcoes(o), Valor::Opcao(n)) => Linha { ctl: Ctl::Prop(i), nome: prop.nome.clone(), forma: Forma::Escolha { opcoes: o.clone(), i: n as usize } },
            _ => continue,
        });
    }
    if p.tipo != Tipo::Imagem || a.movimento {
        v.push(barra(Ctl::Velocidade, "Velocidade", a.velocidade, 0.1, 3.0, 0.1, format!("{:.1}×", a.velocidade).replace('.', ",")));
    }
    if p.tipo == Tipo::Imagem {
        v.push(chave_de(Ctl::Movimento, "Movimento leve", a.movimento));
    }
    if p.tipo == Tipo::Video {
        v.push(porcento(Ctl::Volume, "Volume", a.volume, 1.0));
    }
    if p.tipo != Tipo::Efeito {
        v.push(escolha(Ctl::Alinhamento, "Alinhamento", &ALINHAMENTOS, indice_alinhamento(&a.alinhamento)));
        if let Alinhamento::Livre { zoom, x, y } = a.alinhamento {
            v.push(barra(Ctl::Zoom, "Zoom", zoom, 0.2, 4.0, 0.05, format!("{:.0}%", zoom * 100.0)));
            v.push(barra(Ctl::PosX, "Posição horizontal", x, -1.0, 1.0, 0.02, format!("{:.0}%", x * 100.0)));
            v.push(barra(Ctl::PosY, "Posição vertical", y, -1.0, 1.0, 0.02, format!("{:.0}%", y * 100.0)));
        }
    }
    v.push(porcento(Ctl::Brilho, "Brilho", a.brilho, 2.0));
    v.push(porcento(Ctl::Contraste, "Contraste", a.contraste, 2.0));
    v.push(porcento(Ctl::Saturacao, "Saturação", a.saturacao, 2.0));
    v.push(barra(Ctl::Matiz, "Matiz", a.matiz, -180.0, 180.0, 5.0, format!("{:.0}°", a.matiz)));
    v.push(chave_de(Ctl::Inverter, "Espelhar", a.inverter));
    v
}

/// Primeiro as seis regras, depois o geral.
pub fn linhas_gerais(e: &Estado) -> Vec<Linha> {
    let r = &e.regras;
    let mut v: Vec<Linha> = [r.foco, r.maximizado, r.tela_cheia, r.audio, r.tela_apagada, r.bateria]
        .into_iter()
        .enumerate()
        .map(|(i, a)| escolha(Ctl::Regra(i), REGRAS[i], &["Continuar", "Sem som", "Pausar", "Parar"], ACOES.iter().position(|x| *x == a).unwrap_or(0)))
        .collect();
    let g = &e.geral;
    let perto = |lista: &[f32], x: f32| (0..lista.len()).min_by(|&a, &b| (lista[a] - x).abs().total_cmp(&(lista[b] - x).abs())).unwrap_or(0);
    let fps: Vec<String> = FPS.iter().map(|f| f.to_string()).collect();
    v.push(Linha { ctl: Ctl::Fps, nome: "Quadros por segundo".into(), forma: Forma::Escolha { i: perto(&FPS.map(|f| f as f32), g.fps as f32), opcoes: fps } });
    v.push(escolha(Ctl::Escala, "Resolução dos efeitos", &["50%", "75%", "90%", "100%"], perto(&ESCALAS, g.escala)));
    v.push(porcento(Ctl::VolumeGeral, "Volume geral", g.volume, 1.0));
    v.push(chave_de(Ctl::Mudo, "Sem som", g.mudo));
    v.push(chave_de(Ctl::Suavizar, "Suavizar a imagem", g.suavizar));
    v.push(chave_de(Ctl::ComAIlha, "Ligar junto com a Ilhota", g.com_a_ilha));
    v.push(chave_de(Ctl::Reabrir, "Reabrir se falhar", g.reabrir));
    v.push(chave_de(Ctl::Prioridade, "Dar preferência aos outros programas", g.prioridade_baixa));
    v
}

/// Os controles que estão na tela agora, na ordem dos `Id::Coluna`.
pub fn linhas(v: &Vista) -> Vec<Linha> {
    if v.config {
        return linhas_gerais(&v.estado);
    }
    match v.atual() {
        Some(c) if v.na_grade() => linhas_do_papel(&c.papel, &v.estado.ajustes.get(&c.papel.id).cloned().unwrap_or_default()),
        _ => Vec::new(),
    }
}

/// O valor um passo para o lado (setas, ‹ e ›, Espaço).
pub fn passo(l: &Linha, dir: i32) -> Novo {
    let gira = |i: usize, n: usize| (i as i32 + dir).rem_euclid(n.max(1) as i32) as usize;
    match &l.forma {
        Forma::Barra { v, min, max, passo, .. } => Novo::Num((v + passo * dir as f32).clamp(*min, *max)),
        Forma::Chave(b) => Novo::Chave(!b),
        Forma::Escolha { opcoes, i } => Novo::Indice(gira(*i, opcoes.len())),
        Forma::Cor { v, cores } => Novo::Cor(cores[cores.iter().position(|c| c == v).map_or(0, |i| gira(i, cores.len()))]),
    }
}

/// Grava o valor novo de um controle no estado.
pub fn mexer(e: &mut Estado, papel: Option<&Papel>, ctl: Ctl, novo: Novo) {
    let (num, liga, i) = match novo {
        Novo::Num(n) => (Some(n), None, None),
        Novo::Chave(b) => (None, Some(b), None),
        Novo::Indice(i) => (None, None, Some(i)),
        Novo::Cor(_) => (None, None, None),
    };
    let (g, r) = (&mut e.geral, &mut e.regras);
    match ctl {
        Ctl::Regra(n) => {
            let campo = [&mut r.foco, &mut r.maximizado, &mut r.tela_cheia, &mut r.audio, &mut r.tela_apagada, &mut r.bateria].into_iter().nth(n);
            if let (Some(c), Some(a)) = (campo, i.and_then(|i| ACOES.get(i))) {
                *c = *a;
            }
        }
        Ctl::Fps => g.fps = i.and_then(|i| FPS.get(i)).copied().unwrap_or(g.fps),
        Ctl::Escala => g.escala = i.and_then(|i| ESCALAS.get(i)).copied().unwrap_or(g.escala),
        Ctl::VolumeGeral => g.volume = num.unwrap_or(g.volume),
        Ctl::Mudo => g.mudo = liga.unwrap_or(g.mudo),
        Ctl::Suavizar => g.suavizar = liga.unwrap_or(g.suavizar),
        Ctl::ComAIlha => g.com_a_ilha = liga.unwrap_or(g.com_a_ilha),
        Ctl::Reabrir => g.reabrir = liga.unwrap_or(g.reabrir),
        Ctl::Prioridade => g.prioridade_baixa = liga.unwrap_or(g.prioridade_baixa),
        _ => {
            let Some(p) = papel else { return };
            let a = e.ajustes.entry(p.id.clone()).or_default();
            match ctl {
                Ctl::Velocidade => a.velocidade = num.unwrap_or(a.velocidade),
                Ctl::Volume => a.volume = num.unwrap_or(a.volume),
                Ctl::Brilho => a.brilho = num.unwrap_or(a.brilho),
                Ctl::Contraste => a.contraste = num.unwrap_or(a.contraste),
                Ctl::Saturacao => a.saturacao = num.unwrap_or(a.saturacao),
                Ctl::Matiz => a.matiz = num.unwrap_or(a.matiz),
                Ctl::Movimento => a.movimento = liga.unwrap_or(a.movimento),
                Ctl::Inverter => a.inverter = liga.unwrap_or(a.inverter),
                Ctl::Alinhamento => {
                    a.alinhamento = match i {
                        Some(1) => Alinhamento::Ajustar,
                        Some(2) => Alinhamento::Esticar,
                        Some(3) => Alinhamento::Centralizar,
                        Some(4) => Alinhamento::Livre { zoom: 1.0, x: 0.0, y: 0.0 },
                        _ => Alinhamento::Cobrir,
                    }
                }
                Ctl::Zoom | Ctl::PosX | Ctl::PosY => {
                    if let (Alinhamento::Livre { zoom, x, y }, Some(n)) = (&mut a.alinhamento, num) {
                        *match ctl {
                            Ctl::Zoom => zoom,
                            Ctl::PosX => x,
                            _ => y,
                        } = n;
                    }
                }
                Ctl::Prop(n) => {
                    let Some(prop) = p.propriedades.get(n) else { return };
                    let valor = match novo {
                        Novo::Num(n) => Valor::Numero(n),
                        Novo::Chave(b) => Valor::Chave(b),
                        Novo::Indice(i) => Valor::Opcao(i as u32),
                        Novo::Cor(c) => Valor::Cor(c),
                    };
                    a.valores.insert(prop.id.clone(), valor);
                }
                _ => {}
            }
        }
    }
}

// ---------- desenho ----------

fn anel(ui: &mut Ui, r: Rect) {
    let e = ui.px(2.0);
    let r = r.inflate(e);
    for p in [Rect::new(r.x, r.y, r.w, e), Rect::new(r.x, r.y + r.h - e, r.w, e), Rect::new(r.x, r.y, e, r.h), Rect::new(r.x + r.w - e, r.y, e, r.h)] {
        ui.r.round_rect(p, 0.0, cor::DESTAQUE);
    }
}

/// Botão com ícone e nome; `forte` é o principal (cor de destaque).
fn botao(ui: &mut Ui, rc: Rect, icone: Option<char>, texto: &str, id: Id, forte: bool) {
    let raio = ui.px(6.0);
    let fundo = match (forte, ui.sobre(id)) {
        (true, false) => cor::DESTAQUE,
        (true, true) => with_alpha(cor::DESTAQUE, 0.85),
        (false, false) => cor::CONTROLE,
        (false, true) => cor::HOVER_FORTE,
    };
    ui.r.round_rect(rc, raio, fundo);
    let c = if forte { cor::FUNDO } else { cor::TEXTO };
    match icone {
        Some(g) => {
            let (li, vao) = (ui.px(16.0), ui.px(8.0));
            let tw = ui.largura(texto, 13.0).ceil() + ui.px(4.0);
            let x = (rc.x + (rc.w - li - vao - tw) / 2.0).round();
            ui.icone(g, Rect::new(x, rc.y, li, rc.h), 13.0, c);
            ui.texto(texto, Rect::new(x + li + vao, rc.y, tw, rc.h), 13.0, c, Align::Left);
        }
        None => ui.texto(texto, rc, 13.0, c, Align::Center),
    }
    ui.hit(rc, id);
}

fn largura_botao(ui: &mut Ui, texto: &str) -> f32 {
    ui.largura(texto, 13.0).ceil() + ui.px(52.0)
}

/// Corta as áreas clicáveis registradas desde `desde` ao que está visível em `vis`.
fn cortar(ui: &mut Ui, desde: usize, vis: Rect) {
    for h in &mut ui.hits[desde..] {
        let (a, b) = (h.0.y.max(vis.y), (h.0.y + h.0.h).min(vis.y + vis.h));
        (h.0.y, h.0.h) = (a, (b - a).max(0.0));
    }
}

fn altura_linha(f: &Forma) -> f32 {
    match f {
        Forma::Barra { .. } => 46.0,
        Forma::Cor { .. } => 54.0,
        Forma::Chave(_) => 36.0,
        Forma::Escolha { .. } => 38.0,
    }
}

fn controle(ui: &mut Ui, rc: Rect, i: usize, l: &Linha) {
    let parte = |p: u16| Id::Item(i as u16 * 32 + p);
    ui.hit(rc, Id::Coluna(i));
    let (alto, meio) = (ui.px(20.0), rc.y + (rc.h - ui.px(20.0)) / 2.0);
    match &l.forma {
        Forma::Barra { v, min, max, texto, .. } => {
            ui.texto(&l.nome, Rect::new(rc.x, rc.y + ui.px(3.0), rc.w - ui.px(60.0), alto), 13.0, cor::TEXTO, Align::Left);
            ui.texto(texto, Rect::new(rc.x + rc.w - ui.px(60.0), rc.y + ui.px(3.0), ui.px(60.0), alto), 12.0, cor::TEXTO2, Align::Right);
            let raio = ui.px(7.0);
            let t = Rect::new(rc.x + raio, rc.y + ui.px(31.0), rc.w - 2.0 * raio, ui.px(4.0));
            ui.r.round_rect(t, t.h / 2.0, cor::MARCADO);
            let f = ((v - min) / (max - min).max(f32::EPSILON)).clamp(0.0, 1.0);
            ui.r.round_rect(Rect::new(t.x, t.y, t.w * f, t.h), t.h / 2.0, cor::DESTAQUE);
            ui.r.circle(t.x + t.w * f, t.y + t.h / 2.0, raio, cor::TEXTO);
            ui.r.circle(t.x + t.w * f, t.y + t.h / 2.0, raio * 0.5, cor::DESTAQUE);
            ui.hit(Rect::new(t.x, rc.y + ui.px(22.0), t.w, ui.px(22.0)), parte(TRILHO));
        }
        Forma::Chave(b) => {
            ui.texto(&l.nome, Rect::new(rc.x, meio, rc.w - ui.px(96.0), alto), 13.0, cor::TEXTO, Align::Left);
            ui.texto(if *b { "Sim" } else { "Não" }, Rect::new(rc.x + rc.w - ui.px(88.0), meio, ui.px(40.0), alto), 12.0, cor::TEXTO2, Align::Right);
            ui.alterna(rc.x + rc.w - ui.px(40.0), meio, *b, Id::Alterna(i as u16));
        }
        Forma::Escolha { opcoes, i: n } => {
            let w = ui.px(160.0);
            ui.texto(&l.nome, Rect::new(rc.x, meio, rc.w - w - ui.px(8.0), alto), 13.0, cor::TEXTO, Align::Left);
            let cx = Rect::new(rc.x + rc.w - w, rc.y + (rc.h - ui.px(28.0)) / 2.0, w, ui.px(28.0));
            ui.moldura(cx, 6.0, cor::CARTAO, cor::BORDA);
            let lado = ui.px(28.0);
            for (x, g, p) in [(cx.x, '\u{E76B}', ANTERIOR), (cx.x + cx.w - lado, '\u{E76C}', PROXIMO)] {
                let b = Rect::new(x, cx.y, lado, cx.h);
                if ui.sobre(parte(p)) {
                    let raio = ui.px(6.0);
                    ui.r.round_rect(b, raio, cor::HOVER_FORTE);
                }
                ui.icone(g, b, 9.0, cor::TEXTO2);
                ui.hit(b, parte(p));
            }
            ui.texto(opcoes.get(*n).map_or("", |s| s), Rect::new(cx.x + lado, cx.y, cx.w - 2.0 * lado, cx.h), 12.5, cor::TEXTO, Align::Center);
        }
        Forma::Cor { v, cores } => {
            ui.texto(&l.nome, Rect::new(rc.x, rc.y + ui.px(3.0), rc.w, alto), 13.0, cor::TEXTO, Align::Left);
            let (raio, cy) = (ui.px(10.0), rc.y + ui.px(37.0));
            // o anel da escolhida sobra para fora: folga para o corte do painel não comer
            let ini = rc.x + ui.px(3.0) + raio;
            let vao = ((rc.x + rc.w - raio - ini) / (cores.len().max(2) - 1) as f32).min(ui.px(32.0));
            for (n, c) in cores.iter().enumerate() {
                let cx = ini + vao * n as f32;
                if c == v {
                    ui.r.circle(cx, cy, raio + ui.px(3.0), cor::TEXTO);
                    ui.r.circle(cx, cy, raio + ui.px(1.0), cor::CARTAO);
                }
                let tom: Color = [c[0], c[1], c[2], 1.0];
                ui.r.circle(cx, cy, if ui.sobre(parte(AMOSTRA + n as u16)) { raio } else { raio - ui.px(1.0) }, tom);
                ui.hit(Rect::new(cx - raio, cy - raio, 2.0 * raio, 2.0 * raio), parte(AMOSTRA + n as u16));
            }
        }
    }
}

/// Miniatura (ou o lugar dela).
fn miniatura(ui: &mut Ui, rc: Rect, c: &Cartao) {
    let raio = ui.px(6.0);
    let k = chave(&c.papel.id);
    if !c.falta && ui.r.tem_bitmap(&k) {
        ui.r.draw_image_redonda(&k, rc, raio);
        return;
    }
    ui.r.round_rect(rc, raio, cor::CONTROLE);
    let (g, t) = match c.papel.tipo {
        _ if c.falta => ('\u{E7BA}', "Arquivo não encontrado"),
        Tipo::Video => ('\u{E714}', "Vídeo"),
        Tipo::Gif => ('\u{E8B9}', "GIF"),
        Tipo::Imagem => ('\u{EB9F}', "Imagem"),
        Tipo::Efeito => ('\u{E771}', "Efeito"),
    };
    let meio = rc.y + rc.h / 2.0;
    let tom = if c.falta { cor::CALOR } else { cor::TEXTO3 };
    ui.icone(g, Rect::new(rc.x, meio - ui.px(26.0), rc.w, ui.px(28.0)), 22.0, tom);
    ui.texto(t, Rect::new(rc.x, meio + ui.px(4.0), rc.w, ui.px(20.0)), 12.0, tom, Align::Center);
}

fn tipo_nome(t: Tipo) -> &'static str {
    match t {
        Tipo::Efeito => "Efeito animado",
        Tipo::Video => "Vídeo",
        Tipo::Imagem => "Imagem",
        Tipo::Gif => "GIF animado",
    }
}

fn etiqueta(ui: &mut Ui, rc: Rect, texto: &str, fundo: Color, tinta: Color) {
    let w = ui.largura(texto, 11.0).ceil() + ui.px(16.0);
    let e = Rect::new(rc.x + ui.px(8.0), rc.y + ui.px(8.0), w, ui.px(20.0));
    let raio = e.h / 2.0;
    ui.r.round_rect(e, raio, fundo);
    ui.forte(texto, e, 11.0, tinta, Align::Center);
}

fn grade(ui: &mut Ui, v: &mut Vista, area: Rect) {
    let lista = v.visiveis();
    if lista.is_empty() {
        let t = format!("Nada encontrado para “{}”.", v.busca);
        ui.texto(&t, Rect::new(area.x, area.y + ui.px(40.0), area.w, ui.px(24.0)), 14.0, cor::TEXTO2, Align::Center);
        return;
    }
    let (vao, borda) = (ui.px(12.0), ui.px(4.0));
    let util = area.w - 2.0 * borda - ui.px(8.0);
    let colunas = (((util + vao) / (ui.px(186.0) + vao)) as usize).max(1);
    let cw = ((util - vao * (colunas - 1) as f32) / colunas as f32).floor();
    let th = (cw * 9.0 / 16.0).round();
    let ch = th + ui.px(48.0);
    let linhas = lista.len().div_ceil(colunas);
    v.colunas = colunas;
    v.grade.medir(linhas as f32 * (ch + vao) - vao + 2.0 * borda, area, ch + vao);
    if v.seguir && matches!(v.foco, Some(Id::Linha(_))) {
        if let Some(n) = lista.iter().position(|&i| v.papeis[i].papel.id == v.sel) {
            v.grade.mostrar(n / colunas);
        }
    }
    ui.r.push_clip(area);
    let desde = ui.hits.len();
    for (n, &i) in lista.iter().enumerate() {
        let x = area.x + borda + (n % colunas) as f32 * (cw + vao);
        let y = (area.y + borda + (n / colunas) as f32 * (ch + vao) - v.grade.pos).round();
        if y > area.y + area.h || y + ch < area.y {
            continue;
        }
        let c = &v.papeis[i];
        let (rc, id) = (Rect::new(x, y, cw, ch), Id::Linha(i));
        let marcado = c.papel.id == v.sel;
        if marcado && matches!(v.foco, Some(Id::Linha(_))) {
            ui.moldura(rc.inflate(borda), 9.0, cor::DESTAQUE, cor::DESTAQUE);
            let um = ui.px(3.0);
            ui.moldura(rc.inflate(borda - um), 7.0, cor::CARTAO, cor::CARTAO);
        } else if marcado || ui.sobre(id) {
            ui.moldura(rc.inflate(borda), 9.0, if marcado { cor::CARTAO } else { cor::FUNDO }, if marcado { cor::DESTAQUE } else { cor::BORDA });
        }
        let t = Rect::new(x, y, cw, th);
        miniatura(ui, t, c);
        if v.estado.problemas.contains(&c.papel.id) {
            etiqueta(ui, t, "Com problema", cor::PERIGO, cor::SOBRE_PERIGO);
        } else if v.em_uso(&c.papel.id) {
            etiqueta(ui, t, "✓ Em uso", cor::DESTAQUE, cor::FUNDO);
        }
        let px = ui.px(6.0);
        ui.forte(&c.papel.titulo, Rect::new(x + px, y + th + ui.px(6.0), cw - 2.0 * px, ui.px(20.0)), 13.0, cor::TEXTO, Align::Left);
        ui.texto(tipo_nome(c.papel.tipo), Rect::new(x + px, y + th + ui.px(25.0), cw - 2.0 * px, ui.px(18.0)), 11.5, cor::TEXTO3, Align::Left);
        ui.hit(rc, id);
    }
    cortar(ui, desde, area);
    ui.r.pop_clip();
    ui.barra_rolagem(&v.grade, 0);
}

fn lado(ui: &mut Ui, v: &mut Vista, area: Rect) {
    ui.cartao(area);
    let pad = ui.px(16.0);
    let (x, w) = (area.x + pad, area.w - 2.0 * pad);
    let ctls = linhas(v);
    let Some(c) = v.papeis.iter().find(|c| c.papel.id == v.sel) else {
        ui.texto("Escolha um papel à esquerda.", area, 13.0, cor::TEXTO2, Align::Center);
        return;
    };
    ui.forte(&c.papel.titulo, Rect::new(x, area.y + ui.px(10.0), w, ui.px(24.0)), 17.0, cor::TEXTO, Align::Left);
    let autor = if c.papel.autor.is_empty() { "seu arquivo" } else { &c.papel.autor };
    let mut sub = format!("{} · {autor}", tipo_nome(c.papel.tipo));
    if !c.papel.licenca.is_empty() {
        sub = format!("{sub} · {}", c.papel.licenca);
    }
    ui.texto(&sub, Rect::new(x, area.y + ui.px(34.0), w, ui.px(18.0)), 12.0, cor::TEXTO2, Align::Left);

    let p = Rect::new(x, area.y + ui.px(60.0), w, (w * 9.0 / 16.0).round());
    miniatura(ui, p, c);
    v.area_previa = if c.falta { Rect::default() } else { p };
    if !c.falta && v.previa != Previa::Viva {
        let t = if v.previa == Previa::Falhou { "Prévia ao vivo indisponível" } else { "Carregando a prévia…" };
        let tw = ui.largura(t, 11.0).ceil() + ui.px(20.0);
        let e = Rect::new(p.x + ui.px(8.0), p.y + p.h - ui.px(28.0), tw, ui.px(20.0));
        ui.r.round_rect(e, e.h / 2.0, [0.0, 0.0, 0.0, 0.72]);
        ui.texto(t, e, 11.0, cor::TEXTO, Align::Center);
    }

    // botões presos embaixo
    let (bh, vao) = (ui.px(34.0), ui.px(8.0));
    let by = area.y + area.h - pad - bh;
    let meu = !super::acervo::embutido(&c.papel.id);
    let corpo_y = p.y + p.h + vao;
    let corpo = Rect::new(x, corpo_y, w, (by - vao - corpo_y).max(0.0));
    let problema = v.estado.problemas.contains(&c.papel.id);
    let falta = c.falta;

    let alturas: Vec<f32> = ctls.iter().map(|l| ui.px(altura_linha(&l.forma))).collect();
    v.lado.medir(alturas.iter().sum(), Rect::new(x, corpo.y, w + pad - ui.px(2.0), corpo.h), ui.px(46.0));
    if let (true, Some(Id::Coluna(f))) = (v.seguir, v.foco) {
        let topo: f32 = alturas.iter().take(f).sum();
        let h = alturas.get(f).copied().unwrap_or(0.0);
        let pos = v.lado.pos.min(topo).max(topo + h - corpo.h);
        v.lado.rolar(pos - v.lado.pos);
    }
    ui.r.push_clip(corpo);
    let desde = ui.hits.len();
    let mut y = corpo.y - v.lado.pos.round();
    for (i, (l, h)) in ctls.iter().zip(&alturas).enumerate() {
        controle(ui, Rect::new(x, y, w, *h), i, l);
        y += h;
    }
    cortar(ui, desde, corpo);
    ui.r.pop_clip();
    ui.barra_rolagem(&v.lado, 1);
    ui.traco_h(x, by - vao / 2.0 - ui.px(2.0), w);

    let mut bx = x;
    let mut curto = |ui: &mut Ui, texto: &str, id: u16| {
        let bw = ui.largura(texto, 13.0).ceil() + ui.px(24.0);
        botao(ui, Rect::new(bx, by, bw, bh), None, texto, Id::Botao(id), false);
        bx += bw + vao;
    };
    curto(ui, "Restaurar", RESTAURAR);
    if meu {
        curto(ui, "Remover", REMOVER);
    }
    if !falta {
        let t = if problema { "Tentar de novo" } else { "Aplicar" };
        botao(ui, Rect::new(bx, by, x + w - bx, bh), Some('\u{E73E}'), t, Id::Botao(APLICAR), true);
    }
}

/// Uma linha de lista: nome, detalhe e, à direita, um botão e/ou um texto.
struct Fila {
    titulo: String,
    sub: String,
    apagada: bool,
    botao: Option<(&'static str, u16)>,
    texto: String,
}

fn lista(ui: &mut Ui, v: &mut Vista, area: Rect, filas: Vec<Fila>) {
    let (h, vao) = (ui.px(56.0), ui.px(8.0));
    v.grade.medir(filas.len() as f32 * (h + vao) - vao, area, h + vao);
    if let (true, Some(Id::Botao(n))) = (v.seguir, v.foco) {
        if n >= DA_LISTA {
            v.grade.mostrar((n - DA_LISTA) as usize);
        }
    }
    ui.r.push_clip(area);
    let desde = ui.hits.len();
    for (n, f) in filas.iter().enumerate() {
        let rc = Rect::new(area.x, (area.y + n as f32 * (h + vao) - v.grade.pos).round(), area.w - ui.px(12.0), h);
        ui.cartao(rc);
        let (x, w) = (rc.x + ui.px(16.0), rc.w - ui.px(300.0));
        ui.forte(&f.titulo, Rect::new(x, rc.y + ui.px(8.0), w, ui.px(20.0)), 13.5, if f.apagada { cor::TEXTO3 } else { cor::TEXTO }, Align::Left);
        ui.texto(&f.sub, Rect::new(x, rc.y + ui.px(30.0), w, ui.px(18.0)), 12.0, if f.apagada { cor::TEXTO3 } else { cor::TEXTO2 }, Align::Left);
        let mut fim = rc.x + rc.w - ui.px(12.0);
        if let Some((t, id)) = f.botao {
            let bw = largura_botao(ui, t);
            fim -= bw;
            botao(ui, Rect::new(fim, rc.y + ui.px(12.0), bw, ui.px(32.0)), None, t, Id::Botao(id), false);
            fim -= ui.px(12.0);
        }
        ui.texto(&f.texto, Rect::new(fim - ui.px(160.0), rc.y, ui.px(160.0), h), 12.5, cor::TEXTO2, Align::Right);
    }
    cortar(ui, desde, area);
    ui.r.pop_clip();
    ui.barra_rolagem(&v.grade, 0);
}

fn da_steam(ui: &mut Ui, v: &mut Vista, area: Rect) {
    let bw = largura_botao(ui, "Voltar");
    botao(ui, Rect::new(area.x, area.y, bw, ui.px(32.0)), Some('\u{E72B}'), "Voltar", Id::Botao(VOLTAR), false);
    ui.forte("Trazer do Wallpaper Engine", Rect::new(area.x + bw + ui.px(14.0), area.y, ui.px(300.0), ui.px(32.0)), 18.0, cor::TEXTO, Align::Left);
    ui.texto("Só para uso neste PC. Os termos da Steam não deixam claro o uso fora dela.", Rect::new(area.x, area.y + ui.px(36.0), area.w, ui.px(20.0)), 12.0, cor::TEXTO2, Align::Left);
    let filas = v
        .steam
        .iter()
        .enumerate()
        .map(|(n, d)| {
            let trazido = v.tem(&format!("steam-{}", d.id));
            let pode = d.motivo.is_none() && !trazido;
            Fila {
                titulo: d.titulo.clone(),
                sub: d.motivo.clone().unwrap_or_else(|| "Vídeo · usado de onde está, nada é copiado".into()),
                apagada: d.motivo.is_some(),
                botao: pode.then_some(("Trazer", DA_LISTA + n as u16)),
                texto: if trazido { "Já trazido".into() } else { String::new() },
            }
        })
        .collect();
    let topo = ui.px(64.0);
    lista(ui, v, Rect::new(area.x, area.y + topo, area.w, (area.h - topo).max(0.0)), filas);
}

fn catalogo(ui: &mut Ui, v: &mut Vista, area: Rect) {
    let vazio = match &v.catalogo {
        None => Some("Carregando o catálogo…"),
        Some(Err(e)) => Some(e.as_str()),
        Some(Ok(itens)) => itens.is_empty().then_some("O catálogo está vazio."),
    };
    if let Some(t) = vazio {
        ui.cartao(area);
        let meio = area.y + area.h / 2.0;
        ui.icone('\u{E753}', Rect::new(area.x, meio - ui.px(70.0), area.w, ui.px(48.0)), 36.0, cor::TEXTO3);
        ui.forte(t, Rect::new(area.x, meio - ui.px(10.0), area.w, ui.px(26.0)), 17.0, cor::TEXTO, Align::Center);
        ui.texto("Enquanto isso, use os que vêm prontos ou adicione um arquivo seu na aba Instalados.", Rect::new(area.x, meio + ui.px(20.0), area.w, ui.px(20.0)), 13.0, cor::TEXTO2, Align::Center);
        return;
    }
    let Some(Ok(itens)) = &v.catalogo else { return };
    let filas = itens
        .iter()
        .enumerate()
        .map(|(n, it)| {
            let (botao, texto) = match &v.baixando {
                _ if v.tem(&it.id) => (None, "Instalado".to_string()),
                Some((id, pct)) if *id == it.id => (Some(("Cancelar", CANCELAR)), format!("Baixando… {pct}%")),
                _ => (Some(("Instalar", DA_LISTA + n as u16)), String::new()),
            };
            let sub = format!("{} · {} · {}", it.autor, it.licenca, crate::tarefas::base::bytes(it.bytes as f64));
            Fila { titulo: it.titulo.clone(), sub, apagada: false, botao, texto }
        })
        .collect();
    lista(ui, v, area, filas);
}

fn configuracoes(ui: &mut Ui, v: &mut Vista, area: Rect) {
    v.area_previa = Rect::default();
    let bw = largura_botao(ui, "Voltar");
    botao(ui, Rect::new(area.x, area.y, bw, ui.px(32.0)), Some('\u{E72B}'), "Voltar", Id::Botao(VOLTAR), false);
    ui.forte("Configurações", Rect::new(area.x + bw + ui.px(14.0), area.y, ui.px(200.0), ui.px(32.0)), 18.0, cor::TEXTO, Align::Left);
    ui.texto("As mudanças valem na hora.", Rect::new(area.x, area.y, area.w, ui.px(32.0)), 12.0, cor::TEXTO3, Align::Right);
    let ctls = linhas(v);
    let (vao, pad, topo) = (ui.px(14.0), ui.px(18.0), area.y + ui.px(44.0));
    let cw = ((area.w - vao) / 2.0).floor();
    let altura = (area.y + area.h - topo).max(0.0);
    for (col, titulo) in ["Quando pausar o papel", "Geral"].into_iter().enumerate() {
        let rc = Rect::new(area.x + col as f32 * (cw + vao), topo, cw, altura);
        ui.cartao(rc);
        ui.forte(titulo, Rect::new(rc.x + pad, rc.y + ui.px(10.0), rc.w, ui.px(24.0)), 14.5, cor::TEXTO, Align::Left);
        let mut y = rc.y + ui.px(40.0);
        for (i, l) in ctls.iter().enumerate().filter(|(_, l)| matches!(l.ctl, Ctl::Regra(_)) == (col == 0)) {
            let h = ui.px(altura_linha(&l.forma));
            controle(ui, Rect::new(rc.x + pad, y, rc.w - 2.0 * pad, h), i, l);
            y += h;
        }
        if col == 0 {
            for (n, t) in ["“Parar” também libera a memória.", "Valendo duas regras, vence a que gasta menos.", "Maximizado e tela cheia valem só no monitor do programa."].iter().enumerate() {
                ui.texto(t, Rect::new(rc.x + pad, y + ui.px(10.0 + 18.0 * n as f32), rc.w - 2.0 * pad, ui.px(18.0)), 12.0, cor::TEXTO3, Align::Left);
            }
        }
    }
}

fn titulo(ui: &mut Ui, v: &mut Vista, w: f32) {
    let h = ui.px(32.0);
    let y = ui.px(8.0);
    ui.icone('\u{E771}', Rect::new(ui.px(16.0), y, ui.px(20.0), h), 15.0, cor::DESTAQUE);
    ui.forte("Papéis de parede", Rect::new(ui.px(46.0), y, ui.px(180.0), h), 14.0, cor::TEXTO, Align::Left);
    let lado = ui.px(46.0);
    for (k, (id, g)) in [(Id::Minimizar, '\u{E921}'), (Id::Fechar, '\u{E8BB}')].into_iter().enumerate() {
        let rc = Rect::new(w - lado * (2 - k) as f32, 0.0, lado, h);
        if ui.sobre(id) {
            ui.r.round_rect(rc, 0.0, if id == Id::Fechar { [0.77, 0.17, 0.11, 1.0] } else { cor::HOVER_FORTE });
        }
        ui.icone(g, rc, 10.0, cor::TEXTO);
        ui.hit(rc, id);
    }
    let cw = largura_botao(ui, "Configurações");
    let cx = w - 2.0 * lado - cw - ui.px(12.0);
    botao(ui, Rect::new(cx, y, cw, h), Some('\u{E713}'), "Configurações", Id::Botao(CONFIG), false);
    if !v.na_grade() {
        return;
    }
    let bw = ui.px(300.0).min(cx - ui.px(250.0));
    let b = Rect::new(((w - bw) / 2.0).min(cx - bw - ui.px(12.0)).round(), y, bw, h);
    ui.moldura(b, 6.0, cor::CARTAO, if v.buscando { cor::DESTAQUE } else { cor::BORDA });
    ui.icone('\u{E721}', Rect::new(b.x + ui.px(10.0), b.y, ui.px(18.0), b.h), 13.0, cor::TEXTO2);
    let t = Rect::new(b.x + ui.px(34.0), b.y, b.w - ui.px(94.0), b.h);
    if v.busca.is_empty() {
        ui.texto("Procurar pelo nome", t, 13.0, cor::TEXTO3, Align::Left);
    } else {
        ui.texto(&v.busca, t, 13.0, cor::TEXTO, Align::Left);
    }
    if v.buscando {
        let tw = ui.largura(&v.busca, 13.0).min(t.w);
        ui.r.round_rect(Rect::new(t.x + tw, b.y + ui.px(8.0), ui.px(1.0), b.h - ui.px(16.0)), 0.0, cor::TEXTO);
    }
    ui.texto("Ctrl+F", Rect::new(b.x + b.w - ui.px(56.0), b.y, ui.px(46.0), b.h), 11.0, cor::TEXTO3, Align::Right);
    ui.hit(b, Id::Busca);
}

fn rodape(ui: &mut Ui, v: &Vista, w: f32, h: f32) {
    let y = h - ui.px(RODAPE_H);
    ui.traco_h(0.0, y, w);
    let (bh, vao) = (ui.px(34.0), ui.px(8.0));
    let by = y + (ui.px(RODAPE_H) - bh) / 2.0;
    let monitor = match v.monitor {
        Some(i) => format!("Monitor {}", i + 1),
        None => "Todos os monitores".into(),
    };
    let mw = largura_botao(ui, &monitor);
    botao(ui, Rect::new(ui.px(16.0), by, mw, bh), Some('\u{E7F4}'), &monitor, Id::Botao(MONITOR), false);
    let e = &v.estado;
    let situacao = match &v.situacao {
        SituacaoMotor::Rodando if e.geral.pausado => "Pausado",
        SituacaoMotor::Rodando => "Ligado",
        SituacaoMotor::Desligado => "Desligado: o Windows mostra o papel dele",
        SituacaoMotor::Ocupado => "Esperando a área de trabalho ficar livre",
        SituacaoMotor::ComProblema(_) => "Com problema",
    };
    ui.texto(situacao, Rect::new(ui.px(32.0) + mw, by, ui.px(320.0), bh), 12.5, cor::TEXTO2, Align::Left);
    let mut x = w - ui.px(16.0);
    let itens = [
        (if e.ligado { ('\u{E71A}', "Desligar") } else { ('\u{E7E8}', "Ligar") }, LIGAR),
        (if e.geral.mudo { ('\u{E74F}', "Ativar som") } else { ('\u{E767}', "Silenciar") }, MUDO),
        (if e.geral.pausado { ('\u{E768}', "Continuar") } else { ('\u{E769}', "Pausar") }, PAUSAR),
    ];
    for ((g, t), id) in itens {
        let bw = largura_botao(ui, t);
        x -= bw;
        botao(ui, Rect::new(x, by, bw, bh), Some(g), t, Id::Botao(id), false);
        x -= vao;
    }
}

/// Faixas de aviso (a da situação e a do que acabou de acontecer); devolve a altura usada.
fn faixa(ui: &mut Ui, v: &Vista, x: f32, y: f32, w: f32) -> f32 {
    let situacao = match &v.situacao {
        SituacaoMotor::Ocupado => Some("O Wallpaper Engine está usando a área de trabalho. Feche-o e tente de novo.".to_string()),
        SituacaoMotor::ComProblema(e) => Some(format!("O papel de parede parou: {e}")),
        _ => None,
    };
    let faixas = [situacao.map(|t| (t, true)), v.aviso.clone().map(|t| (t, false))];
    let mut alto = 0.0;
    for (texto, tentar) in faixas.into_iter().flatten() {
        let y = y + alto;
        let rc = Rect::new(x, y, w, ui.px(44.0));
        let tom = |a: f32| -> Color { std::array::from_fn(|k| if k == 3 { 1.0 } else { cor::FUNDO[k] + (cor::CALOR[k] - cor::FUNDO[k]) * a }) };
        ui.moldura(rc, 8.0, tom(0.14), tom(0.45));
        ui.icone(if tentar { '\u{E7BA}' } else { '\u{E946}' }, Rect::new(x + ui.px(12.0), y, ui.px(20.0), rc.h), 15.0, cor::CALOR);
        let bw = if tentar { largura_botao(ui, "Tentar de novo") } else { 0.0 };
        ui.texto(&texto, Rect::new(x + ui.px(42.0), y, w - bw - ui.px(60.0), rc.h), 13.0, cor::TEXTO, Align::Left);
        if tentar {
            botao(ui, Rect::new(x + w - bw - ui.px(8.0), y + ui.px(6.0), bw, ui.px(32.0)), Some('\u{E72C}'), "Tentar de novo", Id::Botao(TENTAR), false);
        }
        alto += rc.h + ui.px(10.0);
    }
    alto
}

pub fn desenhar(ui: &mut Ui, v: &mut Vista) {
    let (w, h) = (ui.r.width as f32, ui.r.height as f32);
    ui.hits.clear();
    ui.r.begin();
    ui.r.round_rect(Rect::new(0.0, 0.0, w, h), 0.0, cor::FUNDO);
    v.area_previa = Rect::default();
    titulo(ui, v, w);
    let margem = ui.px(16.0);
    let mut y = ui.px(TITULO_H + 4.0);
    let fim = h - ui.px(RODAPE_H) - ui.px(10.0);
    if !v.config {
        let mut x = margem - ui.px(6.0);
        for (i, nome) in ["Instalados", "Catálogo"].into_iter().enumerate() {
            let tw = ui.largura(nome, 14.0).ceil() + ui.px(32.0);
            let rc = Rect::new(x, y, tw, ui.px(34.0));
            let id = Id::Aba(i);
            if ui.sobre(id) {
                let raio = ui.px(6.0);
                ui.r.round_rect(rc, raio, cor::HOVER);
            }
            if v.aba == i {
                ui.forte(nome, rc, 14.0, cor::TEXTO, Align::Center);
                let (lw, lh) = (ui.px(24.0), ui.px(3.0));
                ui.r.round_rect(Rect::new((x + (tw - lw) / 2.0).round(), y + ui.px(31.0), lw, lh), lh / 2.0, cor::DESTAQUE);
            } else {
                ui.texto(nome, rc, 14.0, cor::TEXTO2, Align::Center);
            }
            ui.hit(rc, id);
            x += tw;
        }
        if v.na_grade() {
            let bw = largura_botao(ui, "Adicionar arquivo");
            botao(ui, Rect::new(w - margem - bw, y, bw, ui.px(32.0)), Some('\u{E710}'), "Adicionar arquivo", Id::Botao(ADICIONAR), false);
            if !v.steam.is_empty() {
                let texto = "Trazer do Wallpaper Engine";
                let sw = largura_botao(ui, texto);
                botao(ui, Rect::new(w - margem - bw - ui.px(8.0) - sw, y, sw, ui.px(32.0)), Some('\u{E896}'), texto, Id::Botao(STEAM), false);
            }
        }
        y += ui.px(44.0);
    }
    y += faixa(ui, v, margem, y, w - 2.0 * margem);
    let area = Rect::new(margem, y, w - 2.0 * margem, (fim - y).max(0.0));
    if v.config {
        configuracoes(ui, v, area);
    } else if v.aba == 0 && v.na_steam {
        da_steam(ui, v, area);
    } else if v.aba == 0 {
        let lw = ui.px(LADO_W);
        // o painel primeiro: a grade decide por último o que fica por cima
        lado(ui, v, Rect::new(area.x + area.w - lw, area.y, lw, area.h));
        grade(ui, v, Rect::new(area.x - ui.px(4.0), area.y, area.w - lw - ui.px(8.0), area.h));
    } else {
        catalogo(ui, v, area);
    }
    rodape(ui, v, w, h);
    v.seguir = false;

    // o anel do foco do teclado, por cima de tudo
    let alvo = v.foco.filter(|f| !matches!(f, Id::Linha(_)));
    if let Some(r) = alvo.and_then(|f| ui.hits.iter().rev().find(|(r, id)| *id == f && r.h > 0.0).map(|(r, _)| *r)) {
        anel(ui, r);
    }
}

// ---------- imagens de teste ----------

/// Um degradê com um sol: faz as vezes da foto ou do vídeo de alguém.
fn paisagem(png: &str, ceu: [f32; 3], chao: [f32; 3]) -> Result<(), String> {
    let (w, h) = (320usize, 180usize);
    let mut v = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for x in 0..w {
            let t = y as f32 / h as f32;
            let serra = 0.68 + 0.07 * (x as f32 / 23.0).sin() + 0.04 * (x as f32 / 9.0).sin();
            let sol = ((x as f32 - 225.0).powi(2) + (y as f32 - 78.0).powi(2)).sqrt() < 24.0;
            let c = if t > serra {
                chao.map(|c| c * (1.3 - t))
            } else if sol {
                [1.0, 0.92, 0.7]
            } else {
                [0, 1, 2].map(|k| ceu[k] * (1.0 - t) + [0.98, 0.6, 0.35][k] * t)
            };
            v.extend([(c[2] * 255.0) as u8, (c[1] * 255.0) as u8, (c[0] * 255.0) as u8, 255]);
        }
    }
    unsafe {
        use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
        use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        crate::render::salvar_png(&wic, png, w as u32, h as u32, &v).map_err(|e| e.to_string())
    }
}

/// Lista fixa (não muda quando entram efeitos prontos novos).
fn vista_falsa(ui: &mut Ui) -> Result<Vista, String> {
    let tmp = std::env::temp_dir().join(format!("ilhota-galeria-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let mut papeis: Vec<Cartao> = Vec::new();
    for id in ["chuva", "aurora", "neve"] {
        let papel = super::efeito::papel(id)?;
        let px = super::motor::foto(&papel, 320, 180, 7.0, windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_WARP)?;
        let png = tmp.join(format!("{id}.png"));
        unsafe {
            use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
            use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
            crate::render::salvar_png(&wic, &png.to_string_lossy(), 320, 180, &px).map_err(|e| e.to_string())?;
        }
        ui.r.add_arquivo(&chave(id), &png);
        papeis.push(Cartao { papel, falta: false });
    }
    let meus = [("praia", "Praia no fim da tarde", Tipo::Video, false, [0.25, 0.3, 0.65], [0.1, 0.35, 0.5]), ("serra", "Serra ao amanhecer", Tipo::Imagem, false, [0.45, 0.6, 0.85], [0.2, 0.45, 0.25]), ("gato", "Gato na janela", Tipo::Gif, true, [0.0; 3], [0.0; 3]), ("cidade", "Cidade à noite", Tipo::Video, false, [0.03, 0.04, 0.15], [0.2, 0.18, 0.3])];
    for (id, titulo, tipo, falta, ceu, chao) in meus {
        if !falta {
            let png = tmp.join(format!("{id}.png"));
            paisagem(&png.to_string_lossy(), ceu, chao)?;
            ui.r.add_arquivo(&chave(id), &png);
        }
        let papel = Papel { id: id.into(), titulo: titulo.into(), tipo, arquivo: "papel".into(), autor: String::new(), licenca: String::new(), origem: String::new(), propriedades: Vec::new() };
        papeis.push(Cartao { papel, falta });
    }
    let _ = std::fs::remove_dir_all(&tmp);
    let estado = Estado { ligado: true, monitores: [("A".to_string(), "aurora".to_string())].into(), ..Default::default() };
    Ok(Vista { papeis, estado, catalogo: Some(Err("O catálogo ainda não está no ar.".into())), situacao: SituacaoMotor::Rodando, sel: "chuva".into(), ..Default::default() })
}

/// Parte do `--snapshot`: 95 (instalados), 96 (catálogo), 97 (configurações) e 98 (motor ocupado).
pub fn snapshot(dir: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let s = 1.25;
    let r = Renderer::new((1120.0 * s) as i32, (720.0 * s) as i32, s, "Segoe UI Variable Text").map_err(|e| format!("{e:?}"))?;
    let mut ui = Ui::new(r);
    let mut v = vista_falsa(&mut ui)?;
    for nome in ["95-papeis-instalados", "96-papeis-catalogo", "97-papeis-configuracoes", "98-papeis-ocupado"] {
        v.aba = (nome.starts_with("96")) as usize;
        v.config = nome.starts_with("97");
        v.foco = None;
        if nome.starts_with("98") {
            v.situacao = SituacaoMotor::Ocupado;
            v.sel = "praia".into();
            v.foco = Some(Id::Linha(0));
        }
        // cada quadro termina no save_png; o primeiro aquece as fontes
        for _ in 0..2 {
            desenhar(&mut ui, &mut v);
            ui.r.save_png(&format!("{dir}/{nome}.png")).map_err(|e| format!("{e:?}"))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "grava as imagens 95 a 98 em target/testes/galeria, para olhar"]
    fn imagens_para_olhar() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        snapshot("target/testes/galeria").unwrap();
    }

    #[test]
    fn controles_por_tipo_e_o_que_eles_gravam() {
        let mut p = super::super::efeito::embutidos().remove(0);
        let tem = |p: &Papel, c: Ctl| linhas_do_papel(p, &Ajuste::default()).iter().any(|l| l.ctl == c);
        assert!(tem(&p, Ctl::Velocidade) && !tem(&p, Ctl::Alinhamento) && !tem(&p, Ctl::Volume));
        let mut e = Estado::default();
        for l in linhas_do_papel(&p, &Ajuste::default()) {
            mexer(&mut e, Some(&p), l.ctl, passo(&l, 1));
        }
        assert!(e.ajustes[&p.id].valores.len() == p.propriedades.len() && e.ajustes[&p.id].inverter);
        p.tipo = Tipo::Video;
        assert!(tem(&p, Ctl::Alinhamento) && tem(&p, Ctl::Volume));
        p.tipo = Tipo::Imagem;
        assert!(tem(&p, Ctl::Movimento) && !tem(&p, Ctl::Velocidade));
        // toda linha geral muda alguma coisa
        for l in linhas_gerais(&e) {
            let antes = e.clone();
            mexer(&mut e, None, l.ctl, passo(&l, if matches!(l.ctl, Ctl::VolumeGeral) { -1 } else { 1 }));
            assert_ne!(e, antes, "{:?}", l.ctl);
        }
    }
}
