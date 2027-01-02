//! Janela do explorador no Linux: entrega os eventos para a parte comum, mostra os menus
//! e cuida do arrasto, da seleção por retângulo e da área de transferência.

use super::icones_linux::{carregador, Entrega};
use super::*;
use crate::linux::janelas::{self, Botao, Conteudo, Cursor, Cx, Evento, Janela, Mods, Opcoes, Tipo};
use crate::linux::menu::{Item, Menu, Resposta};
use crate::linux::{programas, terminal};
use crate::render::with_alpha;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Mutex;

pub(super) use crate::platform::WM_APP;

pub(super) const WM_TRABALHO: u32 = WM_APP + 60;
/// Unidade montada, desmontada, ligada ou tirada.
pub(super) const WM_UNIDADES: u32 = WM_APP + 61;
/// O UDisks2 respondeu: só refaz a lista.
const WM_SOLTAS: u32 = WM_APP + 62;
const WM_ICONE: u32 = WM_APP + 63;
/// Há uma pasta para abrir em `ABRIR`.
const WM_ABRIR: u32 = WM_APP + 64;
const WM_ERRO: u32 = WM_APP + 65;
const T_FAIXA: usize = 30;
const T_ERRO: usize = 31;

const CHAVE: &str = "explorador";

/// As teclas com os nomes do Windows, para dividir a entrada com ele.
pub(super) struct Vk(pub u16);
macro_rules! teclas {
    ($($n:ident = $v:expr),*) => { $(pub(super) const $n: Vk = Vk($v as u16);)* };
}
use crate::linux::janelas::vk;
teclas!(VK_LEFT = vk::LEFT, VK_RIGHT = vk::RIGHT, VK_UP = vk::UP, VK_DOWN = vk::DOWN, VK_RETURN = vk::RETURN, VK_HOME = vk::HOME, VK_END = vk::END, VK_DELETE = vk::DELETE, VK_NEXT = vk::NEXT, VK_PRIOR = vk::PRIOR, VK_BACK = vk::BACK, VK_F5 = vk::F1 + 4, VK_F2 = vk::F1 + 1, VK_SPACE = vk::SPACE, VK_ESCAPE = vk::ESCAPE, VK_TAB = vk::TAB);

pub(super) struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

enum Pedido {
    Timer(usize, Option<u32>),
    Fechar,
    Titulo(String),
    Maximizar,
    Minimizar,
    Copiar(Conteudo),
    Colar,
}

/// O que o explorador sabe da janela e os pedidos dele, cumpridos no fim de cada evento.
#[derive(Default)]
pub(super) struct Elo {
    chave: String,
    mods: Cell<Mods>,
    maximizada: Cell<bool>,
    sujo: Cell<bool>,
    fila: RefCell<Vec<Pedido>>,
}
#[allow(clippy::upper_case_acronyms)]
pub(super) type HWND = Elo;

impl Explorer {
    fn pede(&self, p: Pedido) {
        self.hwnd.fila.borrow_mut().push(p);
    }

    /// Avisa daqui a `ms` (uma vez).
    pub(super) fn timer(&self, id: usize, ms: u32) {
        self.pede(Pedido::Timer(id, Some(ms)));
    }

    pub(super) fn parar_timer(&self, id: usize) {
        self.pede(Pedido::Timer(id, None));
    }

    pub(super) fn ctrl_shift(&self) -> (bool, bool) {
        let m = self.hwnd.mods.get();
        (m.ctrl, m.shift)
    }

    pub(super) fn maximizada(&self) -> bool {
        self.hwnd.maximizada.get()
    }

    pub(super) fn invalidate(&self) {
        self.hwnd.sujo.set(true);
    }

    pub(super) fn pedir_fechar(&self) {
        self.pede(Pedido::Fechar);
    }

    pub(super) fn texto_da_barra(&self, t: &str) {
        self.pede(Pedido::Titulo(t.into()));
    }

    pub(super) fn copiar(&self, c: Conteudo) {
        self.pede(Pedido::Copiar(c));
    }

    pub(super) fn pedir_colar(&self) {
        self.pede(Pedido::Colar);
    }

    /// Manda (mensagem, número) para esta janela, de qualquer thread. Se ela já fechou, se perde.
    pub(super) fn avisador(&self) -> impl Fn(u32, usize) + Send + 'static {
        let chave = self.hwnd.chave.clone();
        move |msg, wp| janelas::avisar(&chave, msg, wp, 0)
    }

    pub(super) fn win_action(&mut self, h: Hit) {
        match h {
            Hit::WinMin => self.pede(Pedido::Minimizar),
            Hit::WinMax => self.pede(Pedido::Maximizar),
            Hit::WinClose => self.pedir_fechar(),
            _ => return,
        }
        self.hover = None;
        self.invalidate();
    }

    pub(super) fn propriedades(&mut self, p: &Path) {
        let avisa = self.avisador();
        match propriedades::Propriedades::novo(p, move || avisa(WM_SIZES, 0)) {
            Ok(j) => self.trabalhos.props = Some(j),
            Err(e) => self.aviso("Não deu para ler as propriedades", e),
        }
        self.invalidate();
    }

    pub(super) fn previa_do_sistema(&self, _: &Entry) -> Option<shell::Preview> {
        None
    }

    pub(super) fn publicar_alvos(&mut self, mapa: Vec<(Rect, PathBuf)>, vazio: Option<(Rect, PathBuf)>) {
        (self.trabalhos.mapa, self.trabalhos.vazio) = (mapa, vazio);
    }

    pub(super) fn alvo_do_arrasto(&self) -> Option<PathBuf> {
        self.trabalhos.sobre.clone()
    }

    /// Pasta que recebe o que for solto neste ponto.
    fn alvo_em(&self, x: f32, y: f32) -> Option<PathBuf> {
        let t = &self.trabalhos;
        t.mapa.iter().rev().chain(&t.vazio).find(|(r, _)| r.contains(x, y)).map(|(_, p)| p.clone()).filter(|p| unidades::solta(p).is_none())
    }

    fn icone_chegou(&mut self, r: icones::Resposta) {
        if !self.icones.chegou(&r) {
            return; // de uma pasta anterior
        }
        if let Some((ext, ty)) = r.tipo {
            self.types.entry(ext).or_insert(ty);
        }
        match r.img {
            Some(p) => self.r.add_pixmap(&r.chave, p),
            None => {
                self.r.add_marker(&r.chave); // não tem: não pede de novo
                if matches!(&self.preview_kind, PreviewKind::Thumb(k) if *k == r.chave) {
                    self.preview_kind = PreviewKind::None;
                }
            }
        }
        self.invalidate();
    }

    /// Lugar do item `i` no conteúdo (sem a rolagem).
    fn lugar(&self, l: &Layout, i: usize) -> Rect {
        let s = self.s;
        let (rh, per) = self.row_metrics(l);
        if !self.grid() {
            return Rect::new(l.content.x, self.row_top(i, rh, per), l.content.w, rh);
        }
        let (y, c) = self.grid_groups(l).and_then(|g| g.pos(i)).unwrap_or((6.0 * s + (i / per) as f32 * rh, i % per));
        let tw = (l.list.w - 16.0 * s) / per as f32;
        // só o miolo do cartão: passar raspando não seleciona
        Rect::new(l.list.x + 8.0 * s + c as f32 * tw + 10.0 * s, y + 10.0 * s, tw - 20.0 * s, rh - 24.0 * s)
    }
}

