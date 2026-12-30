//! Dock no Linux (KDE Plasma, Wayland): a mesma barra do Windows (o desenho e a lupa são os
//! de `dock.rs`), numa camada presa embaixo da tela.
//!
//! A dock vive na thread das janelas; a ilha e as threads falam com ela por [`Recado`]. Tudo
//! chega por evento: o KWin avisa das janelas, o kernel das pastas, o relógio acorda uma vez
//! por minuto. Parada, ela não faz nada.
//!
//! Diferenças do Windows: o painel do Plasma nunca é tocado; sem miniatura ao vivo (o painel mostra ícone e título, e o KWin destaca a janela na tela);
//! a animação de minimizar é a do KWin, apontada para o ícone.

use crate::config::Config;
pub use crate::dock::{clock_text, groups, month_grid, pins, title_count, Agenda, Status};
use crate::dock::{self, app_matches, folder_parse, folder_pin, recent_files, Kind, Metrics, ViewItem};
use crate::launcher::fold;
use crate::linux::janelas::{self, Anchor, Botao, Cx, Evento, Janela, KeyboardInteractivity, Layer, Opcoes, Tipo};
use crate::linux::plasma::{Aberta, Acao};
use crate::linux::w32::HWND;
use crate::linux::programas::{self, Programa};
use crate::render::{Color, Rect, Renderer};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

mod arrastar;
mod lista;
mod menus;
mod painel;
mod sistema;

use sistema::{Anuncio, ItemBandeja};

/// Para a ilha (o mesmo número e os mesmos códigos do Windows): 1 lançador, 2 configurações da
/// dock, 3 fixados salvos, 4 tocar/pausar, 5 próxima, 6 anterior, 9 foco, 10 tarefas, 11 Páginas.
/// 7 volume do app em `WHEEL_APP`, 8 volume geral.
pub const WM_DOCK: u32 = crate::platform::WM_APP + 77;
/// App embaixo do mouse quando a roda pediu para mudar o volume dele.
pub static WHEEL_APP: Mutex<String> = Mutex::new(String::new());
const CHAVE: &str = "dock";
const RECADO: u32 = 1;

const T_RELOGIO: u32 = 1;
const T_JANELAS: u32 = 2;
const T_GIRA: u32 = 3;
const T_SOME: u32 = 4;
const T_CARGA: u32 = 5;
/// Arrastando parado em cima de um ícone: acende o alvo da pasta.
const T_JUNTA: u32 = 6;
/// Arquivo parado em cima de um app: traz a janela dele para a frente.
const T_MOLA: u32 = 7;
const JUNTA_MS: u128 = 350;

/// Existe uma ilha ouvindo os `WM_DOCK` (senão a dock foi aberta sozinha, com `--dock`).
static ILHA: AtomicBool = AtomicBool::new(false);
static LIGADA: AtomicBool = AtomicBool::new(false);
/// O último `set_timer` mandado (vazio de novo a cada dock aberta).
static ULTIMO_TIMER: Mutex<Option<(String, String, Option<f32>)>> = Mutex::new(None);
static CAIXA: Mutex<Vec<Recado>> = Mutex::new(Vec::new());

/// O que a dock pode fazer a partir de um clique, menu ou painel.
#[derive(Clone, Debug)]
enum Do {
    Nada,
    Varios(Vec<Do>),
    Ilha(usize),
    Arquivos,
    Tarefas,
    Config,
    /// Abre (ou abre outra vez) o fixado.
    Abre(String),
    Exec(Box<Programa>, String),
    Ativa(u32),
    Minimiza(u32),
    Fecha(Vec<u32>),
    Forca(String, Vec<u32>),
    MinOutras(Vec<u32>),
    Arquivo(PathBuf),
    ArquivoCom(Arc<Programa>, PathBuf),
    Link(String),
    Lixeira,
    Esvaziar,
    Mesa,
    Calendario,
    Bateria,
    Bandeja,
    ItemBandeja(ItemBandeja, bool),
    Som,
    DataHora,
    /// Mostra a pilha ou a pasta de apps (chave do app).
    Mostra(String),
    Fixa(String),
    Espaco(String),
    TiraEspaco(String),
    DesfazPasta(String),
    TiraDaPasta(String, String),
    GrupoNovo,
    GrupoTira(String),
}

impl Do {
    /// O que não tem volta pergunta antes: título, texto e botão.
    fn pergunta(&self) -> Option<(String, String, &'static str)> {
        match self {
            Do::Forca(nome, _) => Some(("Forçar o encerramento?".into(), format!("{nome} fecha na hora, com todas as janelas dele, e o trabalho não salvo se perde."), "Forçar")),
            Do::Esvaziar => Some(("Esvaziar a Lixeira?".into(), "Tudo o que está nela, de todos os discos ligados ao computador, será apagado de vez. Não dá para desfazer.".into(), "Esvaziar")),
            _ => None,
        }
    }
}

enum Recado {
    Config(Box<Config>),
    Status(Status),
    Midia(Option<Media>),
    Timer(Option<(String, String, Option<f32>)>),
    Agenda(Vec<Agenda>),
    Chama(String),
    Download(String),
    Nth(usize),
    Faz(Do),
    PainelFechou(String),
    MenuFechou,
    MenuMembro { pasta: String, nome: String, pin: String, x: f32 },
    Bandeja(Vec<ItemBandeja>),
    Pastas { cheia: bool, topo: HashMap<PathBuf, Option<PathBuf>>, minis: Vec<(String, sistema::Imagem)> },
    Revigiar,
    Energia,
    Anuncio(String, Anuncio),
}

fn recado(r: Recado) {
    if LIGADA.load(Ordering::Relaxed) {
        CAIXA.lock().unwrap().push(r);
        janelas::avisar(CHAVE, RECADO, 0, 0);
    }
}

// ---------- o que a ilha chama ----------

/// Liga, desliga ou atualiza a dock com a config nova. `main` vazio: aberta sem a ilha.
pub fn configure(main: HWND, cfg: &Config) {
    ILHA.store(!main.0.is_null(), Ordering::Relaxed);
    if !cfg.dock {
        return shutdown();
    }
    if LIGADA.swap(true, Ordering::Relaxed) {
        return recado(Recado::Config(Box::new(cfg.clone())));
    }
    sistema::escutar_anuncios();
    *ULTIMO_TIMER.lock().unwrap() = None;
    let cfg = cfg.clone();
    let tipo = Tipo::Camada { camada: Layer::Top, ancora: Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT, reserva: 0, margem: (0, 0, 0, 0), teclado: KeyboardInteractivity::None };
    let o = Opcoes { chave: CHAVE.into(), titulo: "Dock".into(), largura: 0, altura: 120, min: (1, 1), tipo, fonte: cfg.font_family.clone() };
    janelas::abrir(o, move |cx| Box::new(Dock::nova(cfg, cx)));
}

/// `ilhota --dock`: só a dock, sem a ilha (os botões que são dela não fazem nada).
pub fn sozinha(mut cfg: Config) {
    cfg.dock = true;
    configure(HWND::default(), &cfg);
    janelas::esperar();
}

/// Tira a dock (e devolve o espaço reservado).
pub fn shutdown() {
    if LIGADA.swap(false, Ordering::Relaxed) {
        CAIXA.lock().unwrap().clear();
        for c in [menus::CHAVE, painel::CHAVE, CHAVE] {
            janelas::fechar(c);
        }
    }
}

/// Notificações e barras de progresso.
pub fn set_status(st: Status) {
    recado(Recado::Status(st));
}

/// Música tocando: app de origem, capa e se está tocando (`app` vazio = nada).
pub fn set_media(app: &str, title: &str, art: Option<Arc<Vec<u8>>>, art_id: u64, playing: bool) {
    recado(Recado::Midia((!app.is_empty()).then(|| Media { app: app.into(), title: title.into(), art, art_id, playing })));
}

/// Timer/foco/cronômetro da ilha no relógio: (tempo, o quê, fração feita).
pub fn set_timer(t: Option<(String, String, Option<f32>)>) {
    // a ilha chama a cada quadro dela: o repetido nem acorda a dock
    let mut u = ULTIMO_TIMER.lock().unwrap();
    if *u != t {
        u.clone_from(&t);
        recado(Recado::Timer(t));
    }
}

/// Próximos eventos da agenda (para o calendário do relógio).
/// Ligou ou tirou o carregador.
pub fn energia_mudou() {
    recado(Recado::Energia);
}

pub fn set_agenda(list: Vec<Agenda>) {
    recado(Recado::Agenda(list));
}

/// "Olha aqui": o app que casa com `hint` (ou tem essa chave) pula na dock.
pub fn nudge(hint: &str) {
    recado(Recado::Chama(hint.into()));
}

/// Download pronto: pula a pilha de Downloads (se fixada) ou o navegador aberto.
pub fn nudge_download(downloads: &str) {
    recado(Recado::Download(downloads.into()));
}

/// Navegadores (parte do nome do programa), para a barra dos downloads.
pub const BROWSERS: &[&str] = &["firefox", "chrome", "chromium", "brave", "edge", "opera", "vivaldi", "librewolf", "zen", "falkon", "epiphany"];

