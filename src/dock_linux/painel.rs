//! O painel em cima da dock: janelas do app, pilha de arquivos, pasta de apps, calendário
//! e bandeja. É uma superfície do tamanho do conteúdo, que só existe enquanto aberta.

use super::sistema::{self, ItemBandeja};
use super::{recado, Do, Recado};
use crate::bateria::{self, Alvo};
use crate::dock::{fit_text, link_https, month_grid, Agenda, MONTHS_LONG};
use crate::linux::janelas::{self, Anchor, Botao, Cx, Evento, Janela, KeyboardInteractivity, Layer, Opcoes, Tipo};
use crate::linux::plasma::Acao;
use crate::linux::programas;
use crate::render::{Align, Color, Fill, Rect, Renderer, Shape};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

pub const CHAVE: &str = "dock-painel";
/// Avisos da dock: trocar o conteúdo, o mouse voltou ao ícone, saiu dele, sumir, miniaturas prontas.
const TROCA: u32 = 1;
const FICA: u32 = 2;
const SAI: u32 = 3;
const SOME: u32 = 4;
const MINIS: u32 = 5;

const T_FECHA: u32 = 1;
/// Mouse parado numa janela da lista: destaca só ela na tela.
const T_DESTACA: u32 = 2;
/// Lê a bateria de novo enquanto o painel dela está aberto.
const T_ENERGIA: u32 = 3;

const ENTRA: f32 = 0.17;
const SOBE: f32 = 0.13;
const SOMBRA: f32 = 16.0;
const RODAPE: usize = usize::MAX;

#[derive(Clone)]
pub struct Miniatura {
    pub id: u32,
    pub uuid: String,
    pub titulo: String,
    pub minimizada: bool,
}

#[derive(Clone)]
pub struct Membro {
    pub nome: String,
    pub pin: String,
    pub janela: Option<u32>,
    pub icone: Option<PathBuf>,
}

#[derive(Clone)]
pub enum Modo {
    /// Janelas abertas do app.
    Janelas { icone: Option<PathBuf>, lista: Vec<Miniatura> },
    /// Arquivos recentes de uma pasta fixada.
    Pilha { nome: String, pasta: PathBuf, arquivos: Vec<(PathBuf, String)> },
    /// Pasta de apps.
    Apps { nome: String, itens: Vec<Membro> },
    Calendario { ano: i32, mes: u32, hoje: u32, eventos: Vec<Agenda> },
    Bandeja(Vec<ItemBandeja>),
    /// Detalhes da bateria do notebook.
    Bateria,
}

#[derive(Clone)]
pub struct Pedido {
    /// De quem é (chave do app, "calendario", "bandeja").
    pub chave: String,
    pub modo: Modo,
    /// Centro na tela e distância da borda de baixo, em pixels lógicos.
    pub centro: f32,
    pub base: f32,
    pub cores: (Color, Color, Color),
    pub fonte: String,
}

static NOVO: Mutex<Option<Pedido>> = Mutex::new(None);
static PRONTAS: Mutex<Vec<(String, sistema::Imagem)>> = Mutex::new(Vec::new());

pub fn mostrar(p: Pedido) {
    let fonte = p.fonte.clone();
    *NOVO.lock().unwrap() = Some(p);
    let tipo = Tipo::Camada { camada: Layer::Top, ancora: Anchor::BOTTOM | Anchor::LEFT, reserva: 0, margem: (0, 0, 0, 0), teclado: KeyboardInteractivity::None };
    let o = Opcoes { chave: CHAVE.into(), titulo: "Dock".into(), largura: 200, altura: 100, min: (1, 1), tipo, fonte };
    janelas::abrir(o, |cx| {
        let p = NOVO.lock().unwrap().take().expect("pedido do painel");
        let mut j = Painel { p, w: 0.0, h: 0.0, celulas: Vec::new(), fecha: Vec::new(), rodape: None, hover: None, entrou: Instant::now(), sai: None, icones: false, apertou: None, arrastando: false, destacou: false, mouse: (-1.0, -1.0), alvos: Vec::new() };
        j.arrumar(cx);
        Box::new(j)
    });
    // já estava aberta: a janela só troca o conteúdo
    janelas::avisar(CHAVE, TROCA, 0, 0);
}

