//! Operações em andamento (cada uma na sua thread), a barra de progresso delas e as
//! perguntas por cima da janela. É aqui que excluir, colar, soltar e desfazer viram trabalho.

use super::operacoes::{self, Colisao, Controle, Escolha, Resultado};
use super::*;
use crate::linux::janelas::{vk, Botao, Conteudo, Evento};
use crate::render::{with_alpha, Align, Shape};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Instant;

type Depois = Box<dyn FnOnce(&mut Explorer, &mut Resultado) -> Option<String>>;

struct Trabalho {
    titulo: String,
    c: Arc<Controle>,
    fim: Arc<Mutex<Option<Resultado>>>,
    desde: Instant,
    depois: Depois,
}

/// O que a janela do Linux tem a mais.
#[derive(Default)]
pub struct Trabalhos {
    lista: Vec<Trabalho>,
    pub dialogo: Option<Dialogo>,
    pub props: Option<propriedades::Propriedades>,
    /// Pasta que vai receber o que a área de transferência responder.
    pub colar_em: Option<PathBuf>,
    /// Onde soltar cai: (área, pasta), a pasta do vazio da lista e a que está sob o arrasto.
    pub mapa: Vec<(Rect, PathBuf)>,
    pub vazio: Option<(Rect, PathBuf)>,
    pub sobre: Option<PathBuf>,
    /// Fecha a janela quando a última operação acabar.
    fechar: bool,
}

enum Quem {
    Aviso,
    Colisao(Arc<Controle>),
    Confirma(Box<dyn FnOnce(&mut Explorer)>),
}

