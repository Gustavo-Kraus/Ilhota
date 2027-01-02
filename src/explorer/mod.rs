//! Explorador de arquivos da Ilhota (Alt+X). Uma janela comum (aparece no
//! Alt+Tab), desenhada com o mesmo renderizador da ilha. Só existe enquanto
//! está aberta: fechar devolve toda a memória.

#[cfg(windows)]
mod arquivos;
#[cfg(target_os = "linux")]
#[path = "arquivos_linux.rs"]
mod arquivos;
pub mod batch;
mod busca;
mod comandos;
mod desenho;
#[cfg(windows)]
pub mod dnd;
mod editar;
mod entrada;
pub mod fs;
#[cfg(windows)]
#[path = "fs_windows.rs"]
mod fs_sis;
#[cfg(target_os = "linux")]
#[path = "fs_linux.rs"]
mod fs_sis;
mod grade;
mod icones;
#[cfg(target_os = "linux")]
mod icones_linux;
#[cfg(windows)]
mod janela;
#[cfg(target_os = "linux")]
#[path = "janela_linux.rs"]
mod janela;
#[cfg(target_os = "linux")]
pub(crate) mod lixeira;
#[cfg(target_os = "linux")]
pub(crate) mod miniaturas;
mod filtros;
mod mapa;
mod navegar;
#[cfg(target_os = "linux")]
mod operacoes;
#[cfg(windows)]
mod pares;
mod previa;
pub(crate) use previa::text_preview;
#[cfg(target_os = "linux")]
mod propriedades;
mod selecao;
#[cfg(windows)]
pub mod seletor;
#[cfg(target_os = "linux")]
#[path = "seletor_linux.rs"]
mod seletor;
#[cfg(windows)]
pub mod shell;
#[cfg(target_os = "linux")]
#[path = "shell_linux.rs"]
pub mod shell;
pub mod sizes;
#[cfg(target_os = "linux")]
mod trabalhos;
#[cfg(target_os = "linux")]
mod unidades;
#[cfg(windows)]
#[path = "vigia_windows.rs"]
mod vigia;
#[cfg(target_os = "linux")]
#[path = "vigia_linux.rs"]
mod vigia;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

#[cfg(windows)]
use windows::core::HSTRING;
#[cfg(windows)]
use windows::Win32::Foundation::*;
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::*;
#[cfg(windows)]
use windows::Win32::System::Threading::SetEvent;
#[cfg(windows)]
use windows::Win32::UI::Input::KeyboardAndMouse::*;
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::*;
#[cfg(target_os = "linux")]
use janela::*;
#[cfg(target_os = "linux")]
#[allow(unused_imports)] // a ilha usa
pub use janela::{is_open, open_at, open_folder, set_phone, show, toggle};

use crate::render::{Color, Rect, Renderer};
use fs::{Cloud, Entry, SortKey};
#[cfg(windows)]
use janela::create;

const WM_DIRCHANGED: u32 = WM_APP + 50;
/// Uma pasta lida em segundo plano chegou (ver `Explorer::ler`).
const WM_LISTA: u32 = WM_APP + 58;
const T_REFRESH: usize = 1;
const T_PREVIEW: usize = 2;
/// Gira o "carregando" enquanto há ícones/miniaturas a caminho.
const T_GIRAR: usize = 3;
const WM_SEARCH: u32 = WM_APP + 51;
#[cfg(windows)]
const WM_QUICK: u32 = WM_APP + 52;
const WM_SIZES: u32 = WM_APP + 53;
const WM_SORTMENU: u32 = WM_APP + 54;
/// Fica em UI::Controls no windows-rs (feature que não usamos).
#[cfg(windows)]
const WM_MOUSELEAVE: u32 = 0x02A3;
/// Parou de digitar na busca: procura nas subpastas sozinho.
const T_DEEP: usize = 4;
const T_UNDO: usize = 5;
/// Relê a cesta e os celulares de tempos em tempos (a pintura só lê a cópia).
#[cfg(windows)]
const T_CACHES: usize = 6;
#[cfg(windows)]
const CACHES_MS: u32 = 3000;
/// Chegou/saiu aparelho: relê as unidades depois de uma pausa (ver janela.rs).
#[cfg(windows)]
const T_DEVICES: usize = 8;
/// Tenta de novo entregar o resultado de compactar/extrair (janela ocupada com menu).
const T_ARQUIVO: usize = 9;
/// Apaga o aviso da barra de status depois de um tempo (no Linux, em janela_linux.rs).
#[cfg(windows)]
const T_ERRO: usize = 11;
/// Confere a pasta que está demorando (a mensagem se perde com a janela ocupada).
const T_LISTA: usize = 12;
/// A cesta mudou em outra janela: relê.
const WM_CACHES: u32 = WM_APP + 55;
/// Compactar/extrair terminou (o resultado está em `Explorer::arquivo`).
const WM_ARQUIVO: u32 = WM_APP + 57;
/// Quanto tempo a barra "Desfazer" fica à mostra.
const UNDO_SECS: u64 = 10;

// medidas em px lógicos
const TABS_H: f32 = 38.0;
const TOOL_H: f32 = 48.0;
/// Barra de comandos (Nova pasta, recortar, copiar...).
const CMD_H: f32 = 44.0;
/// Espaço entre os cartões (lista, prévia) e a borda.
const GAP: f32 = 8.0;
const SIDE_W: f32 = 232.0;
const PREV_W: f32 = 380.0;
const PREV_HEAD: f32 = 40.0;
const HEAD_H: f32 = 32.0;
const ROW_H: f32 = 32.0;
const STATUS_H: f32 = 28.0;
const SIDE_ROW: f32 = 30.0;
const TILE_W: f32 = 124.0;
const TILE_H: f32 = 156.0;
const THUMB: f32 = 92.0;
const DRAG_START: f32 = 6.0;

const G_BACK: char = '\u{E72B}';
const G_FWD: char = '\u{E72A}';
const G_UP: char = '\u{E74A}';
const G_REFRESH: char = '\u{E72C}';
const G_SEARCH: char = '\u{E721}';
const G_CLOUD: char = '\u{E753}';
const G_CHECK: char = '\u{E73E}';
const G_PC: char = '\u{E7F8}';
const G_DRIVE: char = '\u{EDA2}';
const G_SORT_UP: char = '\u{E70E}';
const G_SORT_DOWN: char = '\u{E70D}';
use crate::ui::G_CLOSE;
const G_ADD: char = '\u{E710}';
const G_LIST: char = '\u{E8FD}';
const G_GRID: char = '\u{E80A}';
const G_EYE: char = '\u{E7B3}';