pub fn fica() {
    janelas::avisar(CHAVE, FICA, 0, 0);
}
pub fn sai() {
    janelas::avisar(CHAVE, SAI, 0, 0);
}
pub fn some() {
    janelas::avisar(CHAVE, SOME, 0, 0);
}

fn ler_bateria() {
    crate::linux::energia::atualizar(|| janelas::avisar(CHAVE, MINIS, 0, 0));
}

struct Painel {
    p: Pedido,
    /// Tamanho em pixels lógicos.
    w: f32,
    h: f32,
    celulas: Vec<Rect>,
    fecha: Vec<Rect>,
    rodape: Option<Rect>,
    hover: Option<usize>,
    entrou: Instant,
    sai: Option<Instant>,
    icones: bool,
    /// Apertou num arquivo da pilha: índice e ponto (para arrastar para fora).
    apertou: Option<(usize, f32, f32)>,
    arrastando: bool,
    destacou: bool,
    mouse: (f32, f32),
    /// O que dá para apontar no painel da bateria, em pixels.
    alvos: Vec<(Rect, Alvo)>,
}

fn a(c: Color, k: f32) -> Color {
    [c[0], c[1], c[2], c[3] * k]
}

impl Painel {
    /// Tamanho, células (lógicas) e lugar na tela.
    fn arrumar(&mut self, cx: &mut Cx) {
        let pad = 12.0;
        let (x0, y0) = (SOMBRA + pad, SOMBRA + pad);
        let tela = if cx.tela.w > 0.0 { cx.tela.w } else { 1280.0 };
        (self.celulas, self.fecha, self.rodape) = (Vec::new(), Vec::new(), None);
        let grade = |cel: &mut Vec<Rect>, n: usize, cols: usize, min: f32, cw: f32, ch: f32, topo: f32| -> (f32, f32) {
            let c = n.clamp(1, cols) as f32;
            let dentro = c.max(min) * cw;
            let esq = x0 + (dentro - c * cw) / 2.0;
            for i in 0..n {
                cel.push(Rect::new(esq + (i % cols) as f32 * cw, y0 + topo + (i / cols) as f32 * ch, cw, ch));
            }
            (dentro, topo + n.div_ceil(cols).max(1) as f32 * ch)
        };
        let (dw, dh) = match &self.p.modo {
            Modo::Janelas { lista, .. } => {
                let n = lista.len().max(1) as f32;
                let cw = 190f32.min((tela - 2.0 * SOMBRA - 40.0 - pad * 2.0 - 8.0 * (n - 1.0)) / n);
                for i in 0..lista.len() {
                    let c = Rect::new(x0 + i as f32 * (cw + 8.0), y0, cw, 112.0);
                    self.fecha.push(Rect::new(c.x + cw - 25.0, c.y + 4.0, 21.0, 21.0));
                    self.celulas.push(c);
                }
                (n * cw + (n - 1.0) * 8.0, 112.0)
            }
            Modo::Pilha { arquivos, .. } => {
                let (w, h) = grade(&mut self.celulas, arquivos.len(), 4, 3.0, 96.0, 104.0, 34.0);
                self.rodape = Some(Rect::new(x0, y0 + h + 8.0, w, 32.0));
                (w, h + 40.0)
            }
            Modo::Apps { itens, .. } => grade(&mut self.celulas, itens.len(), 4, 3.0, 84.0, 88.0, 34.0),
            Modo::Bandeja(itens) => {
                let (w, h) = grade(&mut self.celulas, itens.len(), 6, 6.0, 44.0, 44.0, 30.0);
                self.rodape = Some(Rect::new(x0, y0 + h + 9.0, w, 30.0));
                (w, h + 39.0)
            }
            Modo::Bateria => (400.0, 244.0),
            Modo::Calendario { eventos, .. } => {
                let grade = 40.0 + 22.0 + 34.0 * 6.0 + 10.0;
                for i in 0..eventos.len() {
                    self.celulas.push(Rect::new(x0, y0 + grade + i as f32 * 40.0, 34.0 * 7.0, 36.0));
                }
                (34.0 * 7.0, grade + eventos.len().max(1) as f32 * 40.0)
            }
        };
        (self.w, self.h) = ((dw + 2.0 * (SOMBRA + pad)).ceil(), (dh + 2.0 * (SOMBRA + pad)).ceil());
        let x = (self.p.centro - self.w / 2.0).clamp(0.0, (tela - self.w).max(0.0));
        self.alvos.clear();
        cx.parar_timer(T_ENERGIA);
        if matches!(self.p.modo, Modo::Bateria) {
            ler_bateria();
            cx.timer(T_ENERGIA, 15_000);
        }
        cx.tamanho(self.w as u32, self.h as u32);
        cx.margem(0, 0, (self.p.base - SOMBRA).round() as i32, x.round() as i32);
        cx.redesenhar();
    }