/// Pergunta por cima da janela. Enter = primeiro botão, Esc = último.
pub struct Dialogo {
    titulo: String,
    texto: String,
    /// (texto, perigoso)
    botoes: Vec<(&'static str, bool)>,
    /// "Fazer o mesmo com os próximos".
    sempre: Option<bool>,
    quem: Quem,
    hits: Vec<Rect>,
    hover: Option<usize>,
}

const ESCOLHAS: [Escolha; 4] = [Escolha::Ambos, Escolha::Substituir, Escolha::Pular, Escolha::Cancelar];
const T_TRABALHO: usize = 21;
const PERIGO: Color = [0.8, 0.27, 0.27, 1.0];

impl Dialogo {
    fn novo(titulo: &str, texto: String, botoes: Vec<(&'static str, bool)>, quem: Quem) -> Dialogo {
        Dialogo { titulo: titulo.into(), texto, botoes, sempre: None, quem, hits: Vec::new(), hover: None }
    }

    fn colisao(k: &Colisao, c: Arc<Controle>) -> Dialogo {
        let descreve = |p: &Path| match p.symlink_metadata() {
            Ok(m) if m.is_dir() => format!("pasta, {}", data(&m)),
            Ok(m) if m.is_symlink() => format!("atalho, {}", data(&m)),
            Ok(m) => format!("{}, {}", fs::size_text(m.len()), data(&m)),
            Err(_) => "não existe mais".into(),
        };
        let nome = shell::display_name(&k.destino);
        let onde = k.destino.parent().map(shell::display_name).unwrap_or_default();
        let texto = format!("\"{nome}\" já está em {onde}.\n\nO que já está lá: {}\nO que vai chegar: {}\n\nSe substituir, o antigo vai para a Lixeira.", descreve(&k.destino), descreve(&k.origem));
        let mut d = Dialogo::novo("Já existe um item com esse nome", texto, vec![("Manter os dois", false), ("Substituir", true), ("Pular", false), ("Cancelar", false)], Quem::Colisao(c));
        d.sempre = Some(false);
        d
    }

    pub fn desenhar(&mut self, r: &mut Renderer, accent: Color) {
        let s = r.scale;
        let (tw, th) = (r.width as f32, r.height as f32);
        let (texto_c, linha, sobre) = ([0.94, 0.94, 0.96, 1.0], [1.0, 1.0, 1.0, 0.1], [1.0, 1.0, 1.0, 0.08]);
        r.round_rect(Rect::new(0.0, 0.0, tw, th), 0.0, [0.0, 0.0, 0.0, 0.45]);
        let w = (460.0 * s).min(tw - 24.0 * s);
        let alt = r.layout_texto(&self.texto, w - 48.0 * s, 13.0 * s, false).map_or(0.0, |t| t.altura());
        let extra = if self.sempre.is_some() { 34.0 * s } else { 0.0 };
        let h = (alt + 128.0 * s + extra).min(th - 24.0 * s);
        let q = Rect::new((tw - w) / 2.0, (th - h) / 2.0, w, h);
        r.shadow(&Shape { rect: q, top_r: 14.0 * s, bottom_r: 14.0 * s, ear_r: 0.0 }, 22.0 * s, 0.5);
        r.round_rect(q.inflate(s), 15.0 * s, linha);
        r.round_rect(q, 14.0 * s, [0.15, 0.155, 0.175, 1.0]);
        r.text(&self.titulo, Rect::new(q.x + 24.0 * s, q.y + 18.0 * s, w - 48.0 * s, 24.0 * s), 15.5 * s, texto_c, Align::Left, true);
        r.text_wrap_left(&self.texto, Rect::new(q.x + 24.0 * s, q.y + 50.0 * s, w - 48.0 * s, h - 112.0 * s - extra), 13.0 * s, [0.8, 0.81, 0.85, 1.0], false);
        self.hits.clear();
        let mut x = q.x + w - 20.0 * s;
        for (i, (t, perigo)) in self.botoes.iter().enumerate() {
            let bw = (r.text_width(t, 13.0 * s, i == 0) + 28.0 * s).max(84.0 * s);
            x -= bw;
            let b = Rect::new(x, q.y + h - 50.0 * s, bw, 32.0 * s);
            let cor = match (i, perigo) {
                (0, true) => PERIGO,
                (0, false) => accent,
                _ => sobre,
            };
            r.round_rect(b, 8.0 * s, cor);
            if self.hover == Some(i) {
                r.round_rect(b, 8.0 * s, sobre);
            }
            let claro = i == 0 && cor[0] * 0.299 + cor[1] * 0.587 + cor[2] * 0.114 > 0.6;
            let letra = if claro { [0.08, 0.08, 0.1, 1.0] } else if *perigo && i > 0 { [1.0, 0.55, 0.53, 1.0] } else { texto_c };
            r.text(t, b, 13.0 * s, letra, Align::Center, i == 0);
            self.hits.push(b);
            x -= 8.0 * s;
        }
        if let Some(on) = self.sempre {
            let l = Rect::new(q.x + 24.0 * s, q.y + h - 92.0 * s, w - 48.0 * s, 26.0 * s);
            let c = Rect::new(l.x, l.y + 4.0 * s, 18.0 * s, 18.0 * s);
            r.round_rect(c, 5.0 * s, if on { accent } else { [1.0, 1.0, 1.0, 0.16] });
            if on {
                r.icon(G_CHECK, c, 10.0 * s, [1.0; 4]);
            }
            r.text("Fazer o mesmo com os próximos", Rect::new(l.x + 28.0 * s, l.y, l.w - 28.0 * s, l.h), 13.0 * s, texto_c, Align::Left, false);
            self.hits.push(l);
        }
    }

    /// Botão escolhido.
    fn evento(&mut self, e: &Evento) -> Option<usize> {
        let em = |x, y| self.hits.iter().position(|r| r.contains(x, y));
        match *e {
            Evento::Mover { x, y } => self.hover = em(x, y),
            Evento::Apertar { x, y, botao: Botao::Esq, .. } => match em(x, y) {
                Some(i) if i < self.botoes.len() => return Some(i),
                Some(_) => self.sempre = self.sempre.map(|v| !v),
                None => {}
            },
            Evento::Tecla { vk: vk::RETURN, repetida: false, .. } => return Some(0),
            Evento::Tecla { vk: vk::ESCAPE, .. } => return Some(self.botoes.len() - 1),
            _ => {}
        }
        None
    }
}

fn data(m: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    fs::date_text((m.mtime() * 10_000_000 + 116_444_736_000_000_000).max(0) as u64)
}

impl Explorer {
    /// Faz `corpo` numa thread; `depois` roda na janela e devolve o texto da barra "Desfazer".
    fn rodar(&mut self, titulo: String, corpo: impl FnOnce(&Controle, &dyn Fn()) -> Resultado + Send + 'static, depois: impl FnOnce(&mut Explorer, &mut Resultado) -> Option<String> + 'static) {
        let (c, fim) = (Arc::new(Controle::default()), Arc::new(Mutex::new(None)));
        let (c2, f2, avisa) = (c.clone(), fim.clone(), self.avisador());
        let t = std::thread::Builder::new().name("explorer-operacao".into()).spawn(move || {
            let avisa = || avisa(WM_TRABALHO, 0);
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| corpo(&c2, &avisa)));
            *f2.lock().unwrap() = Some(r.unwrap_or_else(|_| Resultado { erros: vec!["a operação parou por um erro interno".into()], ..Default::default() }));
            avisa();
        });
        if let Err(e) = t {
            return self.aviso("Não deu para começar", fs::motivo(&e));
        }
        self.trabalhos.lista.push(Trabalho { titulo, c, fim, desde: Instant::now(), depois: Box::new(depois) });
        self.timer(T_TRABALHO, 200);
    }