pub(super) fn basket_notify() {
    for c in ABERTAS.lock().unwrap().iter() {
        janelas::avisar(c, WM_CACHES, 0, 0);
    }
}

// ---------- abrir ----------

/// Janelas abertas, a usada por último no fim.
static ABERTAS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// A última está com o foco?
static ATIVA: AtomicBool = AtomicBool::new(false);
/// Pasta (e item) que a janela `chave` deve abrir.
static ABRIR: Mutex<Vec<(String, PathBuf, Option<PathBuf>)>> = Mutex::new(Vec::new());
static ERROS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Um arrasto que saiu de uma janela nossa está no ar.
static ARRASTANDO: AtomicBool = AtomicBool::new(false);

fn abrir_janela(chave: String, accent: Color) {
    let o = Opcoes { chave: chave.clone(), titulo: "Explorador".into(), largura: 1180, altura: 720, min: (640, 520), tipo: Tipo::SemBorda, fonte: String::new() };
    janelas::abrir(o, move |cx| {
        ABERTAS.lock().unwrap().push(chave.clone());
        Box::new(Tela::nova(chave, accent, cx))
    });
}

fn frente() -> Option<String> {
    ABERTAS.lock().unwrap().iter().rev().find(|c| janelas::aberta(c)).cloned()
}

/// Outra janela, na mesma pasta (F3).
pub fn abrir_nova() {
    let chave = (1..).map(|n| if n == 1 { CHAVE.into() } else { format!("{CHAVE}-{n}") }).find(|c| !janelas::aberta(c)).unwrap_or_default();
    abrir_janela(chave, *ACCENT.lock().unwrap());
}

/// Atalho: abre; na frente, fecha; atrás, traz para a frente.
#[allow(dead_code)] // a ilha chama
pub fn toggle(accent: Color) {
    match frente() {
        Some(c) if ATIVA.load(Relaxed) => janelas::fechar(&c),
        c => abrir_janela(c.unwrap_or_else(|| CHAVE.into()), accent),
    }
}

/// Botão da dock: traz para a frente, ou abre na última pasta.
#[allow(dead_code)]
pub fn show() {
    abrir_janela(frente().unwrap_or_else(|| CHAVE.into()), *ACCENT.lock().unwrap());
}

#[allow(dead_code)]
pub fn is_open() -> bool {
    frente().is_some()
}

#[allow(dead_code)]
pub fn set_phone(h: Option<crate::phone::Handle>) {
    if let Ok(mut p) = PHONE.lock() {
        *p = h;
    }
    PHONE_GEN.fetch_add(1, Relaxed);
}

/// Abre a pasta (com o arquivo selecionado) aqui, ou no programa padrão se a opção estiver desligada.
#[allow(dead_code)]
pub fn open_folder(folder: &Path, select: Option<&Path>) {
    if !OWN.load(Relaxed) {
        return crate::platform::open(&folder.display().to_string());
    }
    open_at(*ACCENT.lock().unwrap(), folder, select);
}

/// Abre nesta pasta (e com este arquivo selecionado). Já aberto: navega e traz para a frente.
pub fn open_at(accent: Color, folder: &Path, select: Option<&Path>) {
    let chave = frente().unwrap_or_else(|| CHAVE.into());
    ABRIR.lock().unwrap().push((chave.clone(), folder.to_path_buf(), select.map(Path::to_path_buf)));
    abrir_janela(chave.clone(), accent);
    janelas::avisar(&chave, WM_ABRIR, 0, 0);
}

/// Erro que apareceu fora da janela (abrir um arquivo): mostra na da frente.
pub(super) fn avisar_erro(t: String) {
    crate::log(&format!("explorador: {t}"));
    ERROS.lock().unwrap().push(t);
    if let Some(c) = frente() {
        janelas::avisar(&c, WM_ERRO, 0, 0);
    }
}

// ---------- a janela ----------

/// Seleção por retângulo: os cantos no conteúdo e o que já estava selecionado.
struct Faixa {
    de: (f32, f32),
    ate: (f32, f32),
    antes: BTreeSet<usize>,
}

/// De quem é o menu aberto.
#[derive(Default)]
struct Alvo {
    pasta: PathBuf,
    itens: Vec<PathBuf>,
    programas: Vec<programas::Programa>,
}

struct Tela {
    e: Explorer,
    entrega: Entrega,
    menu: Option<(Menu, Alvo)>,
    faixa: Option<Faixa>,
    /// Botão esquerdo apertado e onde está o mouse.
    apertado: bool,
    mouse: (f32, f32),
    erro_visto: Option<String>,
}