    /// Carrega os ícones (uma vez por conteúdo); as fotos da pilha vêm depois, de uma thread.
    fn carregar(&mut self, r: &mut Renderer) {
        let s = r.scale;
        r.remove_prefix("p:");
        let px = |l: f32| (l * s).round() as u32;
        match &self.p.modo {
            Modo::Janelas { icone: Some(i), .. } => drop(r.add_icone("p:app", i, px(44.0))),
            Modo::Pilha { arquivos, .. } => {
                for (f, _) in arquivos {
                    if let Some(i) = programas::icone_de_arquivo(f, f.is_dir(), px(56.0)) {
                        r.add_icone(&format!("p:{}", f.display()), &i, px(56.0));
                    }
                }
                let (lista, lado) = (arquivos.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), px(56.0));
                let _ = std::thread::Builder::new().name("dock-miniaturas".into()).spawn(move || {
                    for f in lista {
                        if let Some(m) = sistema::miniatura(&f, lado) {
                            PRONTAS.lock().unwrap().push((format!("p:{}", f.display()), m));
                            janelas::avisar(CHAVE, MINIS, 0, 0);
                        }
                    }
                });
            }
            Modo::Apps { itens, .. } => {
                for m in itens {
                    if let Some(i) = &m.icone {
                        r.add_icone(&format!("p:{}", m.pin), i, px(44.0));
                    }
                }
            }
            Modo::Bandeja(itens) => {
                for (n, i) in itens.iter().enumerate() {
                    let k = format!("p:{n}");
                    let achou = programas::icone(&i.icone, px(24.0)).is_some_and(|p| r.add_icone(&k, &p, px(24.0)));
                    if let Some((w, h, rgba)) = i.pixels.as_ref().filter(|_| !achou) {
                        r.add_rgba(&k, *w, *h, rgba);
                    }
                }
            }
            _ => {}
        }
    }

    fn em(&self, x: f32, y: f32) -> Option<usize> {
        if self.rodape.is_some_and(|f| f.contains(x, y)) {
            return Some(RODAPE);
        }
        self.celulas.iter().position(|c| c.contains(x, y))
    }

    fn sumir(&mut self, cx: &mut Cx) {
        if self.sai.is_none() {
            self.sai = Some(Instant::now());
            self.solta_destaque(cx);
            cx.parar_timer(T_FECHA);
            cx.redesenhar();
            recado(Recado::PainelFechou(self.p.chave.clone()));
        }
    }

    fn solta_destaque(&mut self, cx: &mut Cx) {
        cx.parar_timer(T_DESTACA);
        if std::mem::take(&mut self.destacou) {
            sistema::destacar(Vec::new());
        }
    }

    fn alvo(&self, s: f32) -> Option<Alvo> {
        self.alvos.iter().find(|a| a.0.contains(self.mouse.0 * s, self.mouse.1 * s)).map(|a| a.1)
    }

    fn clicar(&mut self, x: f32, y: f32, meio: bool, cx: &mut Cx) {
        if self.alvo(cx.s).is_some_and(bateria::clicar) {
            return cx.redesenhar();
        }
        let Some(i) = self.em(x, y) else { return };
        let no_x = self.fecha.get(i).is_some_and(|c| c.contains(x, y));
        let faz = match &mut self.p.modo {
            Modo::Janelas { lista, .. } => {
                let Some(j) = lista.get(i).map(|j| j.id) else { return };
                if meio || no_x {
                    // o programa pode perguntar se salva: a janela sai da lista quando fechar mesmo
                    cx.agir(j, Acao::Fechar);
                    return;
                }
                Do::Ativa(j)
            }
            Modo::Pilha { pasta, arquivos, .. } => match arquivos.get(i) {
                Some(f) => Do::Arquivo(f.0.clone()),
                None => Do::Arquivo(pasta.clone()),
            },
            Modo::Apps { itens, .. } => match &itens[i] {
                Membro { janela: Some(j), .. } if !meio => Do::Ativa(*j),
                m => Do::Abre(m.pin.clone()),
            },
            Modo::Bandeja(itens) => match itens.get(i) {
                Some(b) => Do::ItemBandeja(b.clone(), false),
                None => Do::Som,
            },
            // o link vem de texto de convite: só https
            Modo::Calendario { eventos, .. } if link_https(&eventos[i].link) => Do::Link(eventos[i].link.clone()),
            Modo::Calendario { .. } | Modo::Bateria => return,
        };
        recado(Recado::Faz(faz));
        self.sumir(cx);
    }

    fn corpo(&mut self, r: &mut Renderer, dy: f32) {
        let s = r.scale;
        let px = |c: &Rect| Rect::new(c.x * s, c.y * s + dy, c.w * s, c.h * s);
        let (bg, fg, accent) = self.p.cores;
        let fundo = px(&Rect::new(SOMBRA, SOMBRA, self.w - 2.0 * SOMBRA, self.h - 2.0 * SOMBRA));
        let forma = Shape { rect: fundo, top_r: 16.0 * s, bottom_r: 16.0 * s, ear_r: 0.0 };
        r.shadow(&forma, 14.0 * s, 0.35);
        r.fill_shape(&forma, &Fill::Solid([bg[0], bg[1], bg[2], 0.97]));
        let (x0, y0, dw) = (fundo.x + 12.0 * s, fundo.y + 12.0 * s, fundo.w - 24.0 * s);
        let titulo = |r: &mut Renderer, t: &str, tam: f32, al: Align| {
            let t = fit_text(r, t, dw - 8.0 * s, tam * s, true);
            r.text(&t, Rect::new(x0 + 4.0 * s, y0 - 2.0 * s, dw - 8.0 * s, 26.0 * s), tam * s, fg, al, true);
        };
        let hover = self.hover;
        let celula = |r: &mut Renderer, i: usize, c: Rect, raio: f32| {
            if hover == Some(i) {
                r.round_rect(c.inflate(-3.0 * s), raio * s, a(fg, 0.10));
            }
        };
        // ícone, ou a inicial quando não há
        let figura = |r: &mut Renderer, k: &str, nome: &str, q: Rect| {
            if r.tem_bitmap(k) {
                return r.draw_image(k, q, 1.0);
            }
            r.round_rect(q, q.w * 0.22, a(accent, 0.85));
            let ini: String = nome.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default();
            r.text(&ini, q, q.w * 0.42, [1.0; 4], Align::Center, true);
        };
        let meio = |c: &Rect, lado: f32, topo: f32| Rect::new(c.x + (c.w - lado * s) / 2.0, c.y + topo * s, lado * s, lado * s);
        let celulas: Vec<Rect> = self.celulas.iter().map(px).collect();
        match &self.p.modo {
            Modo::Janelas { lista, .. } => {
                for (i, (j, c)) in lista.iter().zip(&celulas).enumerate() {
                    r.round_rect(*c, 10.0 * s, a(fg, if hover == Some(i) { 0.13 } else { 0.05 }));
                    figura(r, "p:app", &j.titulo, meio(c, 44.0, 16.0));
                    let nome = if j.titulo.trim().is_empty() { "Janela" } else { j.titulo.trim() };
                    let t = fit_text(r, nome, c.w - 16.0 * s, 12.0 * s, false);
                    let baixo = if j.minimizada { 66.0 } else { 74.0 };
                    r.text(&t, Rect::new(c.x + 8.0 * s, c.y + baixo * s, c.w - 16.0 * s, 20.0 * s), 12.0 * s, fg, Align::Center, false);
                    if j.minimizada {
                        r.text("Minimizada", Rect::new(c.x, c.y + 85.0 * s, c.w, 16.0 * s), 10.5 * s, a(fg, 0.55), Align::Center, false);
                    }
                    if hover == Some(i) {
                        let f = px(&self.fecha[i]);
                        let sobre = self.fecha[i].contains(self.mouse.0, self.mouse.1);
                        r.circle(f.x + f.w / 2.0, f.y + f.h / 2.0, f.w / 2.0, if sobre { [0.93, 0.26, 0.24, 1.0] } else { a(fg, 0.16) });
                        r.icon(crate::ui::G_CLOSE, f, 9.5 * s, if sobre { [1.0; 4] } else { fg });
                    }
                }
            }
            Modo::Pilha { nome, arquivos, .. } => {
                titulo(r, nome, 14.0, Align::Left);
                if arquivos.is_empty() {
                    r.text("Pasta vazia", Rect::new(x0, y0 + 60.0 * s, dw, 30.0 * s), 12.0 * s, a(fg, 0.6), Align::Center, false);
                }
                for (i, ((f, n), c)) in arquivos.iter().zip(&celulas).enumerate() {
                    celula(r, i, *c, 10.0);
                    figura(r, &format!("p:{}", f.display()), n, meio(c, 56.0, 10.0));
                    let t = fit_text(r, n, c.w - 10.0 * s, 10.5 * s, false);
                    r.text(&t, Rect::new(c.x + 3.0 * s, c.y + 73.0 * s, c.w - 6.0 * s, 18.0 * s), 10.5 * s, fg, Align::Center, false);
                }
                let f = px(&self.rodape.unwrap_or_default());
                let sobre = hover == Some(RODAPE);
                r.round_rect(f, f.h / 2.0, if sobre { a(accent, 0.9) } else { a(fg, 0.10) });
                let claro = accent[0] * 0.299 + accent[1] * 0.587 + accent[2] * 0.114 > 0.6;
                r.text("Abrir pasta", f, 12.0 * s, if !sobre { fg } else if claro { [0.08, 0.08, 0.1, 1.0] } else { [1.0; 4] }, Align::Center, true);
            }
            Modo::Apps { nome, itens } => {
                titulo(r, nome, 14.0, Align::Center);
                for (i, (m, c)) in itens.iter().zip(&celulas).enumerate() {
                    celula(r, i, *c, 10.0);
                    let q = meio(c, 44.0, 9.0);
                    figura(r, &format!("p:{}", m.pin), &m.nome, q);
                    if m.janela.is_some() {
                        r.circle(c.x + c.w / 2.0, q.y + q.h + 5.0 * s, 2.0 * s, a(fg, 0.8));
                    }
                    let t = fit_text(r, &m.nome, c.w - 8.0 * s, 10.5 * s, false);
                    r.text(&t, Rect::new(c.x + 3.0 * s, q.y + q.h + 9.0 * s, c.w - 6.0 * s, 18.0 * s), 10.5 * s, fg, Align::Center, false);
                }
            }
            Modo::Bandeja(itens) => {
                let nome = hover.and_then(|i| itens.get(i)).map_or("Em segundo plano", |i| &i.nome);
                titulo(r, nome, 12.5, Align::Left);
                if itens.is_empty() {
                    r.text("Nenhum programa na bandeja", Rect::new(x0, y0 + 30.0 * s, dw, 44.0 * s), 11.5 * s, a(fg, 0.55), Align::Center, false);
                }
                for (i, (b, c)) in itens.iter().zip(&celulas).enumerate() {
                    celula(r, i, *c, 8.0);
                    figura(r, &format!("p:{i}"), &b.nome, meio(c, 24.0, 10.0));
                }
                let f = px(&self.rodape.unwrap_or_default());
                r.hline(f.x, f.y - 5.0 * s, f.w, a(fg, 0.10));
                if hover == Some(RODAPE) {
                    r.round_rect(f, 8.0 * s, a(fg, 0.10));
                }
                r.text("Configurações de som  ›", Rect::new(f.x + 8.0 * s, f.y, f.w - 16.0 * s, f.h), 11.5 * s, a(fg, if hover == Some(RODAPE) { 1.0 } else { 0.6 }), Align::Left, false);
            }
            Modo::Bateria => {
                let area = Rect::new(x0 + 4.0 * s, y0 + 2.0 * s, dw - 8.0 * s, fundo.h - 28.0 * s);
                self.alvos = bateria::painel(r, area, crate::linux::energia::ultimo().as_deref(), fg, accent, self.alvo(s));
            }
            Modo::Calendario { ano, mes, hoje, eventos } => {
                titulo(r, &format!("{} de {ano}", MONTHS_LONG[(*mes as usize).clamp(1, 12) - 1]), 15.0, Align::Left);
                let q = 34.0 * s;
                for (k, d) in ["D", "S", "T", "Q", "Q", "S", "S"].iter().enumerate() {
                    r.text(d, Rect::new(x0 + k as f32 * q, y0 + 38.0 * s, q, 20.0 * s), 11.0 * s, a(fg, 0.55), Align::Center, true);
                }
                let (dias, primeiro) = month_grid(*ano, *mes);
                let gy = y0 + 62.0 * s;
                for dia in 1..=dias {
                    let n = primeiro + dia - 1;
                    let c = Rect::new(x0 + (n % 7) as f32 * q, gy + (n / 7) as f32 * q, q, q);
                    if dia == *hoje {
                        r.circle(c.x + q / 2.0, c.y + q / 2.0, q * 0.42, accent);
                    }
                    let claro = accent[0] * 0.299 + accent[1] * 0.587 + accent[2] * 0.114 > 0.6;
                    r.text(&dia.to_string(), c, 12.5 * s, if dia != *hoje { fg } else if claro { [0.08, 0.08, 0.1, 1.0] } else { [1.0; 4] }, Align::Center, dia == *hoje);
                }
                if eventos.is_empty() {
                    r.text("Nada na agenda", Rect::new(x0, gy + q * 6.0 + 10.0 * s, dw, 36.0 * s), 12.0 * s, a(fg, 0.55), Align::Center, false);
                }
                for (i, (e, c)) in eventos.iter().zip(&celulas).enumerate() {
                    if !e.link.is_empty() {
                        celula(r, i, *c, 8.0);
                    }
                    r.round_rect(Rect::new(c.x + 4.0 * s, c.y + 7.0 * s, 3.0 * s, c.h - 14.0 * s), 1.5 * s, accent);
                    let t = fit_text(r, &e.title, c.w - 18.0 * s, 12.5 * s, true);
                    r.text(&t, Rect::new(c.x + 14.0 * s, c.y + 2.0 * s, c.w - 18.0 * s, c.h * 0.55), 12.5 * s, fg, Align::Left, true);
                    let quando = if e.link.is_empty() { e.when.clone() } else { format!("{} · entrar", e.when) };
                    r.text(&quando, Rect::new(c.x + 14.0 * s, c.y + c.h * 0.5, c.w - 18.0 * s, c.h * 0.45), 10.5 * s, a(fg, 0.6), Align::Left, false);
                }
            }
        }
    }
}