    pub(super) fn aviso(&mut self, titulo: &str, texto: String) {
        // uma pergunta aberta não se perde: o aviso vai para o registro e para a barra de baixo
        if self.trabalhos.dialogo.is_some() {
            crate::log(&format!("explorador: {titulo}: {texto}"));
            self.error = Some(texto);
        } else {
            self.trabalhos.dialogo = Some(Dialogo::novo(titulo, texto, vec![("Entendi", false)], Quem::Aviso));
        }
        self.invalidate();
    }

    pub(super) fn confirmar(&mut self, titulo: &str, texto: String, botao: &'static str, sim: impl FnOnce(&mut Explorer) + 'static) {
        self.trabalhos.dialogo = Some(Dialogo::novo(titulo, texto, vec![(botao, true), ("Cancelar", false)], Quem::Confirma(Box::new(sim))));
        self.invalidate();
    }

    /// Um evento de mouse ou teclado com a pergunta aberta.
    pub(super) fn dialogo_evento(&mut self, e: &Evento) {
        self.invalidate();
        let Some(i) = self.trabalhos.dialogo.as_mut().and_then(|d| d.evento(e)) else { return };
        let Some(d) = self.trabalhos.dialogo.take() else { return };
        match d.quem {
            Quem::Aviso => {}
            Quem::Colisao(c) => c.responder(ESCOLHAS[i], d.sempre == Some(true)),
            Quem::Confirma(f) if i == 0 => f(self),
            Quem::Confirma(_) => {}
        }
        self.trabalho_andou(); // outra operação pode estar esperando uma resposta
    }