// ids do menu
const ABRIR_ITEM: u32 = 1;
const NOVA_ABA: u32 = 2;
const TERMINAL: u32 = 3;
const RECORTAR: u32 = 4;
const COPIAR: u32 = 5;
const CAMINHO: u32 = 6;
const RENOMEAR: u32 = 7;
const EXCLUIR: u32 = 8;
const PROPRIEDADES: u32 = 9;
const EXECUTAR: u32 = 10;
const COLAR: u32 = 11;
const NOVA_PASTA: u32 = 12;
const NOVO_ARQUIVO: u32 = 13;
const TUDO: u32 = 14;
const OCULTOS: u32 = 15;
const ATUALIZAR: u32 = 16;
const RESTAURAR: u32 = 17;
const APAGAR: u32 = 18;
const ESVAZIAR: u32 = 19;
const DESMONTAR: u32 = 20;
const ORDEM: u32 = 50;
const CRESCENTE: u32 = 60;
const DECRESCENTE: u32 = 61;
const MOVER_CA: u32 = 70;
const COPIAR_CA: u32 = 71;
const LINK_CA: u32 = 72;
const PROGRAMA: u32 = 100;
const CHAVES: [(SortKey, &str); 4] = [(SortKey::Name, "Nome"), (SortKey::Modified, "Data de modificação"), (SortKey::Type, "Tipo"), (SortKey::Size, "Tamanho")];

impl Tela {
    fn nova(chave: String, accent: Color, cx: &Cx) -> Tela {
        // a tela é emprestada na hora de desenhar (`troca_tela`): aqui basta 1 ponto
        let mut r = Renderer::new(1, 1, cx.s, "").expect("1x1");
        (r.width, r.height) = (cx.w as i32, cx.h as i32);
        let entrega = Entrega::default();
        let c = chave.clone();
        // fora do literal: ali a trava ficaria presa até o fim dele
        let ordem = *LAST_SORT.lock().unwrap();
        let mut e = Explorer {
            pick: None,
            pick_name: String::new(),
            text_all: false,
            hwnd: Elo { chave, ..Default::default() },
            r,
            pal: Pal::new(accent),
            s: cx.s,
            path: None,
            back: Vec::new(),
            fwd: Vec::new(),
            tabs: vec![TabState::default()],
            active: 0,
            all: Vec::new(),
            view: Vec::new(),
            drives: Vec::new(),
            sort: ordem.map_or(SortKey::Modified, |s| s.0),
            desc: ordem.is_none_or(|s| s.1),
            show_hidden: false,
            mode: LAST_MODE.lock().unwrap().unwrap_or(ViewMode::List),
            types: HashMap::new(),
            sel: None,
            multi: BTreeSet::new(),
            anchor: None,
            scroll: 0.0,
            side_scroll: 0.0,
            hover: None,
            hits: Vec::new(),
            press: None,
            edit: None,
            text: String::new(),
            caret: 0,
            search: String::new(),
            filtros: Vec::new(),
            painel_filtros: false,
            subpastas: false,
            etiqueta_saiu: None,
            show_preview: true,
            preview: None,
            preview_path: None,
            preview_kind: PreviewKind::Nothing,
            error: None,
            digitado: None,
            pasta_ruim: None,
            lendo: None,
            procura: None,
            cesta_vai: None,
            espiando: None,
            onedrive_roots: Vec::new(),
            side: Default::default(),
            watch_stop: 0,
            watch_gen: 0,
            icones: carregador(entrega.clone(), move || janelas::avisar(&c, WM_ICONE, 0, 0)),
            deep: None,
            pinned_quick: Vec::new(),
            look: false,
            side_od: Vec::new(),
            side_drives: Vec::new(),
            tab_drag: None,
            groups: Vec::new(),
            sizes_job: None,
            sizes_dirs: Vec::new(),
            mapa: false,
            mapa_lugares: Vec::new(),
            lembra: false,
            undo: None,
            arquivo: None,
            cleanup: None,
            crumb_paths: Vec::new(),
            sort_btn: Rect::default(),
            win_press: None,
            basket: basket_raw(),
            phones_gen: PHONE_GEN.load(Relaxed),
            phones: phones(),
            trabalhos: Default::default(),
        };
        e.build_side(&[]);
        let avisa = e.avisador();
        unidades::procurar(move || avisa(WM_SOLTAS, 0));
        // o menu "Abrir com" já encontra a lista de programas pronta
        let _ = std::thread::Builder::new().name("programas".into()).spawn(|| drop(programas::todos()));
        let mut t = Tela { e, entrega, menu: None, faixa: None, apertado: false, mouse: (0.0, 0.0), erro_visto: None };
        if !t.abrir_pedida() {
            // com outra janela aberta (F3), esta é só mais uma
            if ABERTAS.lock().unwrap().len() > 1 {
                let p = LAST_PATH.lock().unwrap().clone().or_else(fs::casa);
                t.e.navigate(p, false);
            } else {
                let salvas = super::navegar::abas_salvas();
                let p = salvas.as_ref().map_or_else(|| LAST_PATH.lock().unwrap().clone().or_else(fs::casa), |(t, i)| t[*i].clone());
                t.e.navigate(p, false);
                t.e.com_abas(salvas);
            }
        }
        t
    }