/// Chave da dock para uma pasta (a pilha de Downloads).
pub fn folder_key(p: &Path) -> String {
    p.to_string_lossy().trim_end_matches('/').to_string()
}

/// Traz para frente a janela do app que casa com `hint` (com ou sem a dock). `true` se achou.
pub fn bring(hint: &str) -> bool {
    let nome = |j: &Aberta| programas::da_janela(&j.app_id).map_or_else(String::new, |p| p.nome);
    crate::linux::ilha::ativar(|j| j.pid != std::process::id() && !j.fora_da_barra() && Alvo::novo(&j.app_id, &nome(j)).casa(hint))
}

/// O app na posição N (só apps, contando do 1).
pub fn open_nth(n: usize) {
    recado(Recado::Nth(n));
}

/// Liga/desliga o fixado `path` na lista.
pub fn toggle_pin(list: &str, path: &str) -> String {
    let mut v = pins(list);
    match v.iter().position(|p| lista::mesma_coisa(p, path)) {
        Some(i) => drop(v.remove(i)),
        None => v.push(path.into()),
    }
    v.join("|")
}

// ---------- a dock ----------

/// Nome curto e nome completo de um app, para casar com avisos, mídia e sons.
#[derive(Clone, Debug, PartialEq)]
pub struct Alvo {
    stem: String,
    nome: String,
}

impl Alvo {
    /// "org.kde.dolphin" → "dolphin"
    fn novo(id: &str, nome: &str) -> Alvo {
        Alvo { stem: fold(id.rsplit(['/', '.']).next().unwrap_or("")), nome: fold(nome) }
    }
    fn casa(&self, dica: &str) -> bool {
        app_matches(&self.stem, &self.nome, &fold(dica))
    }
}

struct App {
    /// Id do programa em minúsculas, caminho da pasta, "folder:…", "group:…" ou "spacer:…".
    key: String,
    /// Como vai para a config: "firefox.desktop", "/pasta", "@Nome>a>b" ou "-". Vazio = não dá para abrir de novo.
    path: String,
    name: String,
    prog: Option<Arc<Programa>>,
    /// Nome de ícone (ou caminho) quando não há programa.
    icone: String,
    pinned: bool,
    /// Pasta fixada: abre a pilha de arquivos recentes.
    folder: bool,
    wins: Vec<u32>,
    launched: Option<Instant>,
    attention: Option<Instant>,
    focused: bool,
    /// Alguma janela já pedia atenção (só o começo do pedido faz pular).
    pedia: bool,
    cur: f32,
    appear: f32,
    leaving: bool,
    /// Grupo ou pasta de apps: o que tem dentro.
    group: Vec<String>,
    newest: Option<PathBuf>,
    title_badge: u32,
    cpu: f32,
    ram: u32,
    exe: Option<PathBuf>,
}

impl App {
    fn new(key: String, path: String, name: String, pinned: bool) -> App {
        App { key, path, name, prog: None, icone: String::new(), pinned, folder: false, wins: Vec::new(), launched: None, attention: None, focused: false, pedia: false, cur: 1.0, appear: 1.0, leaving: false, group: Vec::new(), newest: None, title_badge: 0, cpu: 0.0, ram: 0, exe: None }
    }
    /// Pasta de apps (como no celular): o clique mostra os apps dela.
    fn appfolder(&self) -> bool {
        self.path.starts_with('@')
    }
    fn spacer(&self) -> bool {
        self.path == "-"
    }
    fn alvo(&self) -> Alvo {
        Alvo::novo(&self.key, &self.name)
    }
    fn matches(&self, dica: &str) -> bool {
        !self.spacer() && self.alvo().casa(dica)
    }
    fn navegador(&self) -> bool {
        BROWSERS.iter().any(|b| self.key.contains(b))
    }
    /// Peso para o anel: 0 = normal.
    fn load(&self) -> f32 {
        if self.cpu >= 0.25 || self.ram >= 3072 { self.cpu.max(self.ram as f32 / 8192.0).min(1.0) } else { 0.0 }
    }
}

#[derive(Clone, PartialEq)]
struct Media {
    app: String,
    title: String,
    art: Option<Arc<Vec<u8>>>,
    art_id: u64,
    playing: bool,
}

struct Drag {
    key: String,
    start: (f32, f32),
    active: bool,
    out: bool,
    changed: bool,
    /// Parado em cima de outro ícone: (chave do alvo, desde quando) — soltar ali faz uma pasta.
    merge: Option<(String, Instant)>,
}

struct Dock {
    cfg: Config,
    apps: Vec<App>,
    abertas: Arc<Vec<Aberta>>,
    /// app_id da janela → (chave, programa): procurar nos .desktop a cada evento custaria à toa.
    conhecidos: HashMap<String, (String, Option<Arc<Programa>>)>,
    start_cur: f32,
    files_cur: f32,
    trash_cur: f32,
    botoes_cur: [f32; 3],
    mouse: Option<(f32, f32)>,
    pressed: Option<usize>,
    rects: Vec<Rect>,
    bar: Rect,
    last: Instant,
    born: Instant,
    /// Tem algo em tela cheia neste monitor.
    fullscreen: bool,
    /// Esconder sozinha: quanto já desceu (px) e se deve aparecer.
    drop: f32,
    reveal: bool,
    /// Imagens que não deram certo (não tenta a cada quadro) e o tamanho das que estão guardadas.
    tried: HashSet<String>,
    px: (u32, u32),
    fonte_nova: bool,
    ready: bool,
    reorder: bool,
    drag: Option<Drag>,
    /// Arquivo arrastado em cima: a posição.
    file_over: Option<usize>,
    status: Status,
    anuncios: HashMap<String, Anuncio>,
    media: Option<Media>,
    capa_nova: bool,
    /// Disco girando com o resto parado: o item, o lugar dele e o fundo sem ele. Assim cada
    /// passo repinta só o disco, e não a dock inteira.
    disco: Option<(ViewItem, Rect, (i32, i32, tiny_skia::Pixmap))>,
    /// Algo além do giro mudou: o próximo quadro é inteiro.
    tudo: bool,
    music_col: Option<Color>,
    spin: f32,
    spin_last: Instant,
    spinning: bool,
    hover_slot: Option<usize>,
    /// Painel aberto: de quem é e se são as janelas de um app (abre sozinho com o mouse).
    painel: Option<(String, bool)>,
    menu: bool,
    trash_full: bool,
    clock: String,
    bateria: Option<crate::stats::Battery>,
    agenda: Vec<Agenda>,
    player_slot: Option<usize>,
    /// Encolhe tudo para caber na tela (1 = tamanho normal).
    fit: f32,
    timer: Option<(String, String, Option<f32>)>,
    cpu_prev: sistema::Tempos,
    load_at: Instant,
    vigia: Option<sistema::Vigia>,
    vigiadas: Vec<PathBuf>,
    /// Miniaturas que chegaram e ainda não estão no renderizador.
    minis: Vec<(String, sistema::Imagem)>,
    roda: f32,
    // o que já foi mandado ao compositor, para só mandar o que muda
    altura: u32,
    reserva: i32,
    regiao: Option<[i32; 8]>,
    borrado: Option<[i32; 4]>,
    icones_em: Vec<(u32, [i32; 4])>,
}

impl Dock {
    fn nova(cfg: Config, cx: &mut Cx) -> Dock {
        // desligar e ligar em seguida: o fechar da antiga chega depois do `configure`
        LIGADA.store(true, Ordering::Relaxed);
        let agora = Instant::now();
        let mut d = Dock {
            apps: Vec::new(),
            abertas: Arc::default(),
            conhecidos: HashMap::new(),
            start_cur: 1.0,
            files_cur: 1.0,
            trash_cur: 1.0,
            botoes_cur: [1.0; 3],
            mouse: None,
            pressed: None,
            rects: Vec::new(),
            bar: Rect::default(),
            last: agora,
            born: agora,
            fullscreen: false,
            drop: 0.0,
            reveal: false,
            tried: HashSet::new(),
            px: (0, 0),
            fonte_nova: false,
            ready: false,
            reorder: true,
            drag: None,
            file_over: None,
            status: Status::default(),
            anuncios: HashMap::new(),
            media: None,
            capa_nova: false,
            disco: None,
            tudo: true,
            music_col: None,
            spin: 0.0,
            spin_last: agora,
            spinning: false,
            hover_slot: None,
            painel: None,
            menu: false,
            trash_full: false,
            clock: String::new(),
            bateria: crate::linux::stats::battery(),
            agenda: Vec::new(),
            player_slot: None,
            fit: 1.0,
            timer: None,
            cpu_prev: HashMap::new(),
            load_at: agora,
            vigia: None,
            vigiadas: Vec::new(),
            minis: Vec::new(),
            roda: 0.0,
            altura: 0,
            reserva: -1,
            regiao: None,
            borrado: None,
            icones_em: Vec::new(),
            cfg,
        };
        d.ligar_tempos(cx);
        d.refresh();
        d.vigiar(false);
        d.place(cx);
        cx.vigiar_abertas();
        d
    }