    /// Alguma operação acabou ou tem uma pergunta.
    pub(super) fn trabalho_andou(&mut self) {
        while let Some(i) = self.trabalhos.lista.iter().position(|t| t.fim.lock().unwrap().is_some()) {
            let t = self.trabalhos.lista.remove(i);
            let Some(mut r) = t.fim.lock().unwrap().take() else { continue };
            // a pergunta dela perdeu o sentido
            if matches!(&self.trabalhos.dialogo, Some(Dialogo { quem: Quem::Colisao(c), .. }) if Arc::ptr_eq(c, &t.c)) {
                self.trabalhos.dialogo = None;
            }
            let texto = (t.depois)(self, &mut r);
            self.rebuild_side();
            self.refresh();
            let feitos = r.movidos.len() + r.criados.len() + r.lixo.len();
            if let (Some(mut txt), true) = (texto, feitos > 0) {
                if r.cancelado {
                    txt += " antes de cancelar";
                }
                self.offer_undo(txt, UndoOp::Feito { movidos: r.movidos, criados: r.criados, lixo: r.lixo });
            }
            if !r.erros.is_empty() {
                for e in &r.erros {
                    crate::log(&format!("explorador: {}: {e}", t.titulo));
                }
                let mut txt = r.erros.iter().take(6).cloned().collect::<Vec<_>>().join("\n");
                if r.erros.len() > 6 {
                    txt += &format!("\ne mais {}", plural(r.erros.len() - 6, "erro", "erros"));
                }
                self.aviso(if feitos + r.apagados > 0 { "Nem tudo deu certo" } else { "Não deu certo" }, txt);
            }
        }
        if self.trabalhos.dialogo.is_none() {
            let aberta = self.trabalhos.lista.iter().find_map(|t| t.c.colisao().map(|k| Dialogo::colisao(&k, t.c.clone())));
            self.trabalhos.dialogo = aberta;
        }
        if self.trabalhos.fechar && self.trabalhos.lista.is_empty() {
            self.pedir_fechar();
        }
        self.invalidate();
    }

    /// `true` se é o timer daqui.
    pub(super) fn trabalho_timer(&mut self, id: usize) -> bool {
        if id == T_TRABALHO && !self.trabalhos.lista.is_empty() {
            self.timer(T_TRABALHO, 200);
            self.invalidate();
        }
        id == T_TRABALHO
    }

    pub(super) fn parar_trabalho(&mut self) {
        if let Some(t) = self.trabalhos.lista.first() {
            t.c.cancelar();
        }
    }

    /// Pode fechar a janela? Com algo em andamento, pergunta.
    pub(super) fn pode_fechar(&mut self) -> bool {
        if self.trabalhos.lista.is_empty() {
            return true;
        }
        self.trabalhos.dialogo = None;
        self.confirmar("Ainda há uma operação em andamento", "Se cancelar, o que já terminou fica como está e nada do original se perde.".into(), "Cancelar e fechar", |e| {
            e.trabalhos.fechar = true;
            e.trabalhos.lista.iter().for_each(|t| t.c.cancelar());
        });
        false
    }

