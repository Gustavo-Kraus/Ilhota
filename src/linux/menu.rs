//! Menu de contexto, caixa de confirmação e seletor de arquivos das janelas do Linux.
//! O menu e a caixa são desenhados dentro da própria janela, por cima de tudo.

use super::janelas::{vk, Botao, Cx, Evento};
use crate::render::{Align, Color, Rect, Renderer, Shape};
use std::path::PathBuf;
use zbus::zvariant::Value;

const FUNDO: Color = [0.165, 0.169, 0.188, 0.99];
const TEXTO: Color = [0.94, 0.94, 0.96, 1.0];
const FRACO: Color = [0.6, 0.61, 0.66, 1.0];
const LINHA: Color = [1.0, 1.0, 1.0, 0.09];
const SOBRE: Color = [1.0, 1.0, 1.0, 0.09];
const PERIGO: Color = [0.96, 0.45, 0.45, 1.0];

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub id: u32,
    pub texto: String,
    /// Glifo da fonte de ícones (`ui::G_*`).
    pub icone: Option<char>,
    /// Texto apagado à direita (atalho).
    pub atalho: String,
    pub desligado: bool,
    pub perigo: bool,
    /// Marca de seleção no lugar do ícone.
    pub marcado: bool,
    pub separador: bool,
    pub sub: Vec<Item>,
}

#[allow(dead_code)]
impl Item {
    pub fn novo(id: u32, texto: &str) -> Item {
        Item { id, texto: texto.into(), ..Default::default() }
    }
    pub fn separador() -> Item {
        Item { separador: true, ..Default::default() }
    }
    pub fn icone(mut self, g: char) -> Item {
        self.icone = Some(g);
        self
    }
    pub fn atalho(mut self, a: &str) -> Item {
        self.atalho = a.into();
        self
    }
    pub fn perigo(mut self) -> Item {
        self.perigo = true;
        self
    }
    pub fn marcado(mut self, m: bool) -> Item {
        self.marcado = m;
        self
    }
    pub fn desligado(mut self, d: bool) -> Item {
        self.desligado = d;
        self
    }
    pub fn com_sub(mut self, sub: Vec<Item>) -> Item {
        self.sub = sub;
        self
    }
}

/// Um nível aberto do menu.
struct Nivel {
    itens: Vec<Item>,
    r: Rect,
    linhas: Vec<Rect>,
    hover: Option<usize>,
    ancora: Rect,
}

/// Menu aberto. Enquanto existir, mande os eventos primeiro para ele.
pub struct Menu {
    niveis: Vec<Nivel>,
    medir: bool,
}

pub enum Resposta {
    /// O menu continua aberto e já consumiu o evento.
    Nada,
    Fechou,
    Escolheu(u32),
}

impl Menu {
    pub fn abrir(x: f32, y: f32, itens: Vec<Item>) -> Menu {
        Menu { niveis: vec![Nivel::novo(itens, Rect::new(x, y, 0.0, 0.0))], medir: true }
    }

    pub fn desenhar(&mut self, r: &mut Renderer, accent: Color) {
        let s = r.scale;
        if std::mem::take(&mut self.medir) {
            for (n, nivel) in self.niveis.iter_mut().enumerate() {
                nivel.medir(r, n > 0);
            }
        }
        for n in &self.niveis {
            let sh = Shape { rect: n.r, top_r: 9.0 * s, bottom_r: 9.0 * s, ear_r: 0.0 };
            r.shadow(&sh, 14.0 * s, 0.45);
            r.round_rect(n.r.inflate(s), 10.0 * s, LINHA);
            r.round_rect(n.r, 9.0 * s, FUNDO);
            for (i, (it, l)) in n.itens.iter().zip(&n.linhas).enumerate() {
                if it.separador {
                    r.hline(l.x + 6.0 * s, l.y + l.h / 2.0, l.w - 12.0 * s, LINHA);
                    continue;
                }
                let cor = if it.desligado { [FRACO[0], FRACO[1], FRACO[2], 0.6] } else if it.perigo { PERIGO } else { TEXTO };
                if n.hover == Some(i) && !it.desligado {
                    r.round_rect(*l, 6.0 * s, if it.perigo { [PERIGO[0], PERIGO[1], PERIGO[2], 0.16] } else { SOBRE });
                }
                let ic = Rect::new(l.x + 6.0 * s, l.y, 20.0 * s, l.h);
                if it.marcado {
                    r.icon(crate::ui::G_CHECK, ic, 11.0 * s, accent);
                } else if let Some(g) = it.icone {
                    r.icon(g, ic, 13.0 * s, cor);
                }
                r.text(&it.texto, Rect::new(l.x + 34.0 * s, l.y, l.w - 44.0 * s, l.h), 13.0 * s, cor, Align::Left, false);
                let dir = Rect::new(l.x + 34.0 * s, l.y, l.w - 44.0 * s, l.h);
                if !it.sub.is_empty() {
                    r.text("›", dir, 15.0 * s, FRACO, Align::Right, false);
                } else if !it.atalho.is_empty() {
                    r.text(&it.atalho, dir, 11.5 * s, FRACO, Align::Right, false);
                }
            }
        }
    }