    /// Relógio (de minuto em minuto) e carga (só com a opção ligada). Em tela cheia nada roda.
    fn ligar_tempos(&mut self, cx: &mut Cx) {
        cx.parar_timer(T_RELOGIO);
        cx.parar_timer(T_CARGA);
        if self.fullscreen {
            return;
        }
        if self.cfg.dock_clock || self.cfg.dock_battery {
            self.tick_clock(cx);
        }
        if self.cfg.dock_load {
            cx.timer(T_CARGA, 3000);
        } else {
            self.apps.iter_mut().for_each(|a| (a.cpu, a.ram) = (0.0, 0));
        }
    }

    fn tick_clock(&mut self, cx: &mut Cx) {
        let t = crate::platform::local_time();
        self.bateria = crate::linux::stats::battery();
        // com a bateria ao lado, o relógio volta a dizer o dia da semana
        self.clock = clock_text(t.wHour, t.wMinute, t.wDayOfWeek, t.wDay, t.wMonth, self.bateria.filter(|_| !self.cfg.dock_battery).map(|b| b.percent));
        // acorda logo depois da virada do minuto
        cx.timer(T_RELOGIO, 60_050 - (t.wSecond as u32 % 60) * 1000 - t.wMilliseconds as u32);
        cx.redesenhar();
    }

    /// Vigia a lixeira e as pastas das pilhas; `outra_vez` refaz mesmo sem mudar a lista.
    fn vigiar(&mut self, outra_vez: bool) {
        let quero: Vec<PathBuf> = self.apps.iter().filter(|a| a.folder && !a.leaving).map(|a| PathBuf::from(&a.path)).collect();
        if !quero.is_empty() || self.cfg.dock_trash {
            if outra_vez || self.vigia.is_none() || quero != self.vigiadas {
                let px = (self.metrics(1.25).icon * 0.7).ceil() as u32;
                self.vigia = None; // a antiga sai antes
                self.vigia = sistema::Vigia::nova(quero.clone(), px);
            }
        } else {
            self.vigia = None;
        }
        self.vigiadas = quero;
    }

    // ---------- pintar ----------

    /// Guarda no renderizador os ícones que faltam: um no tamanho de repouso (copiado sem
    /// interpolar) e, com a lupa em uso, outro no tamanho máximo.
    fn carregar(&mut self, r: &mut Renderer, m: &Metrics) {
        let px = (m.icon.round() as u32, (m.icon * m.mag).ceil() as u32);
        if px != self.px {
            self.px = px;
            r.remove_prefix("dock:");
            r.remove_prefix("grande:");
            self.tried.clear();
        }
        for (k, (w, h, rgba)) in self.minis.drain(..) {
            r.add_rgba(&k, w, h, &rgba);
        }
        let lupa = self.mouse.is_some() || self.drag.is_some();
        let mut faltam: Vec<(String, Vec<String>)> = Vec::new();
        if self.cfg.dock_trash {
            let n = if self.trash_full { "user-trash-full" } else { "user-trash" };
            faltam.push((format!("trash:{}", self.trash_full as u8), vec![n.into(), "user-trash".into()]));
        }
        for a in &self.apps {
            if a.group.is_empty() && !a.spacer() {
                faltam.push((a.key.clone(), self.nomes_do_icone(a)));
            }
            for g in &a.group {
                if self.member(g).is_none() {
                    let p = lista::resolver(g);
                    faltam.push((p.key.clone(), self.nomes_do_icone(&p)));
                }
            }
        }
        for (chave, nomes) in faltam {
            for (pre, px) in [("dock", px.0), ("grande", px.1)] {
                let k = format!("{pre}:{chave}");
                if (pre == "grande" && !lupa) || r.has_image(&k) || !self.tried.insert(k.clone()) {
                    continue;
                }
                for n in &nomes {
                    if programas::icone(n, px).is_some_and(|p| r.add_icone(&k, &p, px)) {
                        break;
                    }
                }
            }
        }
    }