    /// Barra de progresso, por cima da lista (acima da "Desfazer").
    pub(super) fn desenhar_trabalhos(&mut self) {
        let Some(t) = self.trabalhos.lista.first().filter(|t| t.desde.elapsed().as_millis() > 350) else { return };
        let s = self.s;
        let l = self.layout();
        let (feito, total) = (t.c.feito.load(Relaxed), t.c.total.load(Relaxed));
        let (item, itens) = (t.c.item.load(Relaxed), t.c.itens.load(Relaxed));
        let mut sub = Vec::new();
        if itens > 1 {
            sub.push(format!("{item} de {itens}"));
        }
        if total > 0 {
            sub.push(format!("{} de {}", fs::size_text(feito.min(total)), fs::size_text(total)));
        }
        if self.trabalhos.lista.len() > 1 {
            sub.push(format!("mais {} em andamento", self.trabalhos.lista.len() - 1));
        }
        let titulo = if t.c.cancelado() { "Cancelando…".to_string() } else { t.titulo.clone() };
        let frac = if total > 0 { (feito as f32 / total as f32).min(1.0) } else if itens > 0 { item.saturating_sub(1) as f32 / itens as f32 } else { 0.0 };
        let p = &self.pal;
        let (fg, dim, accent, line, raised) = (p.fg, p.dim, p.accent, p.line, p.raised);
        let bw = (l.list.w - 40.0 * s).min(560.0 * s);
        let bh = 58.0 * s;
        let sobe = if self.undo.is_some() { 54.0 * s } else { 0.0 };
        let b = Rect::new(l.list.x + (l.list.w - bw) / 2.0, l.list.y + l.list.h - bh - 14.0 * s - sobe, bw, bh);
        let r = &mut self.r;
        r.round_rect(b.inflate(s), 12.0 * s, line);
        r.round_rect(b, 11.0 * s, raised);
        let c = Rect::new(b.x + b.w - 98.0 * s, b.y + 10.0 * s, 86.0 * s, 30.0 * s);
        let tw = c.x - b.x - 28.0 * s;
        r.text(&titulo, Rect::new(b.x + 16.0 * s, b.y + 7.0 * s, tw, 20.0 * s), 12.5 * s, fg, Align::Left, true);
        r.text(&sub.join("  ·  "), Rect::new(b.x + 16.0 * s, b.y + 26.0 * s, tw, 18.0 * s), 11.5 * s, dim, Align::Left, false);
        r.round_rect(c, 8.0 * s, if self.hover == Some(Hit::Parar) { [1.0, 1.0, 1.0, 0.16] } else { [1.0, 1.0, 1.0, 0.08] });
        r.text("Cancelar", c, 12.5 * s, fg, Align::Center, false);
        let t = Rect::new(b.x + 16.0 * s, b.y + bh - 9.0 * s, b.w - 32.0 * s, 4.0 * s);
        r.round_rect(t, 2.0 * s, with_alpha(fg, 0.12));
        r.round_rect(Rect::new(t.x, t.y, (t.w * frac).max(t.h), t.h), 2.0 * s, accent);
        self.hits.push((c, Hit::Parar));
    }

    // ---------- as operações ----------

    /// Copia ou move para `dest`, perguntando nas colisões; dá para desfazer.
    pub(super) fn transferir(&mut self, itens: Vec<PathBuf>, dest: PathBuf, mover: bool, da_cesta: bool) {
        if itens.is_empty() {
            return;
        }
        if lixeira::base_de(&dest).is_some() {
            if mover {
                return self.para_lixeira(itens, None);
            }
            return self.aviso("A Lixeira não recebe cópias", "Use Excluir para mandar um item para a Lixeira.".into());
        }
        let titulo = format!("{} {} para {}", if mover { "Movendo" } else { "Copiando" }, plural(itens.len(), "item", "itens"), shell::display_name(&dest));
        let para = if self.path.as_ref() == Some(&dest) { "para cá".to_string() } else { format!("para {}", shell::display_name(&dest)) };
        self.rodar(
            titulo,
            move |c, avisa| operacoes::transferir(&itens, &dest, mover, c, &mut |k| c.perguntar(k, avisa)),
            move |e, r| {
                r.movidos.iter().for_each(|(_, de)| lixeira::esquecer(de));
                if da_cesta {
                    // tira da cesta só o que foi feito: o que falhou continua lá
                    basket_remove(&r.origens);
                    e.refresh_caches();
                }
                let (m, k) = (r.movidos.len(), r.criados.len());
                Some(if mover { format!("{} {para}", plural(m + k, "item movido", "itens movidos")) } else { format!("{} {para}", plural(k, "item copiado", "itens copiados")) })
            },
        );
    }

    pub(super) fn para_lixeira(&mut self, itens: Vec<PathBuf>, liberados: Option<Vec<(PathBuf, u64)>>) {
        self.rodar(
            format!("Mandando {} para a Lixeira", plural(itens.len(), "item", "itens")),
            move |c, _| por_item(&itens, c, |p, r| lixeira::jogar(p).map(|l| r.lixo.push(l))),
            move |_, r| {
                let n = r.lixo.len();
                let mut t = match &r.lixo[..] {
                    [l] => format!("\"{}\" foi para a Lixeira", shell::display_name(&l.de)),
                    _ => format!("{} foram para a Lixeira", plural(n, "item", "itens")),
                };
                if let Some(v) = liberados {
                    let b = v.iter().filter(|(p, _)| r.lixo.iter().any(|l| l.de == *p)).map(|(_, b)| b).sum();
                    t += &format!(" ({})", fs::size_text(b));
                }
                Some(t)
            },
        );
    }