impl Janela for Painel {
    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx) {
        if !std::mem::replace(&mut self.icones, true) {
            self.carregar(r);
        }
        for (k, (w, h, rgba)) in PRONTAS.lock().unwrap().drain(..) {
            r.add_rgba(&k, w, h, &rgba);
        }
        // sobe e acende; some descendo
        let (alfa, dy) = match self.sai {
            Some(t) => {
                let t = (t.elapsed().as_secs_f32() / SOBE).min(1.0);
                if t >= 1.0 {
                    cx.fechar();
                }
                (1.0 - t * t, 8.0 * t * t)
            }
            None => {
                let e = 1.0 - (1.0 - (self.entrou.elapsed().as_secs_f32() / ENTRA).min(1.0)).powi(3);
                (e, 10.0 * (1.0 - e))
            }
        };
        cx.alfa = alfa;
        if alfa < 1.0 {
            cx.redesenhar();
        }
        self.corpo(r, dy * cx.s);
    }

    fn evento(&mut self, e: Evento, cx: &mut Cx) {
        let s = cx.s;
        match e {
            Evento::Aviso(TROCA, ..) => {
                let Some(p) = NOVO.lock().unwrap().take() else { return };
                // ainda visível: troca na hora; sumindo: entra de novo
                if self.sai.take().is_some() {
                    self.entrou = Instant::now();
                }
                self.solta_destaque(cx);
                self.icones = false;
                self.hover = None;
                self.p = p;
                cx.parar_timer(T_FECHA);
                self.arrumar(cx);
            }
            Evento::Aviso(FICA, ..) => cx.parar_timer(T_FECHA),
            // com o mouse já aqui dentro, sair do ícone não fecha
            Evento::Aviso(SAI, ..) | Evento::Sair => {
                if matches!(e, Evento::Sair) {
                    self.mouse = (-1.0, -1.0);
                    self.hover = None;
                    self.solta_destaque(cx);
                    cx.redesenhar();
                } else if self.mouse.0 >= 0.0 {
                    return;
                }
                if !self.arrastando {
                    cx.timer(T_FECHA, if matches!(self.p.modo, Modo::Janelas { .. }) { 350 } else { 250 });
                }
            }
            Evento::Aviso(SOME, ..) | Evento::Timer(T_FECHA) => self.sumir(cx),
            Evento::Aviso(MINIS, ..) => cx.redesenhar(),
            Evento::Timer(T_ENERGIA) => ler_bateria(),
            Evento::Timer(T_DESTACA) => {
                cx.parar_timer(T_DESTACA);
                if let (Modo::Janelas { lista, .. }, Some(i)) = (&self.p.modo, self.hover) {
                    if let Some(j) = lista.get(i).filter(|j| !j.minimizada) {
                        sistema::destacar(vec![j.uuid.clone()]);
                        self.destacou = true;
                    }
                }
            }
            _ if self.sai.is_some() => {}
            Evento::Mover { x, y } => {
                let (x, y) = (x / s, y / s);
                self.mouse = (x, y);
                cx.parar_timer(T_FECHA);
                if let Some((i, ax, ay)) = self.apertou.filter(|a| (a.1 - x).hypot(a.2 - y) > 7.0) {
                    self.apertou = None;
                    if let Modo::Pilha { arquivos, .. } = &self.p.modo {
                        let _ = (ax, ay);
                        self.arrastando = true;
                        cx.arrastar(vec![arquivos[i].0.clone()]);
                    }
                }
                let h = self.em(x, y);
                if h != self.hover {
                    self.hover = h;
                    self.solta_destaque(cx);
                    if h.is_some() && matches!(self.p.modo, Modo::Janelas { .. }) {
                        cx.timer(T_DESTACA, 500);
                    }
                }
                cx.redesenhar();
            }
            Evento::Apertar { x, y, botao: Botao::Esq, .. } => {
                let (x, y) = (x / s, y / s);
                self.apertou = self.em(x, y).filter(|i| *i != RODAPE && matches!(self.p.modo, Modo::Pilha { .. })).map(|i| (i, x, y));
            }
            Evento::Soltar { x, y, botao } if !self.arrastando => {
                self.apertou = None;
                let (x, y) = (x / s, y / s);
                match botao {
                    Botao::Esq | Botao::Meio => self.clicar(x, y, botao == Botao::Meio, cx),
                    Botao::Dir => match (&self.p.modo, self.em(x, y)) {
                        (Modo::Apps { itens, .. }, Some(i)) if i < itens.len() => recado(Recado::MenuMembro { pasta: self.p.chave.clone(), nome: itens[i].nome.clone(), pin: itens[i].pin.clone(), x: self.p.centro }),
                        (Modo::Bandeja(itens), Some(i)) if i < itens.len() => {
                            recado(Recado::Faz(Do::ItemBandeja(itens[i].clone(), true)));
                            self.sumir(cx);
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            Evento::ArrastoFim(_) => {
                self.arrastando = false;
                self.sumir(cx);
            }
            Evento::Tamanho => {
                self.icones = false;
                cx.redesenhar();
            }
            _ => {}
        }
    }

    fn fechando(&mut self, cx: &mut Cx) -> bool {
        if self.sai.is_none() {
            self.solta_destaque(cx);
            recado(Recado::PainelFechou(self.p.chave.clone()));
        }
        true
    }
}