    /// Vai para a pasta pedida por `open_at`, se houver.
    fn abrir_pedida(&mut self) -> bool {
        let mut g = ABRIR.lock().unwrap();
        let Some(i) = g.iter().rposition(|p| p.0 == self.e.hwnd.chave) else { return false };
        let (_, pasta, item) = g.swap_remove(i);
        g.retain(|p| p.0 != self.e.hwnd.chave);
        drop(g);
        let e = &mut self.e;
        e.navigate(Some(pasta), e.path.is_some());
        if let Some(p) = item {
            if p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                e.show_hidden = true;
                e.resort();
            }
            e.quando_listar(Depois { foco: Some(p), ..Default::default() });
        }
        true
    }

    /// Cumpre o que o explorador pediu durante o evento.
    fn cumpre(&mut self, cx: &mut Cx) {
        if self.e.error != self.erro_visto {
            self.erro_visto = self.e.error.clone();
            if self.e.error.is_some() {
                self.e.timer(T_ERRO, 8000);
                self.e.invalidate();
            }
        }
        for p in self.e.hwnd.fila.take() {
            match p {
                Pedido::Timer(id, Some(ms)) => cx.timer(id as u32, ms),
                Pedido::Timer(id, None) => cx.parar_timer(id as u32),
                Pedido::Fechar => cx.fechar(),
                Pedido::Titulo(t) => cx.titulo(&t),
                Pedido::Maximizar => cx.maximizar(),
                Pedido::Minimizar => cx.minimizar(),
                Pedido::Copiar(c) => cx.copiar(c),
                Pedido::Colar => cx.colar(),
            }
        }
        if self.e.hwnd.sujo.take() {
            cx.redesenhar();
        }
    }

    // ---------- mouse ----------

    fn apertou(&mut self, x: f32, y: f32, cliques: u8, cx: &mut Cx) {
        let h = self.e.hit(x, y);
        if h.is_none() && y < TABS_H * self.e.s {
            // vazio da faixa das abas: é a barra de título
            return if cliques == 2 { cx.maximizar() } else { cx.mover() };
        }
        if cliques == 2 && self.e.sobra_de_etiqueta() {
            return;
        }
        self.apertado = true;
        if cliques == 2 && matches!(h, Some(Hit::Row(_) | Hit::Drive(_) | Hit::PeekItem(_))) {
            return self.e.double_click(x, y);
        }
        let (ctrl, shift) = self.e.ctrl_shift();
        // nas colunas de data, tipo e tamanho arrastar seleciona, como no vazio
        let coluna = matches!(h, Some(Hit::Row(i)) if !self.e.grid() && !self.e.no_mapa() && !ctrl && !shift && !self.e.multi.contains(&i)) && {
            let l = self.e.layout();
            x > self.e.columns(&l).name_x + self.e.columns(&l).name_w
        };
        self.e.mouse_down(x, y);
        if (h == Some(Hit::Content) && self.e.path.is_some() && self.e.layout().list.contains(x, y)) || coluna {
            self.e.press = None;
            let y = y - self.e.layout().list.y + self.e.scroll;
            self.faixa = Some(Faixa { de: (x, y), ate: (x, y), antes: if ctrl { self.e.multi.clone() } else { BTreeSet::new() } });
        }
    }

    fn moveu(&mut self, x: f32, y: f32, cx: &mut Cx) {
        self.mouse = (x, y);
        if self.faixa.is_some() {
            return self.estica();
        }
        if self.apertado {
            if let Some((_, itens)) = self.e.drag_check(x, y) {
                self.apertado = false;
                ARRASTANDO.store(true, Relaxed);
                return cx.arrastar(itens);
            }
        }
        self.e.mouse_move(x, y);
        let campo = matches!((self.e.hover, self.e.edit), (Some(Hit::Search), _) | (Some(Hit::Address), Some(Edit::Address | Edit::Batch)));
        cx.cursor(if campo { Cursor::Text } else { Cursor::Default });
    }

    /// O retângulo mudou: refaz a seleção; fora da lista, rola.
    fn estica(&mut self) {
        let e = &mut self.e;
        let l = e.layout();
        let (x, y) = self.mouse;
        let passou = if y < l.list.y { y - l.list.y } else { (y - l.list.y - l.list.h).max(0.0) };
        if passou != 0.0 {
            e.scroll = (e.scroll + passou.clamp(-60.0, 60.0) * 0.5).clamp(0.0, e.max_scroll());
            e.timer(T_FAIXA, 30);
        }
        let Some(f) = &mut self.faixa else { return };
        f.ate = (x, y.clamp(l.list.y, l.list.y + l.list.h) - l.list.y + e.scroll);
        let q = retangulo(f.de, f.ate);
        if q.w.max(q.h) < DRAG_START * e.s {
            return;
        }
        // no mapa só o que tem bloco: os menores não estão à vista
        let dentro: Vec<usize> = if e.no_mapa() {
            e.mapa_lugares.iter().filter(|(_, r)| clip_rect(Rect::new(r.x, r.y - l.list.y, r.w, r.h), q).is_some()).map(|b| b.0).collect()
        } else {
            (0..e.view.len()).filter(|&i| clip_rect(e.lugar(&l, i), q).is_some()).collect()
        };
        let novos: BTreeSet<usize> = f.antes.iter().copied().chain(dentro).collect();
        if novos != e.multi {
            e.multi = novos;
            e.sel = e.multi.last().copied();
            e.anchor = e.multi.first().copied();
            e.timer(T_PREVIEW, 140);
        }
        e.invalidate();
    }

    fn largou(&mut self, x: f32, y: f32, mut c: Conteudo) {
        self.e.trabalhos.sobre = None;
        self.e.invalidate();
        let nosso = ARRASTANDO.load(Relaxed);
        let Some(dest) = self.e.alvo_em(x, y) else { return };
        if c.arquivos.is_empty() {
            return self.e.receber(c, dest);
        }
        let (ctrl, shift) = self.e.ctrl_shift();
        // soltar na própria pasta (ou em cima dele mesmo) não é nada, a não ser com Ctrl
        c.arquivos.retain(|p| *p != dest && (ctrl || p.parent() != Some(&dest)));
        if c.arquivos.is_empty() {
            return;
        }
        if lixeira::base_de(&dest).is_some() {
            return self.e.para_lixeira(c.arquivos, None);
        }
        if nosso || ctrl || shift {
            use std::os::unix::fs::MetadataExt;
            let disco = |p: &Path| p.symlink_metadata().map(|m| m.dev()).ok();
            let mesma = c.arquivos.iter().all(|p| p.parent().and_then(disco) == dest.metadata().map(|m| m.dev()).ok());
            return self.e.transferir(c.arquivos, dest, shift || (!ctrl && mesma), false);
        }
        // de outro programa: pergunta, como o Dolphin
        let itens = vec![Item::novo(MOVER_CA, "Mover para cá").icone('\u{E8C6}'), Item::novo(COPIAR_CA, "Copiar para cá").icone('\u{E8C8}'), Item::novo(LINK_CA, "Criar atalho aqui").icone('\u{E71B}')];
        self.menu = Some((Menu::abrir(x, y, itens), Alvo { pasta: dest, itens: c.arquivos, ..Default::default() }));
    }

    // ---------- menus ----------

    fn menu_em(&mut self, x: f32, y: f32) {
        let e = &mut self.e;
        e.desistir_de_abrir();
        let h = e.hit(x, y);
        match h {
            Some(Hit::Row(i)) if !e.multi.contains(&i) => e.set_single(i),
            Some(Hit::Row(i)) => e.sel = Some(i),
            Some(Hit::Drive(i)) => e.set_single(i),
            Some(Hit::Content) => e.clear_sel(),
            _ => {}
        }
        let (v, alvo) = match h {
            Some(Hit::Row(_)) => self.menu_itens(),
            Some(Hit::Content) if self.e.path.is_some() => self.menu_vazio(),
            Some(Hit::Drive(i)) => self.menu_pasta(self.e.drives.get(i).map(|d| d.root.clone())),
            Some(Hit::Side(i)) => match self.e.side.get(i) {
                Some(Side::Item { path, tag: None, .. }) => self.menu_pasta(path.clone()),
                _ => return,
            },
            _ => return,
        };
        self.e.invalidate();
        if !v.is_empty() {
            self.menu = Some((Menu::abrir(x, y, v), alvo));
        }
    }

    fn extras(&self, itens: &[PathBuf]) -> Vec<Item> {
        self.e
            .menu_extras(itens)
            .into_iter()
            .map(|m| match m {
                shell::MenuExtra::Item(id, t) => {
                    let g = match id - shell::EXTRA_FIRST {
                        0x10 => '\u{E8AC}',
                        0x11 | 0x12 => '\u{E7B8}',
                        0x30..=0x33 => '\u{E8EA}',
                        0x50 => '\u{E718}',
                        _ => '\u{E7BF}',
                    };
                    let (t, a) = t.strip_suffix(" (Ctrl+B)").map_or((t.as_str(), ""), |b| (b, "Ctrl+B"));
                    Item::novo(id, t).icone(g).atalho(a)
                }
                shell::MenuExtra::Sub(t, v) => {
                    let g = if t == "Marcador" { '\u{E8EC}' } else { '\u{EB9F}' };
                    Item::novo(0, &t).icone(g).com_sub(v.into_iter().map(|(id, n)| Item::novo(id, &n)).collect())
                }
            })
            .collect()
    }

    fn menu_itens(&self) -> (Vec<Item>, Alvo) {
        let itens = self.e.selected_paths();
        let Some(p) = itens.first().cloned() else { return Default::default() };
        let pasta = p.parent().unwrap_or(&p).to_path_buf();
        let alvo = |programas| Alvo { pasta, itens: itens.clone(), programas };
        if lixeira::base_de(&p).is_some() {
            let v = vec![
                Item::novo(RESTAURAR, "Restaurar").icone('\u{E7A7}').desligado(!itens.iter().all(|p| lixeira::restauravel(p))),
                Item::novo(RECORTAR, "Recortar").icone('\u{E8C6}').atalho("Ctrl+X"),
                Item::novo(COPIAR, "Copiar").icone('\u{E8C8}').atalho("Ctrl+C"),
                Item::separador(),
                Item::novo(APAGAR, "Apagar de vez").icone('\u{E74D}').atalho("Delete").perigo(),
                Item::separador(),
                Item::novo(PROPRIEDADES, "Propriedades").icone('\u{E946}').atalho("Alt+Enter"),
            ];
            return (v, alvo(Vec::new()));
        }
        let um = itens.len() == 1;
        let dir = um && p.is_dir();
        let mut v = vec![Item::novo(ABRIR_ITEM, "Abrir").icone('\u{E838}').atalho("Enter")];
        let mut progs = Vec::new();
        if dir {
            v.push(Item::novo(NOVA_ABA, "Abrir em nova aba").icone(G_ADD));
            v.push(Item::novo(TERMINAL, "Abrir terminal aqui").icone('\u{E756}'));
        } else {
            if um && shell::executavel(&p) {
                v.push(Item::novo(EXECUTAR, "Executar").icone('\u{E768}'));
            }
            if itens.iter().all(|p| !p.is_dir()) {
                progs = programas::para_abrir(&shell::mime_de(&p));
                progs.truncate(12);
                if !progs.is_empty() {
                    v.push(Item::novo(0, "Abrir com").icone('\u{E80A}').com_sub(progs.iter().enumerate().map(|(i, p)| Item::novo(PROGRAMA + i as u32, &p.nome)).collect()));
                }
            }
        }
        v.extend([
            Item::separador(),
            Item::novo(RECORTAR, "Recortar").icone('\u{E8C6}').atalho("Ctrl+X"),
            Item::novo(COPIAR, "Copiar").icone('\u{E8C8}').atalho("Ctrl+C"),
            Item::novo(CAMINHO, if um { "Copiar caminho" } else { "Copiar caminhos" }).icone('\u{E71B}'),
            Item::separador(),
            Item::novo(RENOMEAR, "Renomear").icone('\u{E8AC}').atalho("F2").desligado(!um),
            Item::novo(EXCLUIR, "Mandar para a Lixeira").icone('\u{E74D}').atalho("Delete").perigo(),
            Item::separador(),
        ]);
        v.extend(self.extras(&itens));
        v.extend([Item::separador(), Item::novo(PROPRIEDADES, "Propriedades").icone('\u{E946}').atalho("Alt+Enter")]);
        (v, alvo(progs))
    }

    fn menu_vazio(&self) -> (Vec<Item>, Alvo) {
        let pasta = self.e.path.clone().unwrap_or_default();
        let ver = [
            Item::separador(),
            Item::novo(TUDO, "Selecionar tudo").icone('\u{E73E}').atalho("Ctrl+A"),
            Item::novo(OCULTOS, "Itens ocultos").icone(G_EYE).atalho("Ctrl+H").marcado(self.e.show_hidden || self.e.no_mapa()),
            Item::novo(ATUALIZAR, "Atualizar").icone(G_REFRESH).atalho("F5"),
        ];
        let mut v = if lixeira::base_de(&pasta).is_some() {
            vec![Item::novo(ESVAZIAR, "Esvaziar a Lixeira").icone('\u{E74D}').perigo()]
        } else {
            vec![
                Item::novo(NOVA_PASTA, "Nova pasta").icone('\u{E8B7}').atalho("Ctrl+Shift+N"),
                Item::novo(NOVO_ARQUIVO, "Novo arquivo de texto").icone('\u{E8A5}'),
                Item::novo(COLAR, "Colar").icone('\u{E77F}').atalho("Ctrl+V"),
                Item::separador(),
                Item::novo(TERMINAL, "Abrir terminal aqui").icone('\u{E756}'),
                Item::novo(CAMINHO, "Copiar caminho").icone('\u{E71B}'),
            ]
        };
        v.extend(ver);
        v.extend([Item::separador(), Item::novo(PROPRIEDADES, "Propriedades").icone('\u{E946}')]);
        (v, Alvo { itens: vec![pasta.clone()], pasta, ..Default::default() })
    }

    /// Pasta da lateral ou cartão de unidade.
    fn menu_pasta(&self, p: Option<PathBuf>) -> (Vec<Item>, Alvo) {
        let Some(p) = p.filter(|p| unidades::solta(p).is_none()) else { return Default::default() };
        let mut v = vec![Item::novo(ABRIR_ITEM, "Abrir").icone('\u{E838}'), Item::novo(NOVA_ABA, "Abrir em nova aba").icone(G_ADD)];
        if lixeira::e_raiz(&p) {
            v.extend([Item::separador(), Item::novo(ESVAZIAR, "Esvaziar a Lixeira").icone('\u{E74D}').perigo()]);
        } else {
            v.extend([Item::novo(TERMINAL, "Abrir terminal aqui").icone('\u{E756}'), Item::novo(CAMINHO, "Copiar caminho").icone('\u{E71B}')]);
            v.extend(self.extras(std::slice::from_ref(&p)).into_iter().filter(|i| i.id == shell::EXTRA_FIRST + 0x50));
            if unidades::removivel(&p) {
                v.push(Item::novo(DESMONTAR, "Desmontar").icone('\u{F847}'));
            }
            v.extend([Item::separador(), Item::novo(PROPRIEDADES, "Propriedades").icone('\u{E946}')]);
        }
        (v, Alvo { pasta: p.clone(), itens: vec![p], ..Default::default() })
    }

    fn menu_ordem(&mut self) {
        let b = self.e.sort_btn;
        let mut v: Vec<Item> = CHAVES.iter().enumerate().map(|(i, (k, t))| Item::novo(ORDEM + i as u32, t).marcado(*k == self.e.sort)).collect();
        v.extend([Item::separador(), Item::novo(CRESCENTE, "Crescente").marcado(!self.e.desc), Item::novo(DECRESCENTE, "Decrescente").marcado(self.e.desc)]);
        self.menu = Some((Menu::abrir(b.x, b.y + b.h + 4.0 * self.e.s, v), Alvo::default()));
        self.e.invalidate();
    }

    fn escolheu(&mut self, id: u32, a: Alvo) {
        let e = &mut self.e;
        let primeiro = a.itens.first().cloned();
        match (id, primeiro) {
            (NOVA_PASTA, _) => e.new_folder(),
            (NOVO_ARQUIVO, _) => e.criar_arquivo(&a.pasta, "Novo arquivo.txt", b""),
            (COLAR, _) => e.paste(),
            (TUDO, _) => e.select_all(),
            (OCULTOS, _) if e.no_mapa() => {} // o mapa sempre mostra
            (OCULTOS, _) => {
                e.show_hidden = !e.show_hidden;
                e.resort();
            }
            (ATUALIZAR, _) => e.refresh(),
            (ESVAZIAR, _) => e.esvaziar_lixeira(),
            (CRESCENTE | DECRESCENTE, _) => e.sort_by(e.sort, id == DECRESCENTE),
            (ORDEM..CRESCENTE, _) => {
                let k = CHAVES[(id - ORDEM) as usize].0;
                e.sort_by(k, matches!(k, SortKey::Modified | SortKey::Size));
            }
            // pasta da lateral, ou a seleção
            (ABRIR_ITEM, Some(p)) if a.pasta == p => e.navigate(Some(p), true),
            (ABRIR_ITEM, _) => e.open_selected(),
            (NOVA_ABA, p) => e.new_tab(p),
            (TERMINAL, Some(p)) => {
                let r = terminal::comando(None, Some(&p), &[]).ok_or("Não achei um terminal instalado.".to_string()).and_then(|c| terminal::soltar(c).map_err(|e| fs::motivo(&e)));
                if let Err(t) = r {
                    e.aviso("Não deu para abrir o terminal", t);
                }
            }
            (RECORTAR | COPIAR, _) => e.copiar(Conteudo { arquivos: a.itens, recortar: id == RECORTAR, ..Default::default() }),
            (CAMINHO, _) => {
                let t = a.itens.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n");
                e.copiar(Conteudo { texto: Some(t), ..Default::default() });
            }
            (RENOMEAR, _) => e.begin_rename(),
            (EXCLUIR, _) => e.para_lixeira(a.itens, None),
            (APAGAR, _) => e.apagar_de_vez(a.itens),
            (RESTAURAR, _) => e.restaurar(a.itens),
            (PROPRIEDADES, Some(p)) => e.propriedades(&p),
            (EXECUTAR, Some(p)) => {
                if let Err(t) = shell::executar(&p) {
                    e.aviso("Não deu para executar", t);
                }
            }
            (DESMONTAR, Some(p)) => e.desmontar(p),
            (MOVER_CA | COPIAR_CA, _) => e.transferir(a.itens, a.pasta, id == MOVER_CA, false),
            (LINK_CA, _) => {
                let mut feitos = Vec::new();
                for p in &a.itens {
                    let l = batch::unique(a.pasta.join(p.file_name().unwrap_or_default()));
                    match std::os::unix::fs::symlink(p, &l) {
                        Ok(()) => feitos.push(l),
                        Err(x) => e.aviso("Não deu para criar o atalho", fs::motivo(&x)),
                    }
                }
                e.refresh();
                if !feitos.is_empty() {
                    e.offer_undo(plural(feitos.len(), "atalho criado", "atalhos criados"), UndoOp::Created(feitos));
                }
            }
            (i, _) if i >= shell::EXTRA_FIRST => match i - shell::EXTRA_FIRST {
                k @ (0x20 | 0x21) => e.converter(a.itens.into_iter().filter(|p| batch::is_image(p)).collect(), k == 0x20),
                _ => e.menu_action(i, &a.pasta, &a.itens),
            },
            (i, _) => {
                if let Some(p) = i.checked_sub(PROGRAMA).and_then(|i| a.programas.get(i as usize)) {
                    if let Err(t) = programas::abrir(p, &a.itens) {
                        e.aviso("Não deu para abrir", t);
                    }
                }
            }
        }
        self.e.invalidate();
    }

    // ---------- teclado e avisos ----------

    fn tecla(&mut self, v: u32, cx: &mut Cx) {
        let m = cx.mods;
        let e = &mut self.e;
        if v == vk::F1 + 2 || (v == 0x4E && m.ctrl && !m.shift) {
            return abrir_nova();
        }
        if v == vk::APPS || (v == vk::F1 + 9 && m.shift) {
            let l = e.layout();
            let (x, y) = match e.sel.filter(|i| e.path.is_some() && e.multi.contains(i)) {
                Some(i) => {
                    let r = e.lugar(&l, i);
                    (r.x + 60.0 * e.s, (r.y + r.h / 2.0 - e.scroll + l.list.y).clamp(l.list.y, l.list.y + l.list.h - 1.0))
                }
                None => (l.list.x + 40.0 * e.s, l.list.y + l.list.h - 20.0 * e.s),
            };
            return self.menu_em(x, y);
        }
        if let Some(q) = e.edit {
            // o campo inteiro vai para a área de transferência
            if m.ctrl && matches!(v, 0x43 | 0x58) {
                let campo = if q == Edit::Search { &e.search } else { &e.text };
                return cx.copiar_texto(campo);
            }
            if m.ctrl && v == 0x56 {
                e.trabalhos.colar_em = None;
                return cx.colar();
            }
        }
        if v != 0 {
            e.key(v as u16, m.alt);
        }
    }

    fn aviso(&mut self, msg: u32, wp: usize) {
        let e = &mut self.e;
        match msg {
            WM_ICONE => {
                let v = std::mem::take(&mut *self.entrega.lock().unwrap());
                v.into_iter().for_each(|r| e.icone_chegou(r));
            }
            WM_SEARCH => e.deep_arrived(wp as u64),
            WM_LISTA => e.lista_chegou(),
            WM_SIZES => e.invalidate(),
            WM_CACHES => e.refresh_caches(),
            WM_ARQUIVO => e.arquivo_chegou(),
            WM_TRABALHO => e.trabalho_andou(),
            WM_SORTMENU => self.menu_ordem(),
            WM_DIRCHANGED if wp as u64 == e.watch_gen => {
                // renomeando: a lista não pode mudar de lugar embaixo do campo
                if matches!(e.edit, Some(Edit::Rename(_) | Edit::Batch)) || self.faixa.is_some() { e.timer(T_REFRESH, 500) } else { e.refresh() }
            }
            WM_UNIDADES | WM_SOLTAS => {
                if msg == WM_UNIDADES {
                    let avisa = e.avisador();
                    unidades::procurar(move || avisa(WM_SOLTAS, 0));
                }
                e.build_side(&[]);
                if e.path.is_none() {
                    e.refresh();
                }
                e.invalidate();
            }
            WM_ABRIR => drop(self.abrir_pedida()),
            WM_ERRO => {
                let v = std::mem::take(&mut *ERROS.lock().unwrap());
                if !v.is_empty() {
                    e.aviso("Não deu para abrir", v.join("\n"));
                }
            }
            _ => {}
        }
    }

    fn venceu(&mut self, id: usize) {
        let e = &mut self.e;
        match id {
            T_REFRESH if matches!(e.edit, Some(Edit::Rename(_) | Edit::Batch)) => e.timer(T_REFRESH, 500),
            T_REFRESH => e.refresh(),
            T_LISTA => e.lista_chegou(),
            T_PREVIEW => e.update_preview(false),
            T_GIRAR => e.invalidate(),
            T_UNDO => e.undo_tick(),
            T_DEEP if e.edit == Some(Edit::Search) && e.deep.is_none() && e.busca_basta() => e.start_deep(),
            T_FAIXA if self.faixa.is_some() => self.estica(),
            T_ERRO => {
                e.erro_venceu();
                self.erro_visto = e.error.clone();
            }
            _ => drop(e.trabalho_timer(id)),
        }
    }
}