    /// Pergunta e apaga sem volta (na Lixeira, o item e a anotação dele).
    pub(super) fn apagar_de_vez(&mut self, itens: Vec<PathBuf>) {
        if itens.is_empty() {
            return;
        }
        let quem = match &itens[..] {
            [p] => format!("\"{}\"", lixeira::origem(p).as_deref().map(shell::display_name).unwrap_or_else(|_| shell::display_name(p))),
            _ => plural(itens.len(), "item", "itens"),
        };
        self.confirmar("Apagar de vez?", format!("{quem} não vai para a Lixeira e não dá para desfazer."), "Apagar", move |e| e.apagar_ja(itens));
    }

    fn apagar_ja(&mut self, itens: Vec<PathBuf>) {
        self.rodar(
            format!("Apagando {}", plural(itens.len(), "item", "itens")),
            move |c, _| {
                if itens.iter().any(|p| lixeira::base_de(p).is_some()) {
                    por_item(&itens, c, |p, r| lixeira::apagar(p).map(|()| r.apagados += 1))
                } else {
                    operacoes::apagar(&itens, c)
                }
            },
            |_, _| None,
        );
    }

    pub(super) fn esvaziar_lixeira(&mut self) {
        let itens = lixeira::itens();
        if itens.is_empty() {
            return self.aviso("A Lixeira já está vazia", "Não há nada para apagar.".into());
        }
        self.confirmar("Esvaziar a Lixeira?", format!("{} de todas as unidades serão apagados de vez. Não dá para desfazer.", plural(itens.len(), "item", "itens")), "Esvaziar", move |e| e.apagar_ja(itens));
    }

    pub(super) fn restaurar(&mut self, itens: Vec<PathBuf>) {
        self.rodar(
            format!("Restaurando {}", plural(itens.len(), "item", "itens")),
            move |c, _| por_item(&itens, c, |p, r| lixeira::restaurar(p).map(|d| r.origens.push(d))),
            |e, r| {
                if !r.origens.is_empty() {
                    let t = match &r.origens[..] {
                        [p] => format!("\"{}\" voltou para {}", shell::display_name(p), p.parent().map(shell::display_name).unwrap_or_default()),
                        v => format!("{} voltaram para o lugar", plural(v.len(), "item", "itens")),
                    };
                    e.offer_undo(t, UndoOp::Info);
                }
                None
            },
        );
    }

    pub(super) fn converter(&mut self, itens: Vec<PathBuf>, png: bool) {
        self.rodar(
            "Convertendo imagens".into(),
            move |c, _| por_item(&itens, c, |p, r| batch::convert_image(p, png).map(|o| r.criados.push(o))),
            |_, r| Some(plural(r.criados.len(), "imagem convertida", "imagens convertidas")),
        );
    }

    /// Unidade ligada e não montada: monta e entra nela. `false`: `p` não é uma dessas.
    pub(super) fn montar(&mut self, p: &Path) -> bool {
        let Some(obj) = unidades::solta(p) else { return false };
        self.rodar(
            "Montando a unidade".into(),
            move |_, _| match unidades::montar(&obj) {
                Ok(d) => Resultado { origens: vec![d], ..Default::default() },
                Err(e) => Resultado { erros: vec![format!("Não montou: {e}")], ..Default::default() },
            },
            |e, r| {
                if let Some(d) = r.origens.pop() {
                    e.navigate(Some(d), true);
                }
                None
            },
        );
        true
    }