    fn nomes_do_icone(&self, a: &App) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(p) = &a.prog {
            v.push(p.icone.clone());
        }
        v.push(a.icone.clone());
        if a.folder {
            v.push("folder".into());
        } else if let Some(j) = a.wins.first().and_then(|w| self.aberta(*w)) {
            v.extend([j.icone.clone(), j.app_id.clone(), "application-x-executable".into()]);
        }
        v.retain(|n| !n.is_empty());
        v
    }

    /// A imagem para o tamanho atual da posição (`cur` = lupa).
    fn imagem(&self, r: &Renderer, chave: &str, cur: f32) -> String {
        let g = format!("grande:{chave}");
        if cur > 1.01 && r.tem_bitmap(&g) { g } else { format!("dock:{chave}") }
    }

    fn blur_on(&self, cx: &Cx) -> bool {
        self.cfg.dock_blur && cx.sabe_desfocar && self.theme_name() != "claro"
    }

    /// Tema agora: com música tocando (e a opção ligada), a cor da capa.
    fn theme_name(&self) -> &str {
        if self.cfg.music_color && self.music_col.is_some() && self.media.as_ref().is_some_and(|m| m.playing) { "musica" } else { &self.cfg.dock_theme }
    }

    fn itens(&self, r: &Renderer) -> Vec<ViewItem> {
        let slots = self.slots();
        let sep_a = self.sep_appear();
        let mut v: Vec<ViewItem> = Vec::with_capacity(slots.len());
        for (n, (k, ai)) in slots.iter().enumerate() {
            let mut it = match k {
                Kind::Trash => ViewItem::new(*k, "Lixeira", Some(self.imagem(r, &format!("trash:{}", self.trash_full as u8), self.trash_cur))),
                Kind::Paginas => ViewItem::new(*k, "Páginas", None),
                Kind::Tray => ViewItem::new(*k, "Bandeja", None),
                Kind::Tasks => ViewItem::new(*k, "Gerenciador de tarefas", None),
                Kind::Desktop => ViewItem::new(*k, "Mostrar a área de trabalho", None),
                Kind::Files => ViewItem::new(*k, "Arquivos", None),
                _ => ViewItem::new(*k, "", None),
            };
            match (k, ai) {
                (Kind::Sep, _) => {
                    // a divisória da lixeira/relógio fica sempre
                    let fim = !slots[n + 1..].iter().any(|s| matches!(s.0, Kind::Sep));
                    let tem_fim = slots.last().is_some_and(|s| !matches!(s.0, Kind::App | Kind::Space));
                    it.appear = if fim && tem_fim { 1.0 } else { sep_a };
                }
                (Kind::Clock, _) => match &self.timer {
                    Some((tempo, que, f)) => {
                        it.text = format!("{tempo}\n{que}");
                        it.progress = Some(*f);
                    }
                    None => it.text = self.clock.clone(),
                },
                (Kind::Battery, _) => {
                    if let Some(b) = self.bateria {
                        it.name = if b.charging { "Bateria · na tomada" } else { "Bateria" }.into();
                        (it.text, it.load, it.focused) = (format!("{}%", b.percent), b.percent as f32 / 100.0, b.charging);
                    }
                }
                (Kind::App, Some(i)) => {
                    let a = &self.apps[*i];
                    it.name = a.name.clone();
                    if a.group.is_empty() {
                        it.icon = Some(self.imagem(r, &a.key, a.cur * a.appear));
                        it.open = a.wins.len();
                    } else {
                        it.minis = a.group.iter().map(|g| self.imagem(r, &self.member(g).map_or_else(|| lista::resolver(g).key, |x| x.key.clone()), 1.0)).collect();
                        it.open = a.group.iter().filter(|g| self.member(g).is_some_and(|x| !x.wins.is_empty())).count();
                    }
                    if let Some(s) = a.launched.map(|t| t.elapsed().as_secs_f32()).filter(|s| *s < 6.0) {
                        it.hop = (s * std::f32::consts::PI * 1.6).sin().abs() * (-s * 0.35).exp();
                    }
                    if let Some(s) = a.attention.map(|t| t.elapsed().as_secs_f32()).filter(|s| *s < 2.6) {
                        it.hop = it.hop.max((s * std::f32::consts::PI * 2.0).sin().abs() * (1.0 - s / 2.6) * 0.85);
                    }
                    it.appear = a.appear;
                    it.focused = a.focused;
                    it.badge = self.badge_for(a);
                    it.progress = self.progress_for(a);
                    it.cover = self.cover_for(a);
                    it.privacy = self.privacy_for(a);
                    it.overlay = a.newest.as_ref().filter(|_| a.folder).map(|f| format!("stacktop:{}", f.display()));
                    if self.cfg.dock_load && !a.leaving {
                        it.load = a.load();
                    }
                    if it.load > 0.0 {
                        it.name = if a.cpu >= 0.25 { format!("{} · CPU {:.0}%", a.name, a.cpu * 100.0) } else { format!("{} · {:.1} GB", a.name, a.ram as f32 / 1024.0) };
                    }
                }
                _ => {}
            }
            v.push(it);
        }
        v
    }

    /// Só o disco, em cima do quadro anterior.
    fn girar(&mut self, r: &mut Renderer) {
        let Some((it, ir, fundo)) = &mut self.disco else { return };
        it.cover = Some(self.spin);
        r.repoe(fundo);
        let art = self.media.as_ref().and_then(|m| m.art.as_ref().map(|a| (m.art_id, a.as_slice())));
        let t = crate::ui::Theme::from(&self.cfg);
        dock::draw_icon(r, &dock::Paint { items: &[], scales: &[], hover: None, pressed: None, bg: t.bg, fg: t.fg, accent: t.accent, opacity: 1.0, highlight: 0.0, labels: false, drop: 0.0, art, drag: None, file_over: None, phase: 0.0, reflect: false, player: None }, it, *ir, 1.0);
    }

    fn pintar(&mut self, r: &mut Renderer, cx: &mut Cx, parada: bool) {
        let m = self.metrics(cx.s);
        self.carregar(r, &m);
        if std::mem::take(&mut self.capa_nova) {
            self.music_col = match self.media.as_ref().and_then(|m| m.art.as_ref().map(|a| (m.art_id, a.clone()))) {
                Some((id, a)) => r.art_color(id, &a),
                None => {
                    r.clear_image();
                    None
                }
            };
        }
        let theme = crate::ui::Theme::from(&self.cfg);
        let kinds = self.kinds();
        let hover = self.mouse.and_then(|(x, y)| dock::hit(&self.rects, &kinds, x, y, &self.bar)).filter(|i| self.app_at(*i).is_none_or(|ai| !self.apps[ai].leaving));
        let (bg, fg, mut opacity, highlight) = dock::theme_colors(self.theme_name(), theme.bg, theme.fg, self.cfg.dock_opacity.clamp(0.15, 1.0), self.music_col);
        let blur = self.blur_on(cx);
        if blur {
            // o desfoque já dá o fundo: a cor por cima fica mais leve
            opacity *= 0.62;
        }
        let mut itens = self.itens(r);
        let disco = itens.iter().position(|i| i.cover.is_some()).filter(|_| parada && self.spinning && self.mouse.is_none() && !itens.iter().any(|i| i.progress == Some(None)));
        if let Some(i) = disco {
            itens[i].oculto = true;
        }
        let art = self.media.as_ref().and_then(|m| m.art.clone().map(|a| (m.art_id, a)));
        let drag = self.drag.as_ref().filter(|d| d.active).and_then(|d| {
            let (x, y) = self.mouse?;
            Some((self.slot_of(self.apps.iter().position(|a| a.key == d.key)?)?, x, y, d.out))
        });
        let p = dock::Paint {
            items: &itens,
            scales: &self.scales(),
            hover,
            pressed: self.pressed,
            bg,
            fg,
            accent: theme.accent,
            opacity,
            highlight,
            labels: self.cfg.dock_labels && self.painel.is_none() && !self.menu,
            drop: self.drop,
            art: art.as_ref().map(|(id, a)| (*id, a.as_slice())),
            drag,
            file_over: self.file_over.or(self.merge_slot()),
            phase: self.born.elapsed().as_secs_f32(),
            reflect: self.cfg.dock_reflection,
            player: self.player_slot.zip(self.media.as_ref()).map(|(i, md)| (i, md.playing, md.title.as_str())),
        };
        // encostada num canto, a lupa empurra a barra para dentro em vez de sair da tela
        let appear: Vec<f32> = itens.iter().map(|i| i.appear).collect();
        let meia = dock::layout_a(&kinds, p.scales, &appear, &m, 0.0, 0.0).1.w / 2.0 + 4.0 * cx.s;
        let centro = self.centro(cx).min(cx.w - meia).max(meia);
        let (rects, bar) = dock::draw(r, &m, &p, cx.w, cx.h, centro);
        self.disco = disco.and_then(|i| Some((itens.swap_remove(i), rects[i], r.recorte(rects[i].inflate(10.0 * cx.s))?)));
        self.rects = rects;
        self.bar = bar;
        self.girar(r);
        self.contar_ao_compositor(blur, cx);
    }

    /// Área que recebe o mouse, desfoque e lugar dos ícones: só manda o que mudou.
    fn contar_ao_compositor(&mut self, blur: bool, cx: &mut Cx) {
        let ri = |r: Rect| [r.x.round() as i32, r.y.round() as i32, r.w.round() as i32, r.h.round() as i32];
        let bar = self.bar;
        let topo = self.rects.iter().map(|r| r.y).fold(bar.y, f32::min);
        // escondida, sobra uma tirinha na borda para chamar de volta
        let corpo = if self.autohide() && self.drop > 1.0 && !self.reveal {
            Rect::new(bar.x, cx.h - 3.0 * cx.s, bar.w, 3.0 * cx.s)
        } else {
            Rect::new(bar.x, topo, bar.w, (bar.y + bar.h).min(cx.h) - topo)
        };
        let player = self.player_slot.and_then(|i| self.rects.get(i)).map_or(Rect::default(), |rc| {
            let (pill, _) = dock::player_rects(*rc, cx.s, cx.w);
            let (e, d) = (pill.x.min(rc.x), (pill.x + pill.w).max(rc.x + rc.w));
            Rect::new(e, pill.y, d - e, rc.y - pill.y + 1.0)
        });
        let (a, b) = (ri(corpo), ri(player));
        let reg = [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]];
        if self.regiao != Some(reg) {
            self.regiao = Some(reg);
            cx.entrada([corpo, player].into_iter().filter(|r| r.w >= 1.0 && r.h >= 1.0).collect());
        }
        // embaixo da borda da tela não há o que desfocar
        let vis = Rect::new(bar.x, bar.y, bar.w, bar.h.min(cx.h - bar.y));
        let quero = (blur && vis.h > 4.0).then(|| ri(vis));
        if self.borrado != quero {
            self.borrado = quero;
            cx.desfoque(quero.map(|_| (vis, self.cfg.dock_radius * cx.s)));
        }
        if self.mouse.is_none() && self.drop < 1.0 {
            let mut v = Vec::new();
            if self.cfg.dock_genie {
                for (i, rc) in self.rects.iter().enumerate() {
                    if let Some(a) = self.app_at(i).map(|a| &self.apps[a]).filter(|a| a.appear >= 1.0) {
                        v.extend(a.wins.iter().map(|w| (*w, ri(*rc))));
                    }
                }
            }
            if v != self.icones_em {
                for (w, q) in v.iter().filter(|x| !self.icones_em.contains(x)) {
                    cx.icone_em(*w, Some(Rect::new(q[0] as f32, q[1] as f32, q[2] as f32, q[3] as f32)));
                }
                for (w, _) in self.icones_em.iter().filter(|x| !v.iter().any(|y| y.0 == x.0)) {
                    cx.icone_em(*w, None);
                }
                self.icones_em = v;
            }
        }
    }

    /// Um passo da animação (lupa, pulinho, entrar/sair, esconder). `true` = continua.
    fn step(&mut self, cx: &mut Cx) -> bool {
        let dt = self.last.elapsed().as_secs_f32().clamp(0.001, 0.05);
        self.last = Instant::now();
        let m = self.metrics(cx.s);
        let slots = self.slots();
        let mx = self.mouse.map(|(x, _)| x).filter(|_| self.drop < 1.0);
        let kinds = self.kinds();
        // com o mini player aberto a lupa fica presa no disco: seguindo o mouse, a pílula
        // andaria e o botão fugiria do clique
        let preso = self.player_slot.and_then(|i| dock::layout(&kinds, &vec![1.0; kinds.len()], &m, self.centro(cx), 0.0).0.get(i).map(|r| r.x + r.w / 2.0));
        let alvo = dock::targets(&kinds, &m, self.centro(cx), mx.map(|x| preso.unwrap_or(x)));
        let k = (dt * 16.0).min(1.0);
        let mut moving = false;
        let mut ease = |c: &mut f32, t: f32, k: f32, eps: f32| {
            let d = t - *c;
            if d.abs() > eps {
                *c += d * k;
                moving = true;
            } else {
                *c = t;
            }
        };
        for ((kind, ai), t) in slots.iter().zip(&alvo) {
            match (kind, ai) {
                (Kind::Start, _) => ease(&mut self.start_cur, *t, k, 0.002),
                (Kind::Files, _) => ease(&mut self.files_cur, *t, k, 0.002),
                (Kind::Trash, _) => ease(&mut self.trash_cur, *t, k, 0.002),
                (Kind::Paginas | Kind::Papeis | Kind::Tasks, _) => {
                    if let Some(i) = dock::botao(*kind) {
                        ease(&mut self.botoes_cur[i], *t, k, 0.002);
                    }
                }
                (Kind::App, Some(i)) => ease(&mut self.apps[*i].cur, *t, k, 0.002),
                _ => {}
            }
        }
        let ka = (dt * 9.0).min(1.0);
        for a in self.apps.iter_mut() {
            ease(&mut a.appear, if a.leaving { 0.0 } else { 1.0 }, ka, 0.01);
        }
        let antes = self.apps.len();
        self.apps.retain(|a| !(a.leaving && a.appear <= 0.0));
        if self.apps.len() != antes {
            self.place(cx);
        }
        // a borda de baixo da tela é o chão: some inteira, com a sombra
        let quer = if self.autohide() && !(self.reveal || self.mouse.is_some() || self.pressed.is_some() || self.file_over.is_some() || self.painel.is_some() || self.menu) { m.bar_h() + m.margin + 16.0 * cx.s } else { 0.0 };
        ease(&mut self.drop, quer, (dt * 12.0).min(1.0), 0.5);
        moving || self.apps.iter().any(|a| a.launched.is_some_and(|t| t.elapsed().as_secs_f32() < 6.0) || a.attention.is_some_and(|t| t.elapsed().as_secs_f32() < 2.6))
    }

    /// Capa girando ou barra sem total: repinta sozinha (devagar).
    fn update_spin(&mut self, cx: &mut Cx) {
        let capa = self.media.as_ref().is_some_and(|m| m.playing) && self.apps.iter().any(|a| self.cover_for(a).is_some());
        let sem_total = self.apps.iter().any(|a| matches!(self.progress_for(a), Some(None)));
        let quer = (capa || sem_total) && !self.fullscreen && self.drop < 1.0;
        if quer != self.spinning {
            self.spinning = quer;
            self.spin_last = Instant::now();
            if quer {
                cx.timer(T_GIRA, 40);
            } else {
                cx.parar_timer(T_GIRA);
            }
        }
    }

    // ---------- fazer ----------

    /// Clique na posição `i`: o que fazer.
    fn click(&mut self, i: usize) -> Do {
        match self.kinds().get(i) {
            Some(Kind::Start) => Do::Ilha(1),
            Some(Kind::Files) => Do::Arquivos,
            Some(Kind::Trash) => Do::Lixeira,
            Some(Kind::Tray) => Do::Bandeja,
            Some(Kind::Tasks) => Do::Tarefas,
            Some(Kind::Paginas) => Do::Ilha(11),
            Some(Kind::Clock) => Do::Calendario,
            Some(Kind::Battery) => Do::Bateria,
            Some(Kind::Desktop) => Do::Mesa,
            Some(Kind::App) => {
                let Some(ai) = self.app_at(i).filter(|a| !self.apps[*a].leaving) else { return Do::Nada };
                let a = &self.apps[ai];
                if a.appfolder() || a.folder {
                    return Do::Mostra(a.key.clone());
                }
                if !a.group.is_empty() {
                    // grupo: abre quem falta, traz os abertos
                    return Do::Varios(a.group.iter().map(|g| match self.member(g).and_then(|x| x.wins.first()) {
                        Some(w) => Do::Ativa(*w),
                        None => Do::Abre(g.clone()),
                    }).collect());
                }
                match a.wins.iter().position(|w| self.ativa() == Some(*w)) {
                    None if a.wins.is_empty() => Do::Abre(a.path.clone()),
                    None => Do::Ativa(a.wins[0]),
                    // já está na frente: uma janela minimiza, várias alternam
                    Some(_) if a.wins.len() == 1 => Do::Minimiza(a.wins[0]),
                    Some(p) => Do::Ativa(a.wins[(p + 1) % a.wins.len()]),
                }
            }
            _ => Do::Nada,
        }
    }

    fn fazer(&mut self, d: Do, cx: &mut Cx) {
        match d {
            Do::Nada => {}
            Do::Varios(v) => v.into_iter().for_each(|d| self.fazer(d, cx)),
            Do::Ilha(n) => crate::platform::post(0, WM_DOCK, n, 0),
            Do::Arquivos => crate::explorer::toggle(crate::ui::Theme::from(&self.cfg).accent),
            Do::Tarefas => self.fazer(Do::Ilha(10), cx),
            Do::Som => self.fazer(Do::Abre("kcm_pulseaudio.desktop".into()), cx),
            Do::DataHora => self.fazer(Do::Abre("kcm_clock.desktop".into()), cx),
            Do::Config if ILHA.load(Ordering::Relaxed) => crate::platform::post(0, WM_DOCK, 2, 0),
            Do::Config => crate::platform::open(&crate::config::path().to_string_lossy()),
            Do::Abre(pin) => {
                let alvo = lista::resolver(&pin);
                if let Some(a) = self.apps.iter_mut().find(|a| a.key == alvo.key || a.group.contains(&pin)) {
                    a.launched = Some(Instant::now());
                }
                match alvo.prog {
                    Some(p) => self.executar(&p, &p.exec, &[]),
                    None if alvo.folder => crate::explorer::open_folder(Path::new(&alvo.path), None),
                    None => sistema::falhou("Não consegui abrir", &format!("Não achei \"{pin}\". O programa pode ter sido removido.")),
                }
                cx.redesenhar();
            }
            Do::Exec(p, exec) => self.executar(&p, &exec, &[]),
            Do::Ativa(w) => cx.agir(w, Acao::Ativar),
            Do::Minimiza(w) => cx.agir(w, Acao::Minimizar),
            Do::Fecha(v) => v.into_iter().for_each(|w| cx.agir(w, Acao::Fechar)),
            Do::Forca(nome, v) => {
                // o PID vem da lista de agora: a janela pode ter fechado enquanto a pergunta estava aberta
                let pids: HashSet<u32> = v.iter().filter_map(|w| self.aberta(*w)).map(|j| j.pid).filter(|p| *p > 1 && *p != std::process::id()).collect();
                for p in pids {
                    crate::log(&format!("dock: forçou fechar {nome} ({p})"));
                    if unsafe { libc::kill(p as i32, libc::SIGKILL) } != 0 {
                        sistema::falhou("Não consegui fechar", &format!("{nome}: {}", std::io::Error::last_os_error()));
                    }
                }
            }
            Do::MinOutras(v) => {
                let abertas = self.abertas.clone();
                abertas.iter().filter(|j| !v.contains(&j.id) && !j.minimizada() && !j.fora_da_barra()).for_each(|j| cx.agir(j.id, Acao::Minimizar));
                if let Some(w) = v.first() {
                    cx.agir(*w, Acao::Ativar);
                }
            }
            Do::Arquivo(p) => crate::platform::open(&p.to_string_lossy()),
            Do::ArquivoCom(p, f) => self.executar(&p, &p.exec, &[f]),
            Do::Link(l) => crate::platform::open(&l),
            Do::Lixeira => crate::explorer::open_folder(&crate::explorer::lixeira::da_casa().join("files"), None),
            Do::Esvaziar => sistema::esvaziar_lixeira(),
            Do::Mesa => cx.mostrar_mesa(),
            Do::Calendario => {
                let t = crate::platform::local_time();
                let eventos = self.agenda.iter().take(4).cloned().collect();
                self.mostrar_painel("calendario", Kind::Clock, painel::Modo::Calendario { ano: t.wYear as i32, mes: t.wMonth as u32, hoje: t.wDay as u32, eventos }, cx);
            }
            Do::Bateria => self.mostrar_painel("bateria", Kind::Battery, painel::Modo::Bateria, cx),
            // já aberta: o clique fecha
            Do::Bandeja if self.painel.as_ref().is_some_and(|p| p.0 == "bandeja") => self.fechar_painel(),
            Do::Bandeja => sistema::bandeja(),
            Do::ItemBandeja(i, menu) => sistema::clicar_bandeja(i, menu),
            Do::Mostra(k) => self.mostrar_dentro(&k, cx),
            Do::Fixa(pin) => {
                let l = toggle_pin(&self.cfg.dock_apps, &pin);
                self.gravar_pins(l, cx);
            }
            Do::Espaco(k) => {
                if let Some(i) = self.apps.iter().position(|a| a.key == k) {
                    self.apps.insert(i + 1, App::new("spacer:novo".into(), "-".into(), String::new(), true));
                    self.save_pins(cx);
                }
            }
            Do::TiraEspaco(k) => {
                self.apps.retain(|a| a.key != k);
                self.save_pins(cx);
            }
            Do::DesfazPasta(k) => self.folder_dissolve(&k, cx),
            Do::TiraDaPasta(k, membro) => self.folder_remove(&k, &membro, cx),
            Do::GrupoNovo => {
                let mut g = groups(&self.cfg.dock_groups);
                let n = (1..).map(|n| format!("Grupo {n}")).find(|n| !g.iter().any(|x| x.0 == *n)).unwrap();
                // caminho com separador do grupo não cabe no formato: fica de fora
                let v = self.apps.iter().filter(|a| !a.wins.is_empty() && !a.path.is_empty() && a.group.is_empty() && !a.leaving && !a.path.contains([',', ';', '|', '\n'])).map(|a| a.path.clone()).collect();
                g.push((n, v));
                self.gravar_grupos(g, cx);
            }
            Do::GrupoTira(nome) => {
                let mut g = groups(&self.cfg.dock_groups);
                g.retain(|x| x.0 != nome);
                self.gravar_grupos(g, cx);
            }
        }
    }

    fn executar(&self, p: &Programa, exec: &str, arquivos: &[PathBuf]) {
        if let Err(e) = programas::abrir_exec(p, exec, arquivos) {
            sistema::falhou("Não consegui abrir", &e);
        }
    }

    fn gravar_grupos(&mut self, g: Vec<(String, Vec<String>)>, cx: &mut Cx) {
        self.cfg.dock_groups = g.iter().map(|(n, l)| format!("{n} = {}", l.join(", "))).collect::<Vec<_>>().join("; ");
        self.gravar("dock_groups", cx);
    }

    /// Salva a chave da config (a partir do que está no disco agora) e avisa a ilha.
    fn gravar(&mut self, chave: &str, cx: &mut Cx) {
        let (mut cfg, _) = crate::config::load();
        cfg.dock_apps = self.cfg.dock_apps.clone();
        cfg.dock_groups = self.cfg.dock_groups.clone();
        match crate::settings::save(&cfg, &[chave]) {
            Ok(()) => crate::platform::post(0, WM_DOCK, 3, 0),
            Err(e) => sistema::falhou("Não consegui salvar a dock", &e),
        }
        self.reorder = true;
        self.refresh();
        self.vigiar(false);
        self.place(cx);
        cx.redesenhar();
    }

    // ---------- painel e menu ----------

    /// Distância da borda de baixo da área livre até o topo da barra, em pixels lógicos.
    fn base(&self, cx: &Cx) -> f32 {
        let topo = self.metrics(cx.s);
        (topo.bar_h() + topo.margin) / cx.s - self.reserva.max(0) as f32 + 10.0
    }

    fn mostrar_painel(&mut self, chave: &str, onde: Kind, modo: painel::Modo, cx: &mut Cx) {
        let i = self.kinds().iter().position(|k| *k == onde);
        self.mostrar_painel_em(chave, i, modo, cx);
    }

    fn mostrar_painel_em(&mut self, chave: &str, slot: Option<usize>, modo: painel::Modo, cx: &mut Cx) {
        if self.painel.as_ref().is_some_and(|p| p.0 == chave) {
            return self.fechar_painel(); // segundo clique fecha
        }
        let centro = slot.and_then(|i| self.rects.get(i)).map_or(cx.w / 2.0, |r| r.x + r.w / 2.0) / cx.s;
        let t = crate::ui::Theme::from(&self.cfg);
        let (bg, fg) = match self.theme_name() {
            "vidro" | "glass" => ([0.12, 0.12, 0.14, 1.0], [1.0; 4]),
            n => {
                let c = dock::theme_colors(n, t.bg, t.fg, 1.0, self.music_col);
                (c.0, c.1)
            }
        };
        let de_janelas = matches!(modo, painel::Modo::Janelas { .. });
        self.painel = Some((chave.into(), de_janelas));
        cx.parar_timer(T_JANELAS);
        painel::mostrar(painel::Pedido { chave: chave.into(), modo, centro, base: self.base(cx), cores: (bg, fg, t.accent), fonte: self.cfg.font_family.clone() });
        cx.redesenhar();
    }

    fn fechar_painel(&mut self) {
        if self.painel.is_some() {
            painel::some();
        }
    }

    /// Janelas abertas do app `ai`.
    fn mostrar_janelas(&mut self, ai: usize, cx: &mut Cx) {
        let a = &self.apps[ai];
        if a.wins.is_empty() || a.leaving || self.painel.as_ref().is_some_and(|p| p.0 == a.key) {
            return;
        }
        let lista = a.wins.iter().filter_map(|w| self.aberta(*w)).take(6).map(|j| painel::Miniatura { id: j.id, uuid: j.uuid.clone(), titulo: j.titulo.clone(), minimizada: j.minimizada() }).collect();
        let icone = self.nomes_do_icone(a).iter().find_map(|n| programas::icone(n, 55));
        let (k, slot) = (a.key.clone(), self.slot_of(ai));
        self.mostrar_painel_em(&k, slot, painel::Modo::Janelas { icone, lista }, cx);
    }

    /// A pilha de uma pasta ou os apps de uma pasta de apps.
    fn mostrar_dentro(&mut self, k: &str, cx: &mut Cx) {
        let Some(ai) = self.apps.iter().position(|a| a.key == k && !a.leaving) else { return };
        let a = &self.apps[ai];
        let modo = if a.folder {
            let pasta = PathBuf::from(&a.path);
            painel::Modo::Pilha { nome: a.name.clone(), arquivos: recent_files(&pasta, 12), pasta }
        } else {
            let membro = |g: &String| {
                let fora = lista::resolver(g);
                let x = self.member(g).unwrap_or(&fora);
                painel::Membro { nome: x.name.clone(), pin: g.clone(), janela: x.wins.first().copied(), icone: self.nomes_do_icone(x).iter().find_map(|n| programas::icone(n, 55)) }
            };
            painel::Modo::Apps { nome: a.name.clone(), itens: a.group.iter().map(membro).collect() }
        };
        self.mostrar_painel_em(k, self.slot_of(ai), modo, cx);
    }

    fn abrir_menu(&mut self, l: menus::Linhas, centro: f32, cx: &mut Cx) {
        self.fechar_painel();
        self.menu = true;
        menus::abrir(l, centro, (self.base(cx) - 6.0).max(0.0), crate::ui::Theme::from(&self.cfg).accent, &self.cfg.font_family);
        cx.redesenhar();
    }

    /// Menu do botão direito em cima da posição `i`.
    fn menu_de(&mut self, i: usize, cx: &mut Cx) {
        use crate::ui::{G_ADD, G_CLOSE};
        const PASTA: char = '\u{E8B7}';
        const FIXAR: char = '\u{E718}';
        const LIXO: char = '\u{E74D}';
        const ENGRENAGEM: char = '\u{E713}';
        let mut l = menus::Linhas::default();
        let app = self.app_at(i).filter(|a| !self.apps[*a].leaving).map(|a| &self.apps[a]);
        match (self.kinds()[i], app) {
            (Kind::Trash, _) => {
                l.por("Abrir a Lixeira", Some(PASTA), Do::Lixeira);
                let cheia = self.trash_full;
                let x = l.por("Esvaziar a Lixeira…", Some(LIXO), Do::Esvaziar);
                (x.perigo, x.desligado) = (true, !cheia);
            }
            (Kind::Tray, _) => drop(l.por("Configurações de som", Some(crate::ui::G_SPEAKER), Do::Som)),
            (Kind::Clock, _) => {
                l.por("Calendário", Some('\u{E787}'), Do::Calendario);
                if ILHA.load(Ordering::Relaxed) {
                    l.por(if self.focusing() { "Pausar o foco" } else { "Começar o foco" }, None, Do::Ilha(9));
                }
                l.por("Ajustar data e hora", Some(ENGRENAGEM), Do::DataHora);
            }
            (Kind::Battery, _) => drop(l.por("Detalhes da bateria", None, Do::Bateria)),
            (Kind::Desktop | Kind::Tasks | Kind::Paginas | Kind::Sep, _) => {}
            (_, Some(a)) if a.appfolder() => {
                l.por("Abrir a pasta", Some(PASTA), Do::Mostra(a.key.clone()));
                l.por("Desfazer a pasta", None, Do::DesfazPasta(a.key.clone()));
            }
            (_, Some(a)) if a.spacer() => drop(l.por("Remover espaçador", Some(G_CLOSE), Do::TiraEspaco(a.key.clone()))),
            (_, Some(a)) => {
                l.rotulo(&a.name);
                l.linha();
                if a.folder {
                    l.por("Abrir a pasta", Some(PASTA), Do::Arquivo(PathBuf::from(&a.path)));
                } else if !a.path.is_empty() && a.group.is_empty() {
                    l.por(if a.wins.is_empty() { "Abrir" } else { "Abrir outra vez" }, Some(G_ADD), Do::Abre(a.path.clone()));
                }
                if let Some(p) = &a.prog {
                    for (nome, exec) in p.acoes.iter().take(10) {
                        l.por(nome, None, Do::Exec(Box::new((**p).clone()), exec.clone()));
                    }
                    let exe = p.exec.split_whitespace().next().unwrap_or("").trim_matches('"').rsplit('/').next().unwrap_or("").to_string();
                    let rec = sistema::recentes(&p.id, &exe, 6);
                    if !rec.is_empty() {
                        l.linha();
                        l.rotulo("Recentes");
                        for f in rec {
                            let nome: String = f.file_name().map(|n| n.to_string_lossy().chars().take(48).collect()).unwrap_or_default();
                            // abre com este programa, não com o padrão do tipo
                            l.por(&nome, Some('\u{E8A5}'), Do::ArquivoCom(p.clone(), f));
                        }
                    }
                }
                if self.media.as_ref().is_some_and(|m| a.matches(&m.app)) && ILHA.load(Ordering::Relaxed) {
                    let toca = self.media.as_ref().is_some_and(|m| m.playing);
                    l.linha();
                    l.por(if toca { "Pausar" } else { "Tocar" }, Some(if toca { '\u{E769}' } else { '\u{E768}' }), Do::Ilha(4));
                    l.por("Próxima música", Some('\u{E893}'), Do::Ilha(5));
                    l.por("Música anterior", Some('\u{E892}'), Do::Ilha(6));
                }
                l.linha();
                if !a.path.is_empty() {
                    l.por(if a.pinned { "Desafixar da dock" } else { "Fixar na dock" }, Some(FIXAR), Do::Fixa(a.path.clone()));
                }
                if a.pinned && a.path.is_empty() {
                    l.por("Remover o grupo", None, Do::GrupoTira(a.name.clone()));
                } else if a.pinned {
                    l.por("Espaçador depois", None, Do::Espaco(a.key.clone()));
                }
                if !a.wins.is_empty() {
                    l.linha();
                    l.por("Minimizar as outras janelas", None, Do::MinOutras(a.wins.clone()));
                    let t = if a.wins.len() == 1 { "Fechar".to_string() } else { format!("Fechar {} janelas", a.wins.len()) };
                    l.por(&t, Some(G_CLOSE), Do::Fecha(a.wins.clone()));
                    l.por("Forçar o encerramento…", None, Do::Forca(a.name.clone(), a.wins.clone())).perigo = true;
                }
            }
            (k, None) => {
                l.por(if k == Kind::Files { "Abrir os arquivos" } else { "Abrir o lançador" }, None, if k == Kind::Files { Do::Arquivos } else { Do::Ilha(1) });
                l.linha();
                if self.apps.iter().filter(|a| !a.wins.is_empty() && !a.path.is_empty()).count() >= 2 {
                    l.por("Novo grupo com os apps abertos", Some(G_ADD), Do::GrupoNovo);
                }
                for (nome, qual) in [("Downloads", "DOWNLOAD"), ("Documentos", "DOCUMENTS")] {
                    if let Some(p) = crate::linux::pastas::de(qual).map(|p| folder_key(&p)).filter(|p| !pins(&self.cfg.dock_apps).contains(p)) {
                        l.por(&format!("Fixar a pilha de {nome}"), Some(FIXAR), Do::Fixa(p));
                    }
                }
            }
        }
        l.linha();
        l.por("Configurações da dock", Some(ENGRENAGEM), Do::Config);
        let c = self.rects.get(i).map_or(cx.w / 2.0, |r| r.x + r.w / 2.0) / cx.s;
        self.abrir_menu(l, c, cx);
    }

    // ---------- mouse ----------

    fn em(&self, x: f32, y: f32) -> Option<usize> {
        dock::hit(&self.rects, &self.kinds(), x, y, &self.bar)
    }

    /// Mini player: `Some(Some(botão))` num botão, `Some(None)` na pílula ou no vão até o disco.
    fn player_hit(&self, x: f32, y: f32, cx: &Cx) -> Option<Option<usize>> {
        let rc = self.rects.get(self.player_slot?)?;
        let (pill, btn) = dock::player_rects(*rc, cx.s, cx.w);
        let (e, d) = (pill.x.min(rc.x), (pill.x + pill.w).max(rc.x + rc.w));
        (pill.contains(x, y) || (x >= e && x < d && y >= pill.y && y < rc.y)).then(|| btn.iter().position(|b| b.contains(x, y)))
    }

    fn moveu(&mut self, x: f32, y: f32, cx: &mut Cx) {
        self.mouse = Some((x, y));
        cx.redesenhar();
        cx.parar_timer(T_SOME);
        self.reveal = true;
        if self.drag.is_some() {
            return self.drag_move(x, y, cx);
        }
        let slot = self.em(x, y);
        // em cima do disco da música: abre o mini player, que fica enquanto o mouse estiver nele
        let disco = slot.filter(|i| self.app_at(*i).is_some_and(|a| self.cover_for(&self.apps[a]).is_some()));
        self.player_slot = disco.or(self.player_slot.filter(|_| self.player_hit(x, y, cx).is_some()));
        if slot == self.hover_slot {
            return;
        }
        self.hover_slot = slot;
        let app = slot.and_then(|i| self.app_at(i)).filter(|a| !self.apps[*a].wins.is_empty() && !self.apps[*a].folder);
        cx.parar_timer(T_JANELAS);
        match &self.painel {
            // já mostrando janelas: troca na hora
            Some((k, true)) => match app {
                Some(a) if self.apps[a].key == *k => painel::fica(),
                Some(a) => self.mostrar_janelas(a, cx),
                None if slot.is_some() => self.fechar_painel(),
                None => painel::sai(),
            },
            Some((k, false)) => {
                let dono = slot.is_some_and(|i| match self.app_at(i) {
                    Some(a) => self.apps[a].key == *k,
                    None => matches!((self.kinds()[i], k.as_str()), (Kind::Clock, "calendario") | (Kind::Battery, "bateria") | (Kind::Tray, "bandeja")),
                });
                if dono { painel::fica() } else { painel::sai() }
            }
            None if self.cfg.dock_peek && app.is_some() && self.player_slot.is_none() && !self.menu => cx.timer(T_JANELAS, 450),
            None => {}
        }
    }

    fn saiu(&mut self, cx: &mut Cx) {
        self.mouse = None;
        self.pressed = None;
        self.hover_slot = None;
        self.player_slot = None;
        self.file_over = None;
        cx.parar_timer(T_JANELAS);
        cx.parar_timer(T_MOLA);
        if self.painel.is_some() {
            painel::sai();
        }
        if self.autohide() {
            cx.timer(T_SOME, 700);
        }
        cx.redesenhar();
    }

    fn rodou(&mut self, x: f32, y: f32, dy: f32, cx: &mut Cx) {
        // touchpad manda pedacinhos: junta até dar um dente
        self.roda += dy;
        if self.roda.abs() < 1.0 {
            return;
        }
        let d = std::mem::take(&mut self.roda).trunc();
        let Some(i) = self.em(x, y) else { return };
        if self.kinds()[i] == Kind::Tray {
            return crate::platform::post(0, WM_DOCK, 8, (d * 120.0) as isize);
        }
        let Some(a) = self.app_at(i).map(|a| &self.apps[a]).filter(|a| !a.leaving && a.group.is_empty() && !a.folder && !a.spacer()) else { return };
        let musica = self.media.as_ref().is_some_and(|m| a.matches(&m.app));
        if a.wins.len() >= 2 && !musica {
            // várias janelas: a roda passa por elas
            let n = a.wins.len();
            let w = match a.wins.iter().position(|w| self.ativa() == Some(*w)) {
                Some(p) if d < 0.0 => a.wins[(p + 1) % n],
                Some(p) => a.wins[(p + n - 1) % n],
                None => a.wins[0],
            };
            return cx.agir(w, Acao::Ativar);
        }
        *WHEEL_APP.lock().unwrap() = if musica { self.media.as_ref().map(|m| m.app.clone()).unwrap_or_default() } else { a.alvo().stem };
        crate::platform::post(0, WM_DOCK, 7, (d * 120.0) as isize);
    }

    fn ler_recado(&mut self, r: Recado, cx: &mut Cx) {
        match r {
            // a ilha repete o mesmo a cada segundo: igual não repinta
            Recado::Status(s) if s == self.status => return,
            Recado::Midia(m) if m == self.media => return,
            Recado::Timer(t) if t == self.timer => return,
            Recado::Agenda(l) if l == self.agenda => return,
            Recado::Config(c) => {
                self.reorder |= self.cfg.dock_apps != c.dock_apps;
                self.fonte_nova |= self.cfg.font_family != c.font_family;
                self.cfg = *c;
                self.tried.clear();
                self.conhecidos.clear();
                self.refresh();
                self.vigiar(false);
                self.ligar_tempos(cx);
                self.place(cx);
            }
            Recado::Status(s) => self.status = s,
            Recado::Energia => {
                if !self.fullscreen {
                    self.tick_clock(cx);
                }
            }
            Recado::Midia(m) => {
                if self.media.is_none() || m.is_none() {
                    self.player_slot = None;
                }
                self.capa_nova |= self.media.as_ref().map(|m| (m.art_id, m.art.is_some())) != m.as_ref().map(|m| (m.art_id, m.art.is_some()));
                self.media = m;
            }
            Recado::Timer(t) => {
                let era = self.focusing();
                self.timer = t;
                // entrou ou saiu do foco: a dock desce ou volta
                self.reveal &= self.focusing() == era;
            }
            Recado::Agenda(l) => self.agenda = l,
            Recado::Chama(h) => self.chamar(|a| a.key == h || a.matches(&h)),
            Recado::Download(p) => {
                let k = folder_key(Path::new(&p));
                let alvo = self.apps.iter().find(|a| a.key == k).or_else(|| self.apps.iter().find(|a| !a.wins.is_empty() && a.navegador())).map(|a| a.key.clone());
                self.chamar(|a| Some(&a.key) == alvo.as_ref());
            }
            Recado::Nth(n) => {
                let s = self.slots().iter().enumerate().filter(|(_, (k, a))| *k == Kind::App && a.is_some_and(|a| !self.apps[a].leaving)).map(|x| x.0).nth(n.wrapping_sub(1));
                if let Some(i) = s {
                    let d = self.click(i);
                    self.fazer(d, cx);
                }
            }
            Recado::Faz(d) => self.fazer(d, cx),
            Recado::PainelFechou(k) => {
                if self.painel.as_ref().is_some_and(|p| p.0 == k) {
                    self.painel = None;
                    self.volta_a_esconder(cx);
                }
            }
            Recado::MenuFechou => {
                self.menu = false;
                self.volta_a_esconder(cx);
            }
            Recado::MenuMembro { pasta, nome, pin, x } => {
                let mut l = menus::Linhas::default();
                l.por(&format!("Abrir {nome}"), Some(crate::ui::G_ADD), Do::Abre(pin.clone()));
                l.por("Tirar da pasta", None, Do::TiraDaPasta(pasta, pin));
                self.abrir_menu(l, x, cx);
            }
            Recado::Bandeja(v) => self.mostrar_painel("bandeja", Kind::Tray, painel::Modo::Bandeja(v), cx),
            Recado::Pastas { cheia, topo, minis } => {
                self.trash_full = cheia;
                self.minis.extend(minis);
                for a in self.apps.iter_mut().filter(|a| a.folder) {
                    if let Some(t) = topo.get(Path::new(&a.path)) {
                        a.newest = t.clone();
                    }
                }
            }
            Recado::Revigiar => self.vigiar(true),
            Recado::Anuncio(app, x) => {
                let antes = self.anuncios.insert(app.clone(), x.clone());
                if x.urgente && !antes.is_some_and(|a| a.urgente) {
                    self.chamar(|a| a.key == app);
                }
            }
        }
        self.tudo = true;
        self.update_spin(cx);
        cx.redesenhar();
    }

    /// Fechou o painel ou o menu e o mouse não está aqui: esconde de novo.
    fn volta_a_esconder(&mut self, cx: &mut Cx) {
        if self.autohide() && self.mouse.is_none() {
            cx.timer(T_SOME, 700);
        }
    }

    fn chamar(&mut self, qual: impl Fn(&App) -> bool) {
        self.apps.iter_mut().filter(|a| !a.leaving && !a.focused && qual(a)).for_each(|a| a.attention = Some(Instant::now()));
    }
}