    pub fn evento(&mut self, e: &Evento, cx: &mut Cx) -> Resposta {
        match *e {
            Evento::Mover { x, y } => {
                let Some((n, i)) = self.em(x, y) else { return Resposta::Nada };
                if self.niveis[n].hover != i {
                    self.niveis[n].hover = i;
                    self.niveis.truncate(n + 1);
                    if let Some(i) = i {
                        self.abrir_sub(n, i);
                    }
                    cx.redesenhar();
                }
                Resposta::Nada
            }
            // escolhe ao soltar: aperta, arrasta e solta funciona como nos menus do sistema
            Evento::Soltar { x, y, .. } => match self.em(x, y) {
                Some((n, Some(i))) => self.escolher(n, i),
                _ => Resposta::Nada,
            },
            Evento::Apertar { x, y, .. } if self.em(x, y).is_none() => self.fechou(cx),
            Evento::Foco(false) => self.fechou(cx),
            Evento::Tecla { vk: v, .. } => {
                let n = self.niveis.len() - 1;
                match v {
                    vk::ESCAPE | vk::LEFT if n > 0 => {
                        self.niveis.pop();
                    }
                    vk::ESCAPE => return self.fechou(cx),
                    vk::UP | vk::DOWN => self.niveis[n].andar(if v == vk::DOWN { 1 } else { -1 }),
                    vk::RIGHT => {
                        if let Some(i) = self.niveis[n].hover {
                            self.abrir_sub(n, i);
                            if let Some(novo) = self.niveis.get_mut(n + 1) {
                                novo.andar(1);
                            }
                        }
                    }
                    vk::RETURN => {
                        if let Some(i) = self.niveis[n].hover {
                            return self.escolher(n, i);
                        }
                    }
                    _ => {}
                }
                cx.redesenhar();
                Resposta::Nada
            }
            _ => Resposta::Nada,
        }
    }

    fn fechou(&self, cx: &mut Cx) -> Resposta {
        cx.redesenhar();
        Resposta::Fechou
    }

    fn escolher(&self, n: usize, i: usize) -> Resposta {
        let it = &self.niveis[n].itens[i];
        if it.desligado || it.separador || !it.sub.is_empty() { Resposta::Nada } else { Resposta::Escolheu(it.id) }
    }

    fn abrir_sub(&mut self, n: usize, i: usize) {
        let it = &self.niveis[n].itens[i];
        if !it.sub.is_empty() && !it.desligado && self.niveis.len() == n + 1 {
            let novo = Nivel::novo(it.sub.clone(), self.niveis[n].linhas[i]);
            self.niveis.push(novo);
            self.medir = true;
        }
    }

    /// Nível e linha sob o ponto; `None` = fora do menu.
    fn em(&self, x: f32, y: f32) -> Option<(usize, Option<usize>)> {
        let (n, nivel) = self.niveis.iter().enumerate().rev().find(|(_, n)| n.r.contains(x, y))?;
        Some((n, nivel.linhas.iter().position(|l| l.contains(x, y)).filter(|&i| !nivel.itens[i].separador)))
    }
}

impl Nivel {
    fn novo(itens: Vec<Item>, ancora: Rect) -> Nivel {
        Nivel { itens, r: Rect::default(), linhas: Vec::new(), hover: None, ancora }
    }