struct Pal {
    /// Barra de ferramentas/comandos e a aba ativa.
    bar: Color,
    /// Sombra/realce em cima dos cartões (barra "Desfazer").
    raised: Color,
    bg: Color,
    side: Color,
    panel: Color,
    fg: Color,
    dim: Color,
    line: Color,
    hover: Color,
    sel: Color,
    accent: Color,
    field: Color,
}

impl Pal {
    fn new(accent: Color) -> Pal {
        // camadas: fundo (abas e lateral) < barras < cartões (lista e prévia)
        Pal {
            bar: [0.118, 0.122, 0.138, 1.0],
            raised: [0.2, 0.205, 0.228, 1.0],
            bg: [0.137, 0.141, 0.16, 1.0],
            side: [0.078, 0.081, 0.093, 1.0],
            panel: [0.137, 0.141, 0.16, 1.0],
            fg: [0.94, 0.94, 0.96, 1.0],
            dim: [0.6, 0.61, 0.66, 1.0],
            line: [1.0, 1.0, 1.0, 0.065],
            hover: [1.0, 1.0, 1.0, 0.055],
            sel: [accent[0], accent[1], accent[2], 0.22],
            accent,
            field: [1.0, 1.0, 1.0, 0.055],
        }
    }
    fn rgb(c: Color) -> u32 {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
        b(c[0]) | b(c[1]) << 8 | b(c[2]) << 16
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Back,
    Fwd,
    Up,
    Refresh,
    Address,
    Search,
    /// Abre e fecha o painel de filtros.
    Filtros,
    /// Fundo do painel (o clique não passa para a lista).
    FiltroFundo,
    /// Filtro pronto `i` do painel.
    Filtro(u8),
    /// Etiqueta `i` dos ligados.
    FiltroTira(u8),
    FiltroLimpa,
    /// Com subpastas?
    FiltroOnde(bool),
    TogglePreview,
    ToggleHidden,
    ToggleView,
    ToggleMapa,
    ClosePreview,
    /// Fundo escurecido da visualização rápida (clicar fecha).
    LookBg,
    Tab(usize),
    TabClose(usize),
    NewTab,
    Side(usize),
    Header(SortKey),
    Row(usize),
    Drive(usize),
    Content,
    DownloadPreview,
    /// Item `i` da lista da prévia de pasta.
    PeekItem(usize),
    Undo,
    UndoClose,
    CleanNow,
    CleanShow,
    CleanLater,
    BasketMove,
    BasketCopy,
    BasketClear,
    /// Parte `i` do caminho na barra de endereço.
    Crumb(usize),
    /// Botão da barra de comandos.
    Cmd(u8),
    Sort,
    PickOk,
    PickCancel,
    PickName,
    /// Botões da janela (a barra de título é a faixa das abas).
    WinMin,
    WinMax,
    WinClose,
    /// Cancela a cópia em andamento.
    #[cfg(target_os = "linux")]
    Parar,
}

/// O que a barra "Desfazer" sabe reverter.
enum UndoOp {
    /// (nome agora, nome antes)
    Renamed(Vec<(PathBuf, PathBuf)>),
    /// Foram para a Lixeira daqui.
    #[cfg(windows)]
    Trashed(Vec<PathBuf>),
    /// Criados (cópias, pasta nova, zip...): desfazer manda para a Lixeira.
    Created(Vec<PathBuf>),
    /// (onde está agora, onde estava)
    #[cfg(windows)]
    Moved(Vec<(PathBuf, PathBuf)>),
    /// O que uma operação fez, tudo junto: os pares de `Moved`, os novos e o que foi para a Lixeira.
    #[cfg(target_os = "linux")]
    Feito { movidos: Vec<(PathBuf, PathBuf)>, criados: Vec<PathBuf>, lixo: Vec<lixeira::Lixo> },
    /// Só um aviso (nada para desfazer).
    Info,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Edit {
    Address,
    Search,
    /// Renomeando o item `view[i]`.
    Rename(usize),
    /// Nome base para renomear estes itens em lote (na barra de endereço).
    Batch,
    /// Nome do arquivo no modo de escolha.
    Name,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum ViewMode {
    List,
    Grid,
}

enum PreviewKind {
    Nothing,
    /// Pasta demorando para ser lida.
    Lendo,
    Handler,
    Thumb(String),
    Text(Vec<String>),
    /// Arquivo só na nuvem: precisa de um clique para baixar.
    Cloud,
    /// O que tem dentro da pasta selecionada.
    Folder(Box<FolderPeek>),
    Many,
    None,
}

struct FolderPeek {
    items: Vec<Entry>,
    dirs: usize,
    files: usize,
    bytes: u64,
    err: Option<String>,
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Altura total dos itens da lateral (com as margens de cima e de baixo).
fn side_content_h(items: &[Side], s: f32) -> f32 {
    let rows: f32 = items
        .iter()
        .map(|it| match it {
            Side::Header(_) => 28.0 * s,
            Side::Item { usage, .. } => SIDE_ROW * s + if usage.is_some() { 10.0 * s } else { 0.0 },
        })
        .sum();
    rows + 16.0 * s
}

/// Rolagem válida: de 0 até o que sobra do conteúdo além da área visível.
fn clamp_scroll(scroll: f32, content_h: f32, view_h: f32) -> f32 {
    scroll.clamp(0.0, (content_h - view_h).max(0.0))
}

/// Parte de `r` que fica dentro de `area` (None se ficou toda fora).
fn clip_rect(r: Rect, area: Rect) -> Option<Rect> {
    if r.x >= area.x && r.y >= area.y && r.x + r.w <= area.x + area.w && r.y + r.h <= area.y + area.h {
        return Some(r); // inteiro dentro: o mesmo retângulo, sem arredondar
    }
    let (x0, y0) = (r.x.max(area.x), r.y.max(area.y));
    let (x1, y1) = ((r.x + r.w).min(area.x + area.w), (r.y + r.h).min(area.y + area.h));
    (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

#[derive(Clone)]
enum Side {
    Header(&'static str),
    Item { label: String, path: Option<PathBuf>, glyph: char, usage: Option<f32>, tag: Option<u8> },
}

/// O que cada aba lembra.
#[derive(Clone, Default)]
struct TabState {
    path: Option<PathBuf>,
    back: Vec<Option<PathBuf>>,
    fwd: Vec<Option<PathBuf>>,
    scroll: f32,
    focus: Option<PathBuf>,
}

/// O que fazer quando a lista da pasta chegar.
#[derive(Clone, Default)]
struct Depois {
    foco: Option<PathBuf>,
    scroll: Option<f32>,
    /// Começa a renomear o `foco`.
    renomear: bool,
    /// Leva o nome do `foco` para o campo do modo de escolha.
    escolher: bool,
}

type Lista = Result<Vec<Entry>, String>;

/// Pasta que não respondeu na hora (rede, disco dormindo): a thread segue lendo.
struct Leitura {
    rx: std::sync::mpsc::Receiver<Lista>,
    /// Abrindo (pasta, `push` do `navigate`); `None` = relendo a atual.
    abrir: Option<(PathBuf, bool)>,
    depois: Depois,
    /// Pediram para reler enquanto lia.
    de_novo: bool,
}

/// Endereço digitado ou colado que ainda não se sabe o que é (servidor que não responde).
struct Procura {
    rx: std::sync::mpsc::Receiver<Destino>,
    texto: String,
    /// Digitado: arquivo é aberto. Colado: só selecionado.
    abrir: bool,
}

struct Explorer {
    hwnd: HWND,
    /// Modo de escolha (no lugar do diálogo Abrir/Salvar de outro programa).
    pick: Option<seletor::Pick>,
    pick_name: String,
    r: Renderer,
    pal: Pal,
    s: f32,
    // aba atual
    path: Option<PathBuf>,
    back: Vec<Option<PathBuf>>,
    fwd: Vec<Option<PathBuf>>,
    tabs: Vec<TabState>,
    active: usize,
    // conteúdo
    all: Vec<Entry>,
    view: Vec<usize>,
    drives: Vec<fs::Drive>,
    sort: SortKey,
    desc: bool,
    show_hidden: bool,
    mode: ViewMode,
    types: HashMap<String, String>,
    // seleção: `sel` é o item com foco; `multi` todos os selecionados
    sel: Option<usize>,
    multi: BTreeSet<usize>,
    anchor: Option<usize>,
    scroll: f32,
    /// Rolagem da barra lateral (muitos favoritos/discos não cabem).
    side_scroll: f32,
    hover: Option<Hit>,
    hits: Vec<(Rect, Hit)>,
    press: Option<(f32, f32, usize)>,
    edit: Option<Edit>,
    text: String,
    caret: usize,
    /// Todo o texto do endereço está selecionado (só vale com `Edit::Address`).
    text_all: bool,
    search: String,
    filtros: Vec<filtros::Filtro>,
    painel_filtros: bool,
    /// Escolheu "Com subpastas" no painel.
    subpastas: bool,
    /// Quando uma etiqueta saiu: a lista sobe, e o resto do duplo clique cairia num arquivo.
    etiqueta_saiu: Option<std::time::Instant>,
    show_preview: bool,
    preview: Option<shell::Preview>,
    preview_path: Option<PathBuf>,
    preview_kind: PreviewKind,
    error: Option<String>,
    /// O que foi digitado com a lista em foco (pula para o nome) e quando.
    digitado: Option<(String, std::time::Instant)>,
    /// O aviso que já tem prazo para sumir.
    #[cfg(windows)]
    erro_visto: Option<String>,
    /// A pasta atual não pôde ser lida: este aviso fica.
    pasta_ruim: Option<String>,
    lendo: Option<Leitura>,
    procura: Option<Procura>,
    /// "Mover/Copiar para cá" esperando saber o que ainda existe: (itens, destino, mover).
    cesta_vai: Option<(std::sync::mpsc::Receiver<Vec<PathBuf>>, PathBuf, bool)>,
    /// Prévia de pasta a caminho.
    espiando: Option<std::sync::mpsc::Receiver<FolderPeek>>,
    /// Primeiro aviso de mudança ainda não atendido.
    #[cfg(windows)]
    mudou: Option<std::time::Instant>,
    onedrive_roots: Vec<PathBuf>,
    /// Rc: a pintura pega uma cópia barata da lateral a cada quadro.
    side: std::rc::Rc<Vec<Side>>,
    watch_stop: isize,
    watch_gen: u64,
    /// Ícones e miniaturas carregados em segundo plano.
    icones: icones::Carregador,
    /// Busca nas subpastas em andamento / concluída.
    deep: Option<Deep>,
    /// Acesso rápido do Windows (chega em segundo plano).
    pinned_quick: Vec<PathBuf>,
    #[cfg(windows)]
    quick_loading: bool,
    /// Visualização rápida (espaço): a prévia grande no meio da janela.
    look: bool,
    /// Lateral: o que já foi lido (OneDrive e discos).
    side_od: Vec<(String, PathBuf)>,
    side_drives: Vec<fs::Drive>,
    /// Arrastando a aba `i` para mudar de lugar.
    tab_drag: Option<usize>,
    /// Linha do tempo (ordem por data): onde começa cada grupo em `view`.
    groups: Vec<(usize, String)>,
    /// Conta do tamanho das pastas em andamento (para cancelar).
    sizes_job: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// Pastas que a conta em andamento está somando (para não recomeçar à toa).
    sizes_dirs: Vec<PathBuf>,
    /// Modo mapa ligado (ver `no_mapa`) e onde ficou cada bloco: (índice em `view`, lugar), do maior ao menor.
    mapa: bool,
    mapa_lugares: Vec<(usize, Rect)>,
    /// As abas desta janela voltam na próxima vez.
    lembra: bool,
    /// Acesso rápido lido pela thread (ela deixa aqui e avisa com WM_QUICK).
    #[cfg(windows)]
    quick_recebe: std::sync::Arc<std::sync::Mutex<Option<Vec<PathBuf>>>>,
    /// Compactar/extrair em andamento: a thread deixa o resultado aqui (`Some` = ocupado).
    arquivo: Option<std::sync::Arc<std::sync::Mutex<Option<(arquivos::Pedido, Result<PathBuf, String>)>>>>,
    /// Última ação que dá para desfazer: (texto, ação, quando).
    undo: Option<(String, UndoOp, std::time::Instant)>,
    /// Downloads: o que dá para jogar fora (arquivos, bytes).
    cleanup: Option<(Vec<(PathBuf, u64)>, u64)>,
    /// Pastas das partes do caminho desenhadas (para o clique).
    crumb_paths: Vec<Option<PathBuf>>,
    /// Onde está o botão "Ordenar" (o menu abre embaixo dele).
    sort_btn: Rect,
    /// Botão da janela apertado (age ao soltar).
    win_press: Option<Hit>,
    /// Cópia da cesta (só o que existe) e dos celulares prontos: a pintura lê
    /// daqui, sem disco nem trava (ver `refresh_caches`).
    basket: Vec<PathBuf>,
    phones_gen: u64,
    phones: Vec<(String, String)>,
    /// Cópias, exclusões... em andamento.
    #[cfg(target_os = "linux")]
    trabalhos: trabalhos::Trabalhos,
}

/// Busca nas subpastas: uma thread anda pelas pastas e entrega lotes.
struct Deep {
    query: String,
    gen: u64,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    inbox: std::sync::Arc<std::sync::Mutex<(Vec<Entry>, usize, bool)>>, // (novos, pastas vistas, terminou)
    scanned: usize,
    done: bool,
    /// Conferindo quais resultados ainda existem: os que sumiram.
    conferindo: Option<std::sync::mpsc::Receiver<std::collections::HashSet<PathBuf>>>,
    /// Lista que não é busca (marcador): o texto da barra de status.
    label: Option<String>,
}

/// Abas fechadas (Ctrl+Shift+T reabre, a última primeiro), de qualquer janela.
static FECHADAS: std::sync::Mutex<Vec<TabState>> = std::sync::Mutex::new(Vec::new());
static LAST_PATH: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
static LAST_MODE: std::sync::Mutex<Option<ViewMode>> = std::sync::Mutex::new(None);
static LAST_SORT: std::sync::Mutex<Option<(SortKey, bool)>> = std::sync::Mutex::new(None);

#[cfg(windows)]
thread_local! {
    /// Janelas abertas (pode haver duas lado a lado): (hwnd, explorador).
    static EXPS: RefCell<Vec<(isize, std::rc::Rc<RefCell<Explorer>>)>> = const { RefCell::new(Vec::new()) };
    /// A que esteve na frente por último.
    static FRONT: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    /// Desenho de teste (`--explorer-snapshot`): a janela nunca aparece nem pega o foco.
    static OFFSCREEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Explorador desta janela. `None` se ela já está ocupada (mensagem que chega
/// no meio de outra: menu do Windows, arrasto...).
#[cfg(windows)]
fn with_win<R>(hwnd: HWND, f: impl FnOnce(&mut Explorer) -> R) -> Option<R> {
    let rc = EXPS.with(|v| v.try_borrow().ok().and_then(|v| v.iter().find(|(h, _)| *h == hwnd.0 as isize).map(|(_, e)| e.clone())))?;
    let mut g = rc.try_borrow_mut().ok()?;
    Some(f(&mut g))
}

/// O explorador desta janela existe mas está ocupado (`with_win` daria `None`).
#[cfg(windows)]
fn busy(hwnd: HWND) -> bool {
    EXPS.with(|v| match v.try_borrow() {
        Ok(v) => v.iter().find(|(h, _)| *h == hwnd.0 as isize).is_some_and(|(_, e)| e.try_borrow_mut().is_err()),
        Err(_) => true,
    })
}

/// A janela da frente (ou a última aberta).
#[cfg(windows)]
fn front_hwnd() -> Option<HWND> {
    let f = FRONT.with(|f| f.get());
    EXPS.with(|v| {
        let v = v.try_borrow().ok()?;
        v.iter().find(|(h, _)| *h == f).or(v.last()).map(|(h, _)| HWND(*h as _))
    })
}

#[cfg(windows)]
fn all_hwnds() -> Vec<HWND> {
    EXPS.with(|v| v.try_borrow().map(|v| v.iter().map(|(h, _)| HWND(*h as _)).collect()).unwrap_or_default())
}

#[cfg(windows)]
fn with_exp<R>(f: impl FnOnce(&mut Explorer) -> R) -> Option<R> {
    with_win(front_hwnd()?, f)
}

/// `ilhota --explorer-snapshot <png> [pasta] [nº do item, "N!" = só ele] [grid]`: desenha o explorador num PNG.
#[cfg(windows)]
pub fn snapshot(out: &str, folder: Option<PathBuf>, select: Option<usize>, single: bool, grid: bool) -> windows::core::Result<()> {
    batch::QUIET.store(true, std::sync::atomic::Ordering::Relaxed);
    OFFSCREEN.with(|o| o.set(true));
    create(crate::ui::COR_DESTAQUE_PADRAO)?;
    with_exp(|e| {
        unsafe {
            let _ = ShowWindow(e.hwnd, SW_HIDE);
        }
        // testes da lateral: ILHOTA_SNAP_ALTURA muda a altura; ILHOTA_SNAP_LATERAL rola a lateral (px ou "fim")
        let alt = std::env::var("ILHOTA_SNAP_ALTURA").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(780.0);
        let _ = e.r.resize((1240.0 * e.s) as i32, (alt * e.s) as i32);
        e.side_scroll = match std::env::var("ILHOTA_SNAP_LATERAL").ok().as_deref() {
            Some("fim") => f32::MAX,
            Some(v) => v.parse::<f32>().unwrap_or(0.0) * e.s,
            None => 0.0,
        };
        if grid {
            e.mode = ViewMode::Grid;
        }
        if folder.is_some() {
            e.navigate(folder.clone(), true);
        }
        e.new_tab(None);
        e.switch_tab(0);
        // ILHOTA_SNAP_ORDEM=nome: sem a linha do tempo (a ordem padrão é por data)
        if std::env::var("ILHOTA_SNAP_ORDEM").is_ok_and(|v| v == "nome") {
            e.sort_by(SortKey::Name, false);
        }
        if let Some(i) = select {
            let i = i.min(e.item_count().saturating_sub(1));
            e.click_item(i, false, false);
            if !single && e.item_count() > i + 2 {
                e.click_item(i + 2, true, false); // mostra seleção múltipla
            }
            e.update_preview(false);
            e.preview = None; // a prévia do Windows é outra janela: fica fora do PNG
        }
        // ILHOTA_SNAP_ROLAGEM rola a lista (px ou "fim"), para ver o meio de pastas grandes
        if let Ok(v) = std::env::var("ILHOTA_SNAP_ROLAGEM") {
            let px = if v == "fim" { f32::MAX } else { v.parse::<f32>().unwrap_or(0.0) * e.s };
            e.scroll = px.clamp(0.0, e.max_scroll());
        }
        // barra de endereço: ILHOTA_SNAP_COLAR cola este texto; ILHOTA_SNAP_ENDERECO mostra o caminho selecionado
        if let Ok(v) = std::env::var("ILHOTA_SNAP_COLAR") {
            e.abrir_colado(&v);
        }
        // ILHOTA_SNAP_FILTROS: texto da busca (os filtros viram etiquetas); ILHOTA_SNAP_PAINEL abre o painel
        if let Ok(v) = std::env::var("ILHOTA_SNAP_FILTROS") {
            e.search = v;
            e.guarda_digitados();
            e.clear_sel();
            e.resort();
        }
        e.abrir_filtros(std::env::var_os("ILHOTA_SNAP_PAINEL").is_some());
        if std::env::var_os("ILHOTA_SNAP_ENDERECO").is_some() {
            e.editar_endereco();
        }
        // ILHOTA_SNAP_MAPA: modo mapa
        if std::env::var_os("ILHOTA_SNAP_MAPA").is_some() {
            e.alternar_mapa();
        }
        e.hover = None;
        // os ícones/miniaturas chegam da linha de fundo: espera todos (até 10 s)
        let inicio = std::time::Instant::now();
        loop {
            e.draw();
            let _ = e.r.save_png(out); // cada desenho termina num PNG (fecha o quadro)
            if !e.icones.ocupado() && !(e.mapa && e.medindo()) || inicio.elapsed().as_secs() >= 10 {
                break;
            }
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, e.hwnd, icones::WM_ICONE, icones::WM_ICONE, PM_REMOVE).as_bool() {
                    e.icone_chegou(*Box::from_raw(msg.lParam.0 as *mut icones::Resposta));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        e.draw();
        if let Err(err) = e.r.save_png(out) {
            eprintln!("snapshot: {err:?}");
        }
    });
    EXPS.with(|x| x.borrow_mut().clear());
    Ok(())
}

/// Alt+X: abre; se já está na frente, fecha; se está atrás, traz para a frente.
#[cfg(windows)]
pub fn toggle(accent: Color) {
    if let Some(hwnd) = front_hwnd() {
        unsafe {
            if GetForegroundWindow() == hwnd && !IsIconic(hwnd).as_bool() {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            } else {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
            }
        }
        return;
    }
    abrir_com_abas(accent);
}

/// Abre a janela com as abas da última vez.
#[cfg(windows)]
fn abrir_com_abas(accent: Color) {
    let salvas = navegar::abas_salvas();
    if let Some((t, i)) = &salvas {
        *LAST_PATH.lock().unwrap() = t[*i].clone();
    }
    match create(accent) {
        Ok(()) => drop(with_exp(|e| e.com_abas(salvas))),
        Err(e) => crate::log(&format!("explorador não abriu: {e:?}")),
    }
}

/// Botão da dock: traz o explorador para a frente, ou abre na última pasta.
#[cfg(windows)]
pub fn show() {
    match front_hwnd() {
        Some(hwnd) => unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        },
        None => {
            let accent = *ACCENT.lock().unwrap();
            abrir_com_abas(accent);
        }
    }
}

/// A janela do explorador está aberta?
#[cfg(windows)]
pub fn is_open() -> bool {
    front_hwnd().is_some()
}

/// Pastas abrem aqui (e não no Explorer do Windows)?
pub static OWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// O celular da ilha (para "Enviar para o celular").
static PHONE: std::sync::Mutex<Option<crate::phone::Handle>> = std::sync::Mutex::new(None);

/// Muda a cada `set_phone`: a janela confere ao desenhar e relê a lista só então.
static PHONE_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(windows)]
pub fn set_phone(h: Option<crate::phone::Handle>) {
    if let Ok(mut p) = PHONE.lock() {
        *p = h;
    }
    PHONE_GEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

fn phones() -> Vec<(String, String)> {
    PHONE.lock().ok().and_then(|p| p.as_ref().map(|h| h.ready())).unwrap_or_default()
}

/// A cesta: arquivos juntados de pastas diferentes para mover/copiar de uma vez.
/// Vale para todas as janelas do explorador.
static BASKET: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());
/// "Marcador" especial na lateral que abre a cesta.
const BASKET_TAG: u8 = 99;

/// A cesta sem conferir se os itens ainda existem (a conferência em disco custa na UI).
fn basket_raw() -> Vec<PathBuf> {
    BASKET.lock().map(|b| b.clone()).unwrap_or_default()
}

fn basket() -> Vec<PathBuf> {
    let mut b = basket_raw();
    b.retain(|p| fs::existe(p));
    b
}

fn basket_add(items: &[PathBuf]) {
    if let Ok(mut b) = BASKET.lock() {
        // itens de celular não têm caminho no disco: sumiriam na primeira conferência
        for p in items.iter().filter(|p| !fs::is_shell(p)) {
            if !b.contains(p) {
                b.push(p.clone());
            }
        }
    }
    basket_notify();
}

fn basket_remove(items: &[PathBuf]) {
    if let Ok(mut b) = BASKET.lock() {
        b.retain(|p| !items.contains(p));
    }
    basket_notify();
}

fn basket_clear() {
    if let Ok(mut b) = BASKET.lock() {
        b.clear();
    }
    basket_notify();
}

/// As outras janelas abertas também mostram a cesta: avisa para relerem.
#[cfg(windows)]
fn basket_notify() {
    for h in all_hwnds() {
        unsafe {
            let _ = PostMessageW(h, WM_CACHES, WPARAM(0), LPARAM(0));
        }
    }
}

/// Todos os selecionados são arquivos? Usa o que a listagem já sabe (sem ir ao disco).
fn only_files(multi: &BTreeSet<usize>, view: &[usize], all: &[Entry]) -> bool {
    !multi.is_empty() && multi.iter().filter_map(|&i| view.get(i)).all(|&k| all.get(k).is_some_and(|e| !e.is_dir))
}

static ACCENT: std::sync::Mutex<Color> = std::sync::Mutex::new([0.29, 0.62, 1.0, 1.0]);

/// A janela principal avisa a opção e a cor de destaque.
pub fn set_defaults(own: bool, accent: Color) {
    OWN.store(own, std::sync::atomic::Ordering::Relaxed);
    *ACCENT.lock().unwrap() = accent;
}

/// Abre a pasta (com o arquivo selecionado) no nosso explorador, ou no do
/// Windows se a opção estiver desligada.
#[cfg(windows)]
pub fn open_folder(folder: &std::path::Path, select: Option<&std::path::Path>) {
    if !OWN.load(std::sync::atomic::Ordering::Relaxed) {
        match select {
            Some(f) => crate::launcher_sys::reveal(&f.display().to_string()),
            None => crate::launcher_sys::open(&folder.display().to_string()),
        }
        return;
    }
    let accent = *ACCENT.lock().unwrap();
    open_at(accent, folder, select);
}

/// Abre o explorador da Ilhota nesta pasta (e com este arquivo selecionado).
/// Já aberto: navega e traz para a frente.
#[cfg(windows)]
pub fn open_at(accent: Color, folder: &std::path::Path, select: Option<&std::path::Path>) {
    let exists = front_hwnd().is_some();
    if !exists {
        *LAST_PATH.lock().unwrap() = Some(folder.to_path_buf());
        if let Err(e) = create(accent) {
            crate::log(&format!("explorador não abriu: {e:?}"));
            return;
        }
    }
    let hwnd = with_exp(|x| {
        if exists {
            x.navigate(Some(folder.to_path_buf()), true);
        }
        if let Some(sel) = select {
            x.quando_listar(Depois { foco: Some(sel.to_path_buf()), ..Default::default() });
        }
        x.invalidate();
        x.hwnd
    });
    if let Some(h) = hwnd {
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        }
    }
}

impl Explorer {
    /// Lê o Acesso rápido do Windows numa thread: no Windows 11 a consulta pode
    /// demorar (recomendações do OneDrive/Office) e travaria a abertura da janela.
    #[cfg(windows)]
    fn load_quick_async(&mut self) {
        if self.quick_loading {
            return;
        }
        self.quick_loading = true;
        let avisa = self.avisador();
        let recebe = self.quick_recebe.clone();
        let _ = std::thread::Builder::new().name("explorer-quick".into()).spawn(move || {
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
            }
            let list = fs::windows_quick_access();
            if let Ok(mut g) = recebe.lock() {
                *g = Some(list);
            }
            // se a janela já fechou, a mensagem se perde e o Arc cai junto com o explorador
            avisa(WM_QUICK, 0);
        });
    }

    #[cfg(windows)]
    fn quick_arrived(&mut self, list: Vec<PathBuf>) {
        self.quick_loading = false;
        if list != self.pinned_quick {
            self.pinned_quick = list;
            let od = fs::onedrive_roots();
            self.build_side(&od);
            self.invalidate();
        }
    }

    fn build_side(&mut self, onedrive: &[(String, PathBuf)]) {
        self.side_od = onedrive.to_vec();
        self.side_drives = fs::drives();
        self.build_side_with(onedrive);
    }

    fn build_side_with(&mut self, onedrive: &[(String, PathBuf)]) {
        let mut v = vec![Side::Header("Acesso rápido")];
        let known = fs::quick_access();
        let pinned = self.pinned_quick.clone();
        if pinned.is_empty() {
            for (label, path, g) in known {
                v.push(Side::Item { label, path: Some(path), glyph: g, usage: None, tag: None });
            }
        } else {
            // o mesmo Acesso rápido do Windows: fixar/desafixar lá aparece aqui
            for p in pinned {
                let (label, glyph) = match known.iter().find(|(_, k, _)| *k == p) {
                    Some((l, _, g)) => (l.clone(), *g),
                    None => (p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string()), '\u{E8B7}'),
                };
                v.push(Side::Item { label, path: Some(p), glyph, usage: None, tag: None });
            }
        }
        #[cfg(target_os = "linux")]
        v.push(Side::Item { label: "Lixeira".into(), path: Some(lixeira::da_casa().join("files")), glyph: '\u{E74D}', usage: None, tag: None });
        // pastas abertas há pouco aqui (as que não estão no acesso rápido nem fixadas)
        let pinned: Vec<PathBuf> = batch::pinned_folders().into_iter().filter(|p| fs::pasta_ou_rede(p)).collect();
        let shown: Vec<PathBuf> = v.iter().filter_map(|x| if let Side::Item { path: Some(p), .. } = x { Some(p.clone()) } else { None }).chain(pinned.iter().cloned()).collect();
        let recent: Vec<PathBuf> = batch::recent_folders().into_iter().filter(|p| !shown.contains(p) && p.parent().is_some()).take(4).collect();
        if !recent.is_empty() {
            v.push(Side::Header("Recentes"));
            for p in recent {
                let label = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string());
                v.push(Side::Item { label, path: Some(p), glyph: '\u{E81C}', usage: None, tag: None });
            }
        }
        // fixadas pelo usuário (clique direito › Fixar na lateral); ficam salvas
        if !pinned.is_empty() {
            v.push(Side::Header("Fixados"));
            for p in pinned {
                let label = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string());
                v.push(Side::Item { label, path: Some(p), glyph: '\u{E718}', usage: None, tag: None });
            }
        }
        if !onedrive.is_empty() {
            v.push(Side::Header("OneDrive"));
            for (label, path) in onedrive {
                v.push(Side::Item { label: label.clone(), path: Some(path.clone()), glyph: G_CLOUD, usage: None, tag: None });
            }
        }
        v.push(Side::Header("Este Computador"));
        v.push(Side::Item { label: "Este Computador".into(), path: None, glyph: G_PC, usage: None, tag: None });
        for d in &self.side_drives {
            let usage = (d.total > 0).then(|| 1.0 - d.free as f32 / d.total as f32);
            v.push(Side::Item { label: d.label.clone(), path: Some(d.root.clone()), glyph: G_DRIVE, usage, tag: None });
        }
        let tags = batch::tags_in_use();
        let in_basket = self.basket.len();
        if !tags.is_empty() || in_basket > 0 {
            v.push(Side::Header("Marcadores"));
            if in_basket > 0 {
                v.push(Side::Item { label: format!("Cesta ({in_basket})"), path: None, glyph: '\u{E7BF}', usage: None, tag: Some(BASKET_TAG) });
            }
            for c in tags {
                v.push(Side::Item { label: batch::TAGS[c as usize].0.to_string(), path: None, glyph: ' ', usage: None, tag: Some(c) });
            }
        }
        self.side = std::rc::Rc::new(v);
    }

    /// Lateral de novo com o que já foi lido (sem consultar discos).
    fn rebuild_side(&mut self) {
        let od = self.side_od.clone();
        self.build_side_with(&od);
    }

    /// Relê a cesta (um acesso ao disco por item) e os celulares. Roda ao
    /// navegar, ao ativar a janela, quando a cesta muda e no timer; a pintura
    /// só lê a cópia.
    fn refresh_caches(&mut self) {
        self.phones_gen = PHONE_GEN.load(std::sync::atomic::Ordering::Relaxed);
        let phones = phones();
        let basket = basket_raw();
        if phones == self.phones && basket == self.basket {
            return;
        }
        let side = basket.len() != self.basket.len();
        self.phones = phones;
        self.basket = basket;
        if side {
            self.rebuild_side();
        }
        self.invalidate();
    }
}

impl Drop for Explorer {
    fn drop(&mut self) {
        if let Some(c) = self.sizes_job.take() {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.stop_deep();
        self.preview = None;
        if self.watch_stop != 0 {
            vigia::solta_vigia(self.watch_stop);
        }
    }
}

struct Layout {
    /// Etiquetas dos filtros ligados; altura 0 sem filtro.
    etiquetas: Rect,
    tabs: Rect,
    tool: Rect,
    cmd: Rect,
    /// Cartão da lista: conteúdo + barra de status.
    card: Rect,
    side: Rect,
    content: Rect,
    /// Aviso em cima da lista (limpeza de Downloads); altura 0 sem aviso.
    banner: Rect,
    header: Rect,
    list: Rect,
    preview: Rect,
    status: Rect,
}

struct Cols {
    name_x: f32,
    name_w: f32,
    date_x: f32,
    date_w: f32,
    type_x: f32,
    type_w: f32,
    size_x: f32,
    size_w: f32,
}

fn expand_env(s: &str) -> String {
    #[cfg(target_os = "linux")]
    if let (true, Some(c)) = (s == "~" || s.starts_with("~/"), fs::casa()) {
        return format!("{}{}", c.display(), &s[1..]);
    }
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        if let Some(j) = after.find('%') {
            let var = &after[..j];
            out.push_str(&std::env::var(var).unwrap_or_else(|_| format!("%{var}%")));
            rest = &after[j + 1..];
        } else {
            out.push('%');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// Primeira linha não vazia do texto colado, sem espaços nem aspas nas pontas.
fn limpar_caminho(s: &str) -> &str {
    s.lines().map(|l| l.trim().trim_matches('"').trim()).find(|l| !l.is_empty()).unwrap_or("")
}

/// Para onde leva o que foi digitado ou colado na barra de endereço.
#[derive(Debug, PartialEq)]
enum Destino {
    Computador,
    Pasta(PathBuf),
    Arquivo(PathBuf),
    Nada,
}

fn destino(t: &str) -> Destino {
    if t.is_empty() || t.eq_ignore_ascii_case("este computador") {
        return Destino::Computador;
    }
    // o shell do Windows recusa "/" (caminho copiado do Git Bash, por exemplo)
    let t = expand_env(t);
    let p = PathBuf::from(if cfg!(windows) { t.replace('/', "\\") } else { t });
    if p.is_dir() {
        Destino::Pasta(p)
    } else if p.exists() {
        // absoluto: a pasta dele e o item na lista precisam bater
        Destino::Arquivo(std::path::absolute(&p).unwrap_or(p))
    } else {
        Destino::Nada
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::desenho::caption_buttons;
    #[cfg(windows)]
    use super::janela::caption_ht;

    #[test]
    fn limpa_o_caminho_colado() {
        assert_eq!(limpar_caminho("  \"C:\\Meus Arquivos\"  "), "C:\\Meus Arquivos");
        assert_eq!(limpar_caminho("\r\n   \r\nD:\\a\r\nE:\\b"), "D:\\a");
        assert_eq!(limpar_caminho(" \"\" \n"), "");
        let longo = format!("C:\\{}", "ação\\".repeat(80));
        assert!(longo.chars().count() > 300);
        assert_eq!(limpar_caminho(&format!("\"{longo}\"")), longo);
    }

    #[test]
    fn destino_do_endereco() {
        let dir = std::env::temp_dir().join(format!("ilhota-endereço-{}", std::process::id()));
        let arq = dir.join("relatório.txt");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&arq, "x").unwrap();
        std::env::set_var("ILHOTA_DEST", &dir);
        assert_eq!(destino(""), Destino::Computador);
        assert_eq!(destino("Este Computador"), Destino::Computador);
        assert_eq!(destino(dir.to_str().unwrap()), Destino::Pasta(dir.clone()));
        assert_eq!(destino("%ILHOTA_DEST%"), Destino::Pasta(dir.clone()));
        assert_eq!(destino("%ILHOTA_DEST%/relatório.txt"), Destino::Arquivo(arq));
        assert_eq!(destino("%ILHOTA_DEST%\\não-existe"), Destino::Nada);
        // compara o texto: PathBuf trata "/" e "\\" como iguais
        let com_barra = dir.to_str().unwrap().replace('\\', "/");
        assert!(matches!(destino(&com_barra), Destino::Pasta(p) if p.to_str() == dir.to_str()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rolagem_da_lateral() {
        let item = |usage: Option<f32>| Side::Item { label: String::new(), path: None, glyph: ' ', usage, tag: None };
        let v = vec![Side::Header("Favoritos"), item(None), item(None), Side::Header("Discos"), item(Some(0.5))];
        // 2 títulos (28) + 2 linhas (30) + disco (40) + margens (16)
        assert_eq!(side_content_h(&v, 1.0), 56.0 + 60.0 + 40.0 + 16.0);
        assert_eq!(side_content_h(&v, 2.0), 2.0 * 172.0);
        assert_eq!(side_content_h(&[], 1.0), 16.0);
        // cabe inteira: nunca rola
        assert_eq!(clamp_scroll(50.0, 172.0, 400.0), 0.0);
        // não cabe: vai de 0 até o que sobra
        assert_eq!(clamp_scroll(-10.0, 500.0, 300.0), 0.0);
        assert_eq!(clamp_scroll(120.0, 500.0, 300.0), 120.0);
        assert_eq!(clamp_scroll(f32::MAX, 500.0, 300.0), 200.0);
        // a janela cresceu: a rolagem antiga encolhe
        assert_eq!(clamp_scroll(200.0, 500.0, 450.0), 50.0);
    }

    #[test]
    fn recorte_dos_itens_da_lateral() {
        let area = Rect::new(0.0, 100.0, 200.0, 300.0);
        // dentro: igual
        assert_eq!(clip_rect(Rect::new(8.0, 120.0, 184.0, 28.0), area), Some(Rect::new(8.0, 120.0, 184.0, 28.0)));
        // metade acima da lateral: só a parte de baixo
        assert_eq!(clip_rect(Rect::new(8.0, 90.0, 184.0, 28.0), area), Some(Rect::new(8.0, 100.0, 184.0, 18.0)));
        // passou do fim: só a parte de cima
        assert_eq!(clip_rect(Rect::new(8.0, 390.0, 184.0, 28.0), area), Some(Rect::new(8.0, 390.0, 184.0, 10.0)));
        // toda fora
        assert_eq!(clip_rect(Rect::new(8.0, 40.0, 184.0, 28.0), area), None);
        assert_eq!(clip_rect(Rect::new(8.0, 400.0, 184.0, 28.0), area), None);
    }

    #[test]
    fn env() {
        std::env::set_var("ILHOTA_T", "C:\\x");
        assert_eq!(expand_env("%ILHOTA_T%\\y"), "C:\\x\\y");
    }

    #[test]
    fn so_arquivos_usa_a_listagem() {
        let e = |name: &str, is_dir: bool| Entry { name: name.into(), path: PathBuf::from("Z:/nao-existe").join(name), is_dir, size: 0, modified: 0, attrs: 0, ext: String::new(), cloud: Cloud::None };
        // os caminhos não existem: a resposta vem só de `is_dir`
        let all = vec![e("pasta", true), e("a.txt", false), e("b.txt", false)];
        let view = vec![2, 0, 1]; // ordem exibida: b.txt, pasta, a.txt
        let sel = |v: &[usize]| v.iter().copied().collect::<BTreeSet<usize>>();
        assert!(only_files(&sel(&[0, 2]), &view, &all));
        assert!(!only_files(&sel(&[0, 1]), &view, &all));
        assert!(!only_files(&sel(&[]), &view, &all));
        // índice fora da vista (lista mudou) é ignorado
        assert!(only_files(&sel(&[0, 9]), &view, &all));
    }

    #[test]
    fn botoes_da_janela_no_canto() {
        for s in [1.0, 1.5] {
            let b = caption_buttons(1000.0, s);
            assert_eq!(b.map(|(_, h)| h), [Hit::WinMin, Hit::WinMax, Hit::WinClose]);
            // encostados um no outro, o fechar termina na borda direita
            assert!((b[2].0.x + b[2].0.w - 1000.0).abs() < 0.01);
            assert!((b[0].0.x + b[0].0.w - b[1].0.x).abs() < 0.01);
            assert!((b[1].0.x + b[1].0.w - b[2].0.x).abs() < 0.01);
            assert_eq!(b[1].0.y, 0.0);
            assert!(b[1].0.h < TABS_H * s);
        }
    }

    #[cfg(windows)]
    #[test]
    fn hit_test_da_barra_de_titulo() {
        let (w, s) = (1000.0, 1.0);
        let max = caption_buttons(w, s)[1].0;
        let (mx, my) = (max.x + max.w / 2.0, max.y + max.h / 2.0);
        // maximizar: HTMAXBUTTON (Snap Layouts); a borda de cima continua redimensionando
        assert_eq!(caption_ht(mx, my, w, s, 8.0, false), HTMAXBUTTON);
        assert_eq!(caption_ht(mx, 3.0, w, s, 8.0, false), HTTOP);
        // maximizada (sem borda) o topo da tela também é o botão
        assert_eq!(caption_ht(mx, 0.0, w, s, 0.0, false), HTMAXBUTTON);
        // minimizar e fechar seguem na área do cliente
        let min = caption_buttons(w, s)[0].0;
        let close = caption_buttons(w, s)[2].0;
        assert_eq!(caption_ht(min.x + 1.0, my, w, s, 8.0, false), HTCLIENT);
        assert_eq!(caption_ht(close.x + close.w - 1.0, my, w, s, 8.0, false), HTCLIENT);
        // vazio da faixa das abas: arrasta; aba e "+" são cliente
        assert_eq!(caption_ht(500.0, 20.0, w, s, 8.0, false), HTCAPTION);
        assert_eq!(caption_ht(500.0, 20.0, w, s, 8.0, true), HTCLIENT);
        // embaixo dos botões (faixa de 4 px) ainda é barra de título
        assert_eq!(caption_ht(mx, max.h + 1.0, w, s, 8.0, false), HTCAPTION);
        // abaixo da faixa das abas: cliente
        assert_eq!(caption_ht(mx, TABS_H * s, w, s, 8.0, false), HTCLIENT);
        // escala 150%: o botão acompanha
        let max15 = caption_buttons(w, 1.5)[1].0;
        assert_eq!(caption_ht(max15.x + 2.0, 40.0, w, 1.5, 12.0, false), HTMAXBUTTON);
        assert_eq!(caption_ht(max.x - 1.0 - 46.0, my, w, s, 8.0, false), HTCAPTION);
    }
}