fn retangulo(a: (f32, f32), b: (f32, f32)) -> Rect {
    Rect::new(a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs())
}

impl Janela for Tela {
    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx) {
        self.e.hwnd.maximizada.set(cx.maximizada);
        self.e.r.troca_tela(r);
        self.e.draw();
        if let Some(f) = &self.faixa {
            let l = self.e.layout();
            let mut q = retangulo(f.de, f.ate);
            q.y += l.list.y - self.e.scroll;
            if let Some(q) = clip_rect(q, l.list).filter(|q| q.w.max(q.h) > DRAG_START * self.e.s) {
                let c = self.e.pal.accent;
                self.e.r.round_rect(q, 3.0, with_alpha(c, 0.16));
                let borda = [(q.x, q.y), (q.x + q.w, q.y), (q.x + q.w, q.y + q.h), (q.x, q.y + q.h)];
                self.e.r.stroke_poly(&borda, true, self.e.s, with_alpha(c, 0.8), 0);
            }
        }
        self.e.desenhar_trabalhos();
        self.e.r.troca_tela(r);
        let cor = self.e.pal.accent;
        if let Some(p) = &mut self.e.trabalhos.props {
            p.desenhar(r, cor);
        }
        if let Some((m, _)) = &mut self.menu {
            m.desenhar(r, cor);
        }
        if let Some(d) = &mut self.e.trabalhos.dialogo {
            d.desenhar(r, cor);
        }
        self.e.hwnd.sujo.set(false);
        self.cumpre(cx);
    }

    fn evento(&mut self, ev: Evento, cx: &mut Cx) {
        self.e.hwnd.mods.set(cx.mods);
        let entrada = matches!(ev, Evento::Mover { .. } | Evento::Apertar { .. } | Evento::Soltar { .. } | Evento::Roda { .. } | Evento::Tecla { .. } | Evento::Letra(_));
        if entrada && self.e.trabalhos.dialogo.is_some() {
            self.menu = None;
            (self.apertado, self.faixa) = (false, None);
            self.e.dialogo_evento(&ev);
            return self.cumpre(cx);
        }
        if let Some((mut m, alvo)) = self.menu.take_if(|_| entrada || matches!(ev, Evento::Foco(false))) {
            match m.evento(&ev, cx) {
                Resposta::Nada => self.menu = Some((m, alvo)),
                Resposta::Fechou => {}
                Resposta::Escolheu(id) => self.escolheu(id, alvo),
            }
            return self.cumpre(cx);
        }
        if let (true, Some(p)) = (entrada, &mut self.e.trabalhos.props) {
            if p.evento(&ev) {
                self.e.trabalhos.props = None;
            }
            if !matches!(ev, Evento::Mover { .. }) {
                cx.redesenhar();
            }
            return self.cumpre(cx);
        }
        match ev {
            Evento::Mover { x, y } => self.moveu(x, y, cx),
            Evento::Sair => {
                self.e.leave(false);
                self.e.leave(true);
            }
            Evento::Apertar { x, y, botao: Botao::Esq, cliques } => self.apertou(x, y, cliques, cx),
            Evento::Apertar { x, y, botao: Botao::Dir, .. } => {
                if matches!(self.e.edit, Some(Edit::Rename(_))) {
                    self.e.commit_rename();
                }
                self.menu_em(x, y);
            }
            Evento::Apertar { botao: Botao::Voltar, .. } => self.e.go_back(),
            Evento::Apertar { botao: Botao::Avancar, .. } => self.e.go_fwd(),
            Evento::Soltar { x, y, botao: Botao::Esq } => {
                self.apertado = false;
                if self.faixa.take().is_some() {
                    self.e.invalidate();
                }
                self.e.mouse_up(x, y);
            }
            Evento::Soltar { x, y, botao: Botao::Meio } => self.e.middle_click(x, y),
            Evento::Roda { x, y, dy, .. } => self.e.wheel((dy * 120.0).clamp(-30000.0, 30000.0) as i16, x, y),
            Evento::Tecla { vk, .. } => self.tecla(vk, cx),
            // Alt+letra é atalho; Ctrl+V já foi pedido em `tecla`
            Evento::Letra(c) if (cx.mods.alt && !cx.mods.ctrl) || c == '\x16' => {}
            Evento::Letra(c) => self.e.char_in(c as u32),
            Evento::Foco(on) => {
                ATIVA.store(on, Relaxed);
                if on {
                    let mut g = ABERTAS.lock().unwrap();
                    g.retain(|c| *c != cx.chave);
                    g.push(cx.chave.clone());
                    drop(g);
                    self.e.refresh_caches();
                } else {
                    (self.apertado, self.faixa, self.e.press, self.e.tab_drag) = (false, None, None, None);
                }
            }
            Evento::Tamanho => {
                let e = &mut self.e;
                if e.s != cx.s {
                    e.s = cx.s;
                    e.r.set_scale(cx.s);
                    e.r.clear_images();
                    e.icones.nova_geracao();
                }
                (e.r.width, e.r.height) = (cx.w as i32, cx.h as i32);
                e.scroll = e.scroll.min(e.max_scroll());
                e.preview_path = None;
                e.timer(T_PREVIEW, 200);
                e.invalidate();
            }
            Evento::Timer(id) => {
                cx.parar_timer(id); // aqui os timers são de uma vez só
                self.venceu(id as usize);
            }
            Evento::Aviso(m, w, _) => self.aviso(m, w),
            Evento::Colou(c) => self.e.colou(c),
            Evento::ArrastoSobre { x, y } => {
                let a = self.e.alvo_em(x, y);
                if a != self.e.trabalhos.sobre {
                    self.e.trabalhos.sobre = a;
                    self.e.invalidate();
                }
            }
            Evento::ArrastoSaiu => {
                self.e.trabalhos.sobre = None;
                self.e.invalidate();
            }
            Evento::Largou { x, y, dados } => self.largou(x, y, dados),
            Evento::ArrastoFim(_) => {
                ARRASTANDO.store(false, Relaxed);
                self.e.mouse_up(-1.0, -1.0);
                self.e.timer(T_REFRESH, 300);
            }
            _ => {}
        }
        self.cumpre(cx);
    }

    fn fechando(&mut self, cx: &mut Cx) -> bool {
        let ok = self.e.pode_fechar();
        if ok {
            ABERTAS.lock().unwrap().retain(|c| *c != cx.chave);
            ATIVA.store(false, Relaxed);
        }
        self.cumpre(cx);
        ok
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn retangulo_em_qualquer_direcao() {
        let q = retangulo((50.0, 80.0), (10.0, 20.0));
        assert_eq!((q.x, q.y, q.w, q.h), (10.0, 20.0, 40.0, 60.0));
    }
}