    fn medir(&mut self, r: &mut Renderer, sub: bool) {
        let s = r.scale;
        let larg = self.itens.iter().map(|i| r.text_width(&i.texto, 13.0 * s, false) + if i.atalho.is_empty() { 0.0 } else { r.text_width(&i.atalho, 11.5 * s, false) + 24.0 * s }).fold(0.0, f32::max);
        let w = (larg + 34.0 * s + 28.0 * s).max(170.0 * s);
        let alt = |i: &Item| if i.separador { 9.0 * s } else { 30.0 * s };
        let h = self.itens.iter().map(alt).sum::<f32>() + 10.0 * s;
        let (tw, th) = (r.width as f32, r.height as f32);
        let a = self.ancora;
        let (mut x, y) = if sub { (a.x + a.w + 2.0 * s, a.y - 5.0 * s) } else { (a.x, a.y) };
        if x + w > tw - 4.0 * s {
            x = if sub { a.x - w - 2.0 * s } else { x - w };
        }
        self.r = Rect::new(x.max(4.0 * s), y.min(th - h - 4.0 * s).max(4.0 * s), w, h);
        let mut ly = self.r.y + 5.0 * s;
        self.linhas = self.itens.iter().map(|i| {
            let l = Rect::new(self.r.x + 5.0 * s, ly, w - 10.0 * s, alt(i));
            ly += l.h;
            l
        }).collect();
    }

    fn andar(&mut self, d: i32) {
        let n = self.itens.len() as i32;
        let mut i = self.hover.map_or(if d > 0 { -1 } else { n }, |h| h as i32);
        for _ in 0..n {
            i = (i + d).rem_euclid(n);
            if !self.itens[i as usize].separador && !self.itens[i as usize].desligado {
                self.hover = Some(i as usize);
                return;
            }
        }
    }
}

/// Pergunta com dois botões por cima da janela (Enter confirma, Esc cancela).
pub struct Confirma {
    pub titulo: String,
    pub texto: String,
    /// Texto do botão que confirma.
    pub botao: String,
    pub perigo: bool,
    /// O que fazer se confirmar (código de quem abriu).
    pub id: u32,
    /// Só avisa: sem o "Cancelar".
    aviso: bool,
    hits: [Rect; 2],
    hover: Option<usize>,
}

impl Confirma {
    pub fn nova(id: u32, titulo: &str, texto: &str, botao: &str, perigo: bool) -> Confirma {
        Confirma { titulo: titulo.into(), texto: texto.into(), botao: botao.into(), perigo, id, aviso: false, hits: [Rect::default(); 2], hover: None }
    }

    /// Um recado com um botão só.
    pub fn aviso(titulo: &str, texto: &str) -> Confirma {
        Confirma { aviso: true, ..Confirma::nova(u32::MAX, titulo, texto, "Entendi", false) }
    }

    pub fn desenhar(&mut self, r: &mut Renderer, accent: Color) {
        let s = r.scale;
        let (tw, th) = (r.width as f32, r.height as f32);
        r.round_rect(Rect::new(0.0, 0.0, tw, th), 0.0, [0.0, 0.0, 0.0, 0.45]);
        let w = (400.0 * s).min(tw - 24.0 * s);
        let alt = r.layout_texto(&self.texto, w - 48.0 * s, 13.0 * s, false).map_or(0.0, |t| t.altura());
        let h = (alt + 128.0 * s).min(th - 24.0 * s);
        let q = Rect::new((tw - w) / 2.0, (th - h) / 2.0, w, h);
        r.shadow(&Shape { rect: q, top_r: 14.0 * s, bottom_r: 14.0 * s, ear_r: 0.0 }, 22.0 * s, 0.5);
        r.round_rect(q.inflate(s), 15.0 * s, LINHA);
        r.round_rect(q, 14.0 * s, FUNDO);
        r.text(&self.titulo, Rect::new(q.x + 24.0 * s, q.y + 18.0 * s, w - 48.0 * s, 24.0 * s), 15.5 * s, TEXTO, Align::Left, true);
        r.text_wrap_left(&self.texto, Rect::new(q.x + 24.0 * s, q.y + 50.0 * s, w - 48.0 * s, h - 112.0 * s), 13.0 * s, [0.8, 0.81, 0.85, 1.0], false);
        let bw = (r.text_width(&self.botao, 13.0 * s, true) + 36.0 * s).max(96.0 * s);
        let by = q.y + h - 50.0 * s;
        let sim = Rect::new(q.x + w - 20.0 * s - bw, by, bw, 32.0 * s);
        let nao = Rect::new(sim.x - 104.0 * s, by, 96.0 * s, 32.0 * s);
        let cor = if self.perigo { [0.8, 0.27, 0.27, 1.0] } else { accent };
        let nao = if self.aviso { Rect::default() } else { nao };
        if !self.aviso {
            r.round_rect(nao, 8.0 * s, if self.hover == Some(1) { [1.0, 1.0, 1.0, 0.13] } else { SOBRE });
            r.text("Cancelar", nao, 13.0 * s, TEXTO, Align::Center, false);
        }
        r.round_rect(sim, 8.0 * s, cor);
        if self.hover == Some(0) {
            r.round_rect(sim, 8.0 * s, SOBRE);
        }
        // fundo claro pede letra escura
        let claro = cor[0] * 0.299 + cor[1] * 0.587 + cor[2] * 0.114 > 0.6;
        r.text(&self.botao, sim, 13.0 * s, if claro { [0.08, 0.08, 0.1, 1.0] } else { [1.0; 4] }, Align::Center, true);
        self.hits = [sim, nao];
    }