    pub(super) fn desmontar(&mut self, p: PathBuf) {
        // a própria janela não pode segurar a unidade
        if self.path.as_ref().is_some_and(|x| x.starts_with(&p)) {
            self.navigate(None, true);
        }
        let nome = shell::display_name(&p);
        self.rodar(
            format!("Desmontando {nome}"),
            move |_, _| {
                std::thread::sleep(std::time::Duration::from_millis(200)); // o vigia solta a pasta
                Resultado { erros: unidades::desmontar(&p).err().map(|e| format!("Não desmontou: {e}")).into_iter().collect(), ..Default::default() }
            },
            move |e, r| {
                if r.erros.is_empty() {
                    e.offer_undo(format!("{nome} já pode ser retirada"), UndoOp::Info);
                }
                None
            },
        );
    }

    // ---------- o que a parte comum chama ----------

    /// Delete: vai para a Lixeira e dá para desfazer. Dentro da Lixeira, apaga de vez.
    pub(super) fn delete_selected(&mut self) {
        let itens = self.selected_paths();
        if itens.is_empty() {
            return;
        }
        if itens.iter().any(|p| lixeira::base_de(p).is_some()) { self.apagar_de_vez(itens) } else { self.para_lixeira(itens, None) }
    }

    pub(super) fn cleanup_now(&mut self) {
        let Some((itens, _)) = self.cleanup.take() else { return };
        self.para_lixeira(itens.iter().map(|(p, _)| p.clone()).collect(), Some(itens));
    }

    pub(super) fn verb(&mut self, verbo: &str, _: bool) {
        let itens = self.selected_paths();
        if itens.is_empty() || self.path.is_none() {
            return;
        }
        match verbo {
            "copy" | "cut" => self.copiar(Conteudo { arquivos: itens, recortar: verbo == "cut", ..Default::default() }),
            "delete" => self.apagar_de_vez(itens),
            _ => {}
        }
    }

    /// Ctrl+V: a resposta chega em `colou`.
    pub(super) fn paste(&mut self) {
        self.trabalhos.colar_em = self.path.clone();
        if self.trabalhos.colar_em.is_some() {
            self.pedir_colar();
        }
    }

    pub(super) fn colou(&mut self, c: Conteudo) {
        match self.trabalhos.colar_em.take() {
            Some(dest) => self.receber(c, dest),
            // Ctrl+V num campo de texto
            None => {
                let t = c.texto.unwrap_or_default();
                t.chars().filter(|c| !c.is_control()).for_each(|c| self.char_in(c as u32));
            }
        }
    }

    /// Arquivos são copiados ou movidos; imagem e texto viram um arquivo novo.
    pub(super) fn receber(&mut self, c: Conteudo, dest: PathBuf) {
        if !c.arquivos.is_empty() {
            return self.transferir(c.arquivos, dest, c.recortar, false);
        }
        let (nome, b) = match (c.png, c.texto) {
            (Some(p), _) => ("Imagem colada.png", p),
            (_, Some(t)) => ("Texto colado.txt", t.into_bytes()),
            _ => return,
        };
        if lixeira::base_de(&dest).is_none() {
            self.criar_arquivo(&dest, nome, &b);
        }
    }

    pub(super) fn criar_arquivo(&mut self, dir: &Path, nome: &str, b: &[u8]) {
        let p = batch::unique(dir.join(nome));
        match miniaturas::novo_arquivo(&p, b) {
            Ok(()) => {
                self.end_deep();
                self.refresh();
                self.offer_undo(format!("Criado {}", shell::display_name(&p)), UndoOp::Created(vec![p.clone()]));
                if let Some(i) = self.view.iter().position(|&k| self.all[k].path == p) {
                    self.set_single(i);
                    self.begin_rename();
                }
            }
            Err(e) => self.aviso("Não deu para criar o arquivo", fs::motivo(&e)),
        }
    }

    pub(super) fn basket_drop(&mut self, mv: bool) {
        let Some(dest) = self.path.clone() else { return };
        let itens: Vec<PathBuf> = basket().into_iter().filter(|p| p.parent() != Some(&dest)).collect();
        self.transferir(itens, dest, mv, true);
    }