impl Janela for Dock {
    fn antes(&mut self, cx: &mut Cx) {
        cx.so = self.disco.as_ref().filter(|_| !self.tudo && !self.fullscreen).map(|d| Rect::new(d.2 .0 as f32, d.2 .1 as f32, d.2 .2.width() as f32, d.2 .2.height() as f32));
    }

    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx) {
        if self.fullscreen {
            return; // ninguém vê: nem anima
        }
        if cx.so.is_some() {
            return self.girar(r);
        }
        if std::mem::take(&mut self.fonte_nova) {
            r.set_font(&self.cfg.font_family);
        }
        let anda = self.step(cx);
        self.pintar(r, cx, !anda);
        self.tudo = anda;
        if anda {
            cx.redesenhar();
        } else if let Some((x, y)) = self.mouse.filter(|(x, y)| self.em(*x, *y) != self.hover_slot) {
            // a lupa assentou e outro ícone parou embaixo do mouse
            self.moveu(x, y, cx);
        }
    }

    fn evento(&mut self, e: Evento, cx: &mut Cx) {
        // recado repetido não conta (`ler_recado` marca os que mudam algo)
        self.tudo |= !matches!(e, Evento::Timer(T_GIRA) | Evento::Aviso(RECADO, ..));
        match e {
            Evento::Aviso(RECADO, ..) => {
                let v = std::mem::take(&mut *CAIXA.lock().unwrap());
                v.into_iter().for_each(|r| self.ler_recado(r, cx));
            }
            Evento::Abertas(l) => {
                self.abertas = l.unwrap_or_default();
                let mudou = self.refresh();
                self.ready = true;
                let cheia = self.tem_tela_cheia(cx);
                if cheia != self.fullscreen {
                    self.fullscreen = cheia;
                    if cheia {
                        self.fechar_painel();
                        self.mouse = None;
                        self.regiao = None;
                        cx.entrada(Vec::new());
                    }
                    self.ligar_tempos(cx);
                }
                if mudou {
                    self.place(cx);
                }
                self.update_spin(cx);
                cx.redesenhar();
            }
            Evento::Tamanho => {
                self.place(cx);
                cx.redesenhar();
            }
            Evento::Mover { x, y } => self.moveu(x, y, cx),
            Evento::Sair => {
                if !self.drag.as_ref().is_some_and(|d| d.active) {
                    self.drag = None;
                    self.saiu(cx);
                }
            }
            Evento::Apertar { x, y, botao, .. } => {
                if self.menu {
                    janelas::fechar(menus::CHAVE);
                }
                if botao != Botao::Esq || self.player_hit(x, y, cx).is_some() {
                    return;
                }
                self.pressed = self.em(x, y);
                cx.parar_timer(T_JANELAS);
                if let Some(a) = self.pressed.and_then(|i| self.app_at(i)).map(|a| &self.apps[a]).filter(|a| !a.leaving && (a.group.is_empty() || a.appfolder())) {
                    self.drag = Some(Drag { key: a.key.clone(), start: (x, y), active: false, out: false, changed: false, merge: None });
                }
                cx.redesenhar();
            }
            Evento::Soltar { x, y, botao: Botao::Esq } => {
                cx.redesenhar();
                if let Some(b) = self.player_hit(x, y, cx) {
                    (self.drag, self.pressed) = (None, None);
                    if let Some(b) = b {
                        self.fazer(Do::Ilha([6, 4, 5][b]), cx);
                    }
                    return;
                }
                let arrastou = self.drag.as_ref().is_some_and(|d| d.active);
                self.drag_end(cx);
                let era = self.pressed.take();
                if arrastou {
                    // soltou fora da dock: o compositor não manda outro "saiu"
                    if self.em(x, y).is_none() {
                        self.saiu(cx);
                    }
                    return;
                }
                let Some(i) = self.em(x, y).filter(|i| Some(*i) == era) else { return };
                let d = self.click(i);
                // clique fecha as janelas do app (pilha, calendário e bandeja abrem e fecham sozinhos)
                if !matches!(d, Do::Mostra(_) | Do::Calendario | Do::Bandeja) {
                    self.fechar_painel();
                }
                self.fazer(d, cx);
            }
            Evento::Soltar { x, y, botao: Botao::Dir } => {
                if let Some(i) = self.em(x, y) {
                    self.menu_de(i, cx);
                }
            }
            // meio: abre outra janela do app
            Evento::Soltar { x, y, botao: Botao::Meio } => {
                let a = self.em(x, y).and_then(|i| self.app_at(i)).map(|a| &self.apps[a]);
                if let Some(a) = a.filter(|a| !a.path.is_empty() && !a.spacer() && !a.leaving && !a.appfolder()) {
                    self.fazer(Do::Abre(a.path.clone()), cx);
                }
            }
            Evento::Roda { x, y, dy, .. } => self.rodou(x, y, dy, cx),
            Evento::ArrastoSobre { x, y } => self.arquivo_sobre(x, y, cx),
            Evento::ArrastoSaiu => self.saiu(cx),
            Evento::Largou { x, y, dados } => self.largou(x, y, dados.arquivos, cx),
            Evento::Timer(T_RELOGIO) => self.tick_clock(cx),
            Evento::Timer(T_CARGA) => {
                if self.sample_load() {
                    cx.redesenhar();
                }
            }
            Evento::Timer(T_GIRA) => {
                let dt = self.spin_last.elapsed().as_secs_f32().min(0.2);
                self.spin_last = Instant::now();
                if self.media.as_ref().is_some_and(|m| m.playing) {
                    // uma volta a cada 10 s
                    self.spin = (self.spin + dt * std::f32::consts::TAU / 10.0) % std::f32::consts::TAU;
                }
                cx.redesenhar();
            }
            Evento::Timer(T_SOME) => {
                cx.parar_timer(T_SOME);
                self.reveal = false;
                cx.redesenhar();
            }
            Evento::Timer(T_JANELAS) => {
                cx.parar_timer(T_JANELAS);
                if self.pressed.is_none() && self.mouse.is_some() {
                    if let Some(a) = self.hover_slot.and_then(|i| self.app_at(i)) {
                        self.mostrar_janelas(a, cx);
                    }
                }
            }
            Evento::Timer(T_JUNTA) => {
                cx.parar_timer(T_JUNTA);
                cx.redesenhar();
            }
            Evento::Timer(T_MOLA) => {
                cx.parar_timer(T_MOLA);
                if let Some(w) = self.file_over.and_then(|i| self.app_at(i)).and_then(|a| self.apps[a].wins.first()) {
                    cx.agir(*w, Acao::Ativar);
                }
            }
            _ => {}
        }
    }

    fn fechando(&mut self, _: &mut Cx) -> bool {
        // fechada pelo compositor (monitor desligado): a próxima `configure` abre outra
        LIGADA.store(false, Ordering::Relaxed);
        true
    }
}

#[cfg(test)]
mod testes;