    /// `Some(true)` confirmou, `Some(false)` cancelou, `None` continua aberta.
    pub fn evento(&mut self, e: &Evento, cx: &mut Cx) -> Option<bool> {
        let r = match *e {
            Evento::Mover { x, y } => {
                let h = self.hits.iter().position(|r| r.contains(x, y));
                if h != self.hover {
                    self.hover = h;
                    cx.redesenhar();
                }
                None
            }
            Evento::Apertar { x, y, botao: Botao::Esq, .. } => self.hits.iter().position(|r| r.contains(x, y)).map(|i| i == 0),
            Evento::Tecla { vk: vk::RETURN, repetida: false, .. } => Some(true),
            Evento::Tecla { vk: vk::ESCAPE, .. } => Some(false),
            _ => None,
        };
        if r.is_some() {
            cx.redesenhar();
        }
        r
    }
}

/// Seletor de arquivo (ou pasta) do sistema, pelo portal. Bloqueia: chame numa thread.
pub fn escolher_arquivo(titulo: &str, pasta: bool, comecar_em: Option<&std::path::Path>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut op = Opcoes::from([("directory", Value::from(pasta))]);
    if let Some(p) = comecar_em.filter(|p| p.is_dir()) {
        let mut b = p.as_os_str().as_bytes().to_vec();
        b.push(0);
        op.insert("current_folder", Value::from(b));
    }
    portal("OpenFile", titulo, op)
}

/// Seletor que só mostra os arquivos dos `padroes` ("*.png"). Bloqueia: chame numa thread.
pub fn escolher_tipo(titulo: &str, nome: &str, padroes: &[&str]) -> Option<PathBuf> {
    portal("OpenFile", titulo, Opcoes::from([("filters", filtro(nome, padroes))]))
}

/// "Salvar como", com o nome sugerido; o próprio seletor pergunta antes de substituir.
/// Bloqueia: chame numa thread.
pub fn salvar_arquivo(titulo: &str, sugestao: &str, nome: &str, padroes: &[&str]) -> Option<PathBuf> {
    portal("SaveFile", titulo, Opcoes::from([("current_name", Value::from(sugestao.to_string())), ("filters", filtro(nome, padroes))]))
}

type Opcoes = std::collections::HashMap<&'static str, Value<'static>>;

/// Um filtro do portal (`a(sa(us))`); 0 = padrão de nome.
fn filtro(nome: &str, padroes: &[&str]) -> Value<'static> {
    Value::from(vec![(nome.to_string(), padroes.iter().map(|p| (0u32, p.to_string())).collect::<Vec<_>>())])
}

fn portal(metodo: &str, titulo: &str, mut op: Opcoes) -> Option<PathBuf> {
    use std::collections::HashMap;
    use zbus::blocking::{Connection, Proxy};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue};
    let r = (|| -> zbus::Result<Option<PathBuf>> {
        let conn = Connection::session()?;
        let nome = "org.freedesktop.portal.Desktop";
        let ficha = format!("ilhota{}", std::process::id());
        // escuta antes de pedir: a resposta não pode chegar antes
        let quem = conn.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
        let pedido = Proxy::new(&conn, nome, format!("/org/freedesktop/portal/desktop/request/{quem}/{ficha}"), "org.freedesktop.portal.Request")?;
        let mut fim = pedido.receive_signal("Response")?;
        op.insert("handle_token", Value::from(ficha.clone()));
        let _: OwnedObjectPath = Proxy::new(&conn, nome, "/org/freedesktop/portal/desktop", "org.freedesktop.portal.FileChooser")?.call(metodo, &("", titulo, op))?;
        let Some(m) = fim.next() else { return Ok(None) };
        let (codigo, mut dados): (u32, HashMap<String, OwnedValue>) = m.body().deserialize()?;
        if codigo != 0 {
            return Ok(None); // cancelou
        }
        let uris: Vec<String> = dados.remove("uris").and_then(|v| v.try_into().ok()).unwrap_or_default();
        Ok(uris.first().and_then(|u| super::janelas::caminho_de(u)))
    })();
    r.unwrap_or_else(|e| {
        crate::log(&format!("seletor de arquivos: {e}"));
        None
    })
}