    pub(super) fn do_undo(&mut self) {
        let Some((_, op, _)) = self.undo.take() else { return };
        self.parar_timer(T_UNDO);
        let (movidos, criados, lixo) = match op {
            UndoOp::Info => return,
            UndoOp::Renamed(pares) => {
                let n = batch::rename_pairs(&pares).len();
                self.refresh();
                if n != pares.len() {
                    self.aviso("Não deu para desfazer tudo", format!("{} ficaram com o nome novo.", plural(pares.len() - n, "item", "itens")));
                }
                return;
            }
            UndoOp::Created(v) => (Vec::new(), v, Vec::new()),
            UndoOp::Feito { movidos, criados, lixo } => (movidos, criados, lixo),
        };
        self.rodar("Desfazendo".into(), move |c, _| desfazer(&movidos, &criados, &lixo, c), |_, _| None);
    }
}

/// O que foi criado vai para a Lixeira, o movido volta e o que saiu da Lixeira retorna.
fn desfazer(movidos: &[(PathBuf, PathBuf)], criados: &[PathBuf], lixo: &[lixeira::Lixo], c: &Controle) -> Resultado {
    let mut r = Resultado::default();
    let nome = |p: &Path| shell::display_name(p);
    for p in criados.iter().rev() {
        if let Err(e) = lixeira::jogar(p) {
            r.erros.push(format!("{}: {e}", nome(p)));
        }
    }
    for (agora, antes) in movidos.iter().rev() {
        if let Err(e) = operacoes::mover_para(agora, antes, c) {
            r.erros.push(format!("{}: {e}", nome(antes)));
        }
    }
    for l in lixo.iter().rev() {
        if let Err(e) = lixeira::restaurar(&l.arquivo) {
            r.erros.push(format!("{}: {e}", nome(&l.de)));
        }
    }
    r.cancelado = c.cancelado();
    r
}

fn por_item(itens: &[PathBuf], c: &Controle, mut f: impl FnMut(&Path, &mut Resultado) -> Result<(), String>) -> Resultado {
    let mut r = Resultado::default();
    c.itens.store(itens.len(), Relaxed);
    for (i, p) in itens.iter().enumerate() {
        if c.cancelado() {
            break;
        }
        c.item.store(i + 1, Relaxed);
        if let Err(e) = f(p, &mut r) {
            r.erros.push(format!("{}: {e}", shell::display_name(p)));
        }
    }
    r.cancelado = c.cancelado();
    r
}

#[cfg(test)]
mod testes {
    use super::super::operacoes::testes::{ler, Temp};
    use super::*;

    #[test]
    fn desfazer_volta_tudo_inclusive_o_substituido() {
        let (a, b) = (Temp::nova("desf-a", false), Temp::nova("desf-b", false));
        let (x, y) = (a.com("x", "novo"), a.com("y", "y"));
        b.com("x", "antigo");
        let c = Controle::default();
        let r = operacoes::transferir(&[x.clone(), y.clone()], &b.0, true, &c, &mut |_| Escolha::Substituir);
        assert_eq!((ler(b.0.join("x")), fs::existe(&x)), ("novo".into(), false));
        let r = desfazer(&r.movidos, &r.criados, &r.lixo, &c);
        assert!(r.erros.is_empty(), "{:?}", r.erros);
        assert_eq!((ler(&x), ler(&y), ler(b.0.join("x"))), ("novo".into(), "y".into(), "antigo".into()));
        assert!(!fs::existe(&b.0.join("y")));
        // copiar por cima e desfazer
        let r = operacoes::transferir(&[x.clone()], &b.0, false, &c, &mut |_| Escolha::Substituir);
        desfazer(&r.movidos, &r.criados, &r.lixo, &c);
        assert_eq!((ler(&x), ler(b.0.join("x"))), ("novo".into(), "antigo".into()));
    }
}
