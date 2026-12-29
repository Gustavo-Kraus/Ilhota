//! Janelas do Linux (Wayland): explorador, dock, páginas, conexões, tarefas…
//!
//! Todas vivem numa thread só delas, com conexão própria ao compositor: desenhar uma
//! janela pesada nunca trava a animação da ilha. A thread nasce com a primeira janela e
//! acaba com a última, e a memória volta para o sistema.
//!
//! Quem usa implementa [`Janela`] e chama [`abrir`]. Coordenadas sempre em pixels de
//! verdade (já com a escala, inclusive 1,25), como no Windows.

use super::plasma::{Aberta, Acao, Plasma};
use crate::render::{Rect, Renderer};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::data_device_manager::data_source::{CopyPasteSource, DataSourceHandler, DragSource};
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, ReadPipe, WritePipe};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::{ping, EventLoop, LoopHandle};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{KeyEvent, KeyboardHandler, Modifiers};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::wlr_layer::{LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure};
use smithay_client_toolkit::shell::xdg::window::{DecorationMode, Window, WindowConfigure, WindowDecorations, WindowHandler};
use smithay_client_toolkit::shell::xdg::{XdgShell, XdgSurface};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_data_device, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window, registry_handlers,
};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_data_device, wl_data_device_manager::DndAction, wl_data_source, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::ext::background_effect::v1::client::{ext_background_effect_manager_v1 as dman, ext_background_effect_surface_v1 as dsup};
use wayland_protocols::wp::fractional_scale::v1::client::{wp_fractional_scale_manager_v1 as fman, wp_fractional_scale_v1 as fesc};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1;

pub use smithay_client_toolkit::reexports::protocols::xdg::shell::client::xdg_toplevel::ResizeEdge as Borda;
pub use smithay_client_toolkit::seat::keyboard::Keysym;
pub use smithay_client_toolkit::seat::pointer::CursorIcon as Cursor;
pub use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer};

/// Códigos de tecla com os nomes e valores do Windows, para dividir os atalhos com ele.
#[allow(dead_code)]
pub mod vk {
    pub const BACK: u32 = 0x08;
    pub const TAB: u32 = 0x09;
    pub const RETURN: u32 = 0x0D;
    pub const ESCAPE: u32 = 0x1B;
    pub const SPACE: u32 = 0x20;
    pub const PRIOR: u32 = 0x21;
    pub const NEXT: u32 = 0x22;
    pub const END: u32 = 0x23;
    pub const HOME: u32 = 0x24;
    pub const LEFT: u32 = 0x25;
    pub const UP: u32 = 0x26;
    pub const RIGHT: u32 = 0x27;
    pub const DOWN: u32 = 0x28;
    pub const INSERT: u32 = 0x2D;
    pub const DELETE: u32 = 0x2E;
    pub const APPS: u32 = 0x5D;
    pub const ADD: u32 = 0x6B;
    pub const SUBTRACT: u32 = 0x6D;
    pub const F1: u32 = 0x70;
    pub const OEM_PLUS: u32 = 0xBB;
    pub const OEM_COMMA: u32 = 0xBC;
    pub const OEM_MINUS: u32 = 0xBD;
    pub const OEM_PERIOD: u32 = 0xBE;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Botao {
    Esq,
    Dir,
    Meio,
    Voltar,
    Avancar,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub logo: bool,
}

/// O que veio da área de transferência ou de um arrasto.
#[derive(Clone, Debug, Default)]
pub struct Conteudo {
    pub texto: Option<String>,
    pub arquivos: Vec<PathBuf>,
    /// Os arquivos foram recortados (mover) e não copiados.
    pub recortar: bool,
    pub png: Option<Vec<u8>>,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum Evento {
    Mover { x: f32, y: f32 },
    /// O mouse saiu da janela.
    Sair,
    /// `cliques`: 1 simples, 2 duplo, 3 triplo.
    Apertar { x: f32, y: f32, botao: Botao, cliques: u8 },
    Soltar { x: f32, y: f32, botao: Botao },
    /// Em "dentes" da roda (o delta/120 do Windows); `dy` positivo = para cima.
    Roda { x: f32, y: f32, dx: f32, dy: f32 },
    /// `vk` como no Windows (0 = sem equivalente). Os textos digitados chegam em `Letra`.
    Tecla { vk: u32, sim: Keysym, repetida: bool },
    TeclaSolta { vk: u32 },
    /// Igual ao WM_CHAR: Ctrl+A = 1, Backspace = 8, Ctrl+Backspace = 0x7F, Enter = 13, Ctrl+Enter = 10, Esc = 27.
    Letra(char),
    Foco(bool),
    /// Mudou o tamanho ou a escala (já está em `cx`).
    Tamanho,
    Timer(u32),
    /// Aviso de outra thread (`avisar`).
    Aviso(u32, usize, isize),
    /// Resposta do `cx.colar()`.
    Colou(Conteudo),
    ArrastoSobre { x: f32, y: f32 },
    ArrastoSaiu,
    Largou { x: f32, y: f32, dados: Conteudo },
    /// O arrasto que saiu desta janela acabou (`true` = o destino moveu os arquivos).
    ArrastoFim(bool),
    /// Janelas abertas dos outros programas (`cx.vigiar_abertas`); `None` = o compositor não deixa ver.
    Abertas(Option<std::sync::Arc<Vec<Aberta>>>),
}

pub trait Janela {
    /// Desenha o quadro inteiro. `r` já está limpo e do tamanho de `cx.w` × `cx.h`.
    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx);
    fn evento(&mut self, e: Evento, cx: &mut Cx);
    /// Logo antes de um quadro sair: passo da animação, mudança de tamanho.
    fn antes(&mut self, _cx: &mut Cx) {}
    /// Pediram para fechar; `false` segura a janela aberta.
    fn fechando(&mut self, _cx: &mut Cx) -> bool {
        true
    }
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub enum Tipo {
    /// Com a barra de título do sistema.
    Normal,
    /// Sem barra: a janela desenha a dela (use `cx.mover`). Cantos redondos e bordas de
    /// redimensionar ficam por conta daqui.
    SemBorda,
    /// Superfície fixa na tela (dock, painéis). `margem`: topo, direita, baixo, esquerda.
    /// Largura ou altura 0 = a tela toda (com as duas bordas daquele lado na `ancora`).
    Camada { camada: Layer, ancora: Anchor, reserva: i32, margem: (i32, i32, i32, i32), teclado: KeyboardInteractivity },
}

/// Tamanhos em pixels lógicos (sem a escala).
#[derive(Clone, Debug)]
pub struct Opcoes {
    /// Nome único: abrir de novo com a mesma chave só traz a janela para a frente.
    pub chave: String,
    pub titulo: String,
    pub largura: u32,
    pub altura: u32,
    pub min: (u32, u32),
    pub tipo: Tipo,
    pub fonte: String,
}

enum Cmd {
    Redesenhar,
    Timer(u32, Option<u32>),
    Fechar,
    Titulo(String),
    Maximizar,
    Minimizar,
    Mover,
    Redimensionar(Borda),
    Cursor(Cursor),
    Copiar(Conteudo),
    Colar,
    Arrastar(Vec<PathBuf>),
    Tamanho(u32, u32),
    Margem(i32, i32, i32, i32),
    Reserva(i32),
    Entrada(Vec<Rect>),
    Teclado(KeyboardInteractivity),
    Desfoque(Option<(Rect, f32)>),
    VigiarAbertas,
    Aberta(u32, Acao),
    IconeEm(u32, Option<Rect>),
    MostrarMesa,
}

/// O que a janela sabe e pode pedir. Os pedidos valem quando o evento termina.
pub struct Cx {
    /// Tamanho em pixels de verdade.
    pub w: f32,
    pub h: f32,
    /// Escala da tela (1.25 = 125 %).
    pub s: f32,
    pub mods: Mods,
    pub maximizada: bool,
    pub ativa: bool,
    pub chave: String,
    /// O monitor onde a janela está, em pixels lógicos da área de trabalho (vazio até aparecer).
    pub tela: Rect,
    /// Opacidade da janela inteira (1 = normal), para aparecer e sumir aos poucos.
    pub alfa: f32,
    /// O compositor sabe desfocar o que está atrás (`desfoque`).
    pub sabe_desfocar: bool,
    /// Neste quadro só há desenho aqui dentro (pixels); o resto é transparente. Volta a `None` a
    /// cada quadro. Copia menos e o compositor só refaz esse pedaço da tela.
    pub so_em: Option<Rect>,
    /// Posto no `antes`: o próximo desenho parte do quadro anterior e só mexe nesta área.
    pub so: Option<Rect>,
    cmds: Vec<Cmd>,
}

#[allow(dead_code)]
impl Cx {
    pub fn redesenhar(&mut self) {
        self.cmds.push(Cmd::Redesenhar);
    }
    /// Repete a cada `ms` até `parar_timer` (como o SetTimer). Chamar de novo troca o prazo.
    /// Para animar, chame `redesenhar` dentro do próprio `desenhar`: sai um quadro por
    /// atualização do monitor.
    pub fn timer(&mut self, id: u32, ms: u32) {
        self.cmds.push(Cmd::Timer(id, Some(ms)));
    }
    pub fn parar_timer(&mut self, id: u32) {
        self.cmds.push(Cmd::Timer(id, None));
    }
    pub fn fechar(&mut self) {
        self.cmds.push(Cmd::Fechar);
    }
    pub fn titulo(&mut self, t: &str) {
        self.cmds.push(Cmd::Titulo(t.into()));
    }
    /// Maximiza ou restaura.
    pub fn maximizar(&mut self) {
        self.cmds.push(Cmd::Maximizar);
    }
    pub fn minimizar(&mut self) {
        self.cmds.push(Cmd::Minimizar);
    }
    /// Começa a arrastar a janela (chame ao apertar o botão na barra de título).
    pub fn mover(&mut self) {
        self.cmds.push(Cmd::Mover);
    }
    pub fn redimensionar(&mut self, b: Borda) {
        self.cmds.push(Cmd::Redimensionar(b));
    }
    pub fn cursor(&mut self, c: Cursor) {
        self.cmds.push(Cmd::Cursor(c));
    }
    pub fn copiar_texto(&mut self, t: &str) {
        self.copiar(Conteudo { texto: Some(t.into()), ..Default::default() });
    }
    pub fn copiar(&mut self, c: Conteudo) {
        self.cmds.push(Cmd::Copiar(c));
    }
    /// Pede a área de transferência; a resposta chega em `Evento::Colou`.
    pub fn colar(&mut self) {
        self.cmds.push(Cmd::Colar);
    }
    /// Arrasta arquivos para fora (chame com o botão ainda apertado).
    pub fn arrastar(&mut self, arquivos: Vec<PathBuf>) {
        self.cmds.push(Cmd::Arrastar(arquivos));
    }
    /// Novo tamanho lógico (camadas e janelas).
    pub fn tamanho(&mut self, w: u32, h: u32) {
        self.cmds.push(Cmd::Tamanho(w, h));
    }
    /// Camadas: distância das bordas da tela (topo, direita, baixo, esquerda), lógica.
    pub fn margem(&mut self, t: i32, d: i32, b: i32, e: i32) {
        self.cmds.push(Cmd::Margem(t, d, b, e));
    }
    /// Camadas: espaço que as janelas maximizadas deixam livre.
    pub fn reserva(&mut self, px: i32) {
        self.cmds.push(Cmd::Reserva(px));
    }
    /// Só estas áreas (em pixels) recebem o mouse; o resto deixa passar.
    pub fn entrada(&mut self, areas: Vec<Rect>) {
        self.cmds.push(Cmd::Entrada(areas));
    }
    pub fn teclado(&mut self, k: KeyboardInteractivity) {
        self.cmds.push(Cmd::Teclado(k));
    }
    /// Desfoca o que está atrás deste retângulo de cantos redondos (em pixels); `None` tira.
    pub fn desfoque(&mut self, area: Option<(Rect, f32)>) {
        self.cmds.push(Cmd::Desfoque(area));
    }
    /// Passa a receber `Evento::Abertas` a cada mudança nas janelas dos outros programas.
    pub fn vigiar_abertas(&mut self) {
        self.cmds.push(Cmd::VigiarAbertas);
    }
    /// Ativa, minimiza ou fecha a janela `id` de outro programa.
    pub fn agir(&mut self, id: u32, a: Acao) {
        self.cmds.push(Cmd::Aberta(id, a));
    }
    /// Onde fica o ícone da janela `id`: o KWin anima o minimizar para lá.
    pub fn icone_em(&mut self, id: u32, r: Option<Rect>) {
        self.cmds.push(Cmd::IconeEm(id, r));
    }
    pub fn mostrar_mesa(&mut self) {
        self.cmds.push(Cmd::MostrarMesa);
    }
}

// ---------- pedidos de outras threads ----------

type Criar = Box<dyn FnOnce(&mut Cx) -> Box<dyn Janela> + Send>;

enum Pedido {
    Abrir(Opcoes, Criar, Option<String>),
    Fechar(String),
    Aviso(String, u32, usize, isize),
    Mandar(String, Evento),
    Evento(u64, Evento),
    #[cfg(debug_assertions)]
    Mods(Mods),
    /// Grava o quadro atual da janela neste PNG.
    #[cfg(debug_assertions)]
    Foto(String, PathBuf),
}

struct Portao {
    fila: Vec<Pedido>,
    acorda: Option<ping::Ping>,
    thread: Option<std::thread::JoinHandle<()>>,
    abertas: Vec<String>,
}

type Porta = &'static Mutex<Portao>;
const FECHADO: Portao = Portao { fila: Vec::new(), acorda: None, thread: None, abertas: Vec::new() };
static JANELAS: Mutex<Portao> = Mutex::new(FECHADO);
/// A ilha tem a thread dela: uma janela pesada não atrasa a animação.
static ILHA: Mutex<Portao> = Mutex::new(FECHADO);

fn porta(chave: &str) -> Porta {
    if chave == super::ilha::CHAVE { &ILHA } else { &JANELAS }
}

fn pedir(porta: Porta, p: Pedido) {
    let mut g = porta.lock().unwrap();
    if g.acorda.is_none() {
        if !matches!(p, Pedido::Abrir(..)) {
            return; // sem janelas não há a quem avisar
        }
        let Ok((ping, fonte)) = ping::make_ping() else { return };
        g.acorda = Some(ping);
        g.fila.clear();
        g.thread = std::thread::Builder::new().name("janelas".into()).spawn(move || {
            if let Err(e) = laco(fonte, porta) {
                crate::log(&format!("janelas: {e}"));
                let mut g = porta.lock().unwrap();
                g.acorda = None;
                g.fila.clear();
                g.abertas.clear();
            }
        }).ok();
    }
    g.fila.push(p);
    if let Some(a) = &g.acorda {
        a.ping();
    }
}

/// Abre a janela; `criar` roda na thread das janelas. Já aberta: vem para a frente.
pub fn abrir(o: Opcoes, criar: impl FnOnce(&mut Cx) -> Box<dyn Janela> + Send + 'static) {
    abrir_com(o, None, criar);
}

/// Como `abrir`, com o passe (xdg-activation) que deixa a janela tomar o foco.
pub fn abrir_com(o: Opcoes, passe: Option<String>, criar: impl FnOnce(&mut Cx) -> Box<dyn Janela> + Send + 'static) {
    pedir(porta(&o.chave), Pedido::Abrir(o, Box::new(criar), passe));
}

pub fn fechar(chave: &str) {
    pedir(porta(chave), Pedido::Fechar(chave.into()));
}

/// `Evento::Aviso` para a janela `chave`, de qualquer thread.
pub fn avisar(chave: &str, msg: u32, wp: usize, lp: isize) {
    pedir(porta(chave), Pedido::Aviso(chave.into(), msg, wp, lp));
}

/// Qualquer evento para a janela `chave`, de qualquer thread (resposta de seletor, etc.).
pub fn mandar(chave: &str, e: Evento) {
    pedir(porta(chave), Pedido::Mandar(chave.into(), e));
}

pub fn aberta(chave: &str) -> bool {
    porta(chave).lock().unwrap().abertas.iter().any(|c| c == chave)
}

/// Roteiro de teste (`ILHOTA_ROTEIRO=arquivo`), uma ação por linha, coordenadas em pixels:
/// `janela chave` · `espera ms` · `mover x y` · `clicar x y` · `duplo x y` · `direito x y` ·
/// `apertar x y` · `soltar x y` · `roda x y dentes` · `tecla ctrl+shift+F5` · `texto olá` ·
/// `aviso msg wp lp` · `meio x y` · `sair` · `largar x y caminho` · `foto nome` (grava o quadro atual em $ILHOTA_FOTOS/nome.png) · `fechar` ·
/// `memoria nome` · `mods ctrl+shift` · `png arquivo` (como se colasse a imagem).
#[cfg(debug_assertions)]
fn roteiro() {
    static UMA: std::sync::Once = std::sync::Once::new();
    let mut primeira = false;
    UMA.call_once(|| primeira = true);
    if !primeira {
        return;
    }
    let Some(txt) = std::env::var_os("ILHOTA_ROTEIRO").and_then(|p| std::fs::read_to_string(p).ok()) else { return };
    let _ = std::thread::Builder::new().name("roteiro".into()).spawn(move || {
        let mut chave = String::new();
        for l in txt.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            let (cmd, resto) = l.split_once(' ').unwrap_or((l, ""));
            let n: Vec<f32> = resto.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            let (x, y) = (n.first().copied().unwrap_or(0.0), n.get(1).copied().unwrap_or(0.0));
            let m = |e| mandar(&chave, e);
            let clique = |botao, vezes| {
                m(Evento::Mover { x, y });
                for cliques in 1..=vezes {
                    m(Evento::Apertar { x, y, botao, cliques });
                    m(Evento::Soltar { x, y, botao });
                }
            };
            match cmd {
                "janela" => chave = resto.into(),
                "espera" => std::thread::sleep(Duration::from_millis(x as u64)),
                "mover" => m(Evento::Mover { x, y }),
                "clicar" => clique(Botao::Esq, 1),
                "duplo" => clique(Botao::Esq, 2),
                "direito" => clique(Botao::Dir, 1),
                "apertar" => m(Evento::Apertar { x, y, botao: Botao::Esq, cliques: 1 }),
                "soltar" => m(Evento::Soltar { x, y, botao: Botao::Esq }),
                "meio" => clique(Botao::Meio, 1),
                "sair" => m(Evento::Sair),
                // largar x y caminho
                "largar" => m(Evento::Largou { x, y, dados: Conteudo { arquivos: vec![resto.splitn(3, ' ').nth(2).unwrap_or("").into()], ..Default::default() } }),
                "png" => m(Evento::Colou(Conteudo { png: std::fs::read(resto).ok(), ..Default::default() })),
                // valem para os cliques seguintes, até outro `mods` (vazio solta)
                "mods" => pedir(porta(&chave), Pedido::Mods(Mods { ctrl: resto.contains("ctrl"), shift: resto.contains("shift"), alt: resto.contains("alt"), logo: false })),
                "roda" => m(Evento::Roda { x, y, dx: 0.0, dy: n.get(2).copied().unwrap_or(-1.0) }),
                "texto" => resto.chars().for_each(|c| m(Evento::Letra(c))),
                "tecla" => {
                    let t = resto.to_lowercase();
                    let mods = Mods { ctrl: t.contains("ctrl+"), shift: t.contains("shift+"), alt: t.contains("alt+"), logo: t.contains("logo+") };
                    let nome = t.rsplit('+').next().unwrap_or("").to_string();
                    let v = match nome.as_str() {
                        "enter" => vk::RETURN,
                        "esc" => vk::ESCAPE,
                        "tab" => vk::TAB,
                        "back" => vk::BACK,
                        "del" => vk::DELETE,
                        "esq" => vk::LEFT,
                        "dir" => vk::RIGHT,
                        "cima" => vk::UP,
                        "baixo" => vk::DOWN,
                        "home" => vk::HOME,
                        "end" => vk::END,
                        "pgup" => vk::PRIOR,
                        "pgdn" => vk::NEXT,
                        "espaco" => vk::SPACE,
                        f if f.len() > 1 && f.starts_with('f') => vk::F1 + f[1..].parse::<u32>().unwrap_or(1) - 1,
                        c => c.chars().next().map_or(0, |c| c.to_ascii_uppercase() as u32),
                    };
                    pedir(porta(&chave), Pedido::Mods(mods));
                    m(Evento::Tecla { vk: v, sim: Keysym::NoSymbol, repetida: false });
                    let txt = if nome == "espaco" { " " } else { nome.as_str() };
                    let txt = (v >= 0x20 && txt.chars().count() == 1).then_some(txt);
                    letras(v, txt, mods).into_iter().for_each(|c| m(Evento::Letra(c)));
                    m(Evento::TeclaSolta { vk: v });
                    pedir(porta(&chave), Pedido::Mods(Mods::default()));
                }
                "foto" => {
                    std::thread::sleep(Duration::from_millis(250));
                    if let Some(d) = std::env::var_os("ILHOTA_FOTOS").map(PathBuf::from) {
                        pedir(porta(&chave), Pedido::Foto(chave.clone(), d.join(format!("{resto}.png"))));
                    }
                }
                // aviso para a ilha: mensagem wp lp
                "aviso" => crate::platform::post(0, x as u32, y as usize, n.get(2).copied().unwrap_or(0.0) as isize),
                "fechar" => fechar(&chave),
                // memoria nome [apara]: CPU gasta, em uso, livre no malloc e residente
                "memoria" => {
                    let t = Instant::now();
                    if resto.ends_with("apara") {
                        unsafe { libc::malloc_trim(0) };
                        eprintln!("MEM aparar levou {:?}", t.elapsed());
                    }
                    let m = unsafe { libc::mallinfo2() };
                    let rss = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
                    let kb = |k: &str| rss.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).unwrap_or("?").to_string();
                    let mut c: libc::timespec = unsafe { std::mem::zeroed() };
                    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut c) };
                    eprintln!("MEM {resto}: cpu {} ms uso {} livre {} mmap {} anon {} shm {}", c.tv_sec * 1000 + c.tv_nsec / 1_000_000, m.uordblks / 1024, m.fordblks / 1024, m.hblkhd / 1024, kb("RssAnon:"), kb("RssShmem:"));
                }
                _ => eprintln!("roteiro: não entendi: {l}"),
            }
        }
    });
}

/// Espera a última janela fechar (para `ilhota --explorer` e afins, sem a ilha).
pub fn esperar() {
    espera_thread(&JANELAS);
}

/// Espera a ilha fechar.
pub fn esperar_ilha() {
    espera_thread(&ILHA);
}

fn espera_thread(p: Porta) {
    let t = p.lock().unwrap().thread.take();
    if let Some(t) = t {
        let _ = t.join();
    }
}

// ---------- a thread ----------

enum Surf {
    Janela(Window),
    Camada(LayerSurface),
}

impl Surf {
    fn wl(&self) -> &wl_surface::WlSurface {
        match self {
            Surf::Janela(w) => w.wl_surface(),
            Surf::Camada(l) => l.wl_surface(),
        }
    }
}

/// `a` em pixels inteiros, dentro de `b`.
fn cabe(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.floor().clamp(0.0, b.w), a.y.floor().clamp(0.0, b.h));
    Rect::new(x, y, (a.x + a.w).ceil().clamp(x, b.w) - x, (a.y + a.h).ceil().clamp(y, b.h) - y)
}

fn uniao(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(x, y, (a.x + a.w).max(b.x + b.w) - x, (a.y + a.h).max(b.y + b.h) - y)
}

struct Item {
    id: u64,
    surf: Surf,
    corpo: Box<dyn Janela>,
    cx: Cx,
    r: Renderer,
    pool: SlotPool,
    /// Tamanho lógico atual e o de antes de maximizar.
    lw: u32,
    lh: u32,
    livre: (u32, u32),
    sem_borda: bool,
    /// Escala inteira da tela, para compositor sem escala fracionada.
    inteira: i32,
    viewport: Option<wp_viewport::WpViewport>,
    fracao: Option<fesc::WpFractionalScaleV1>,
    desfoque: Option<dsup::ExtBackgroundEffectSurfaceV1>,
    saida: Option<wl_output::WlOutput>,
    vigia: bool,
    pronta: bool,
    suja: bool,
    /// Onde o quadro que está na tela tem desenho (`None` = nele todo) e o tamanho dele.
    cheio: Option<Rect>,
    pintado: (i32, i32),
    quadro: Option<Instant>,
    timers: Vec<(u32, Duration, Instant)>,
    borda: Option<Borda>,
    clique: Option<(Instant, f32, f32, Botao, u8)>,
    passe: Option<String>,
}

pub(super) struct Host {
    porta: Porta,
    registry: RegistryState,
    seat: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    shm: Shm,
    xdg: XdgShell,
    camadas: Option<LayerShell>,
    dados: Option<DataDeviceManagerState>,
    dispositivo: Option<DataDevice>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    fracoes: Option<fman::WpFractionalScaleManagerV1>,
    desfoques: Option<dman::ExtBackgroundEffectManagerV1>,
    sabe_desfocar: bool,
    pub(super) plasma: Plasma,
    ativacao: Option<xdg_activation_v1::XdgActivationV1>,
    laco: LoopHandle<'static, Host>,
    conn: Connection,
    qh: QueueHandle<Host>,
    assento: Option<wl_seat::WlSeat>,
    teclado: Option<wl_keyboard::WlKeyboard>,
    ponteiro: Option<ThemedPointer>,
    cursor: Cursor,
    serial: u32,
    mods: Mods,
    itens: Vec<Item>,
    prox: u64,
    com_foco: Option<u64>,
    sob_mouse: Option<u64>,
    copia: Option<(CopyPasteSource, Conteudo)>,
    arrasto: Option<(DragSource, Vec<PathBuf>, u64, bool)>,
    /// Janela e posição do arrasto que está passando por cima.
    sobre: Option<(u64, f32, f32)>,
}

impl Dispatch<wp_viewporter::WpViewporter, ()> for Host {
    fn event(_: &mut Self, _: &wp_viewporter::WpViewporter, _: wp_viewporter::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wp_viewport::WpViewport, ()> for Host {
    fn event(_: &mut Self, _: &wp_viewport::WpViewport, _: wp_viewport::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<fman::WpFractionalScaleManagerV1, ()> for Host {
    fn event(_: &mut Self, _: &fman::WpFractionalScaleManagerV1, _: fman::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<xdg_activation_v1::XdgActivationV1, ()> for Host {
    fn event(_: &mut Self, _: &xdg_activation_v1::XdgActivationV1, _: xdg_activation_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<dman::ExtBackgroundEffectManagerV1, ()> for Host {
    fn event(h: &mut Self, _: &dman::ExtBackgroundEffectManagerV1, e: dman::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let dman::Event::Capabilities { flags } = e {
            h.sabe_desfocar = flags.into_result().is_ok_and(|f| f.contains(dman::Capability::Blur));
            for i in &mut h.itens {
                i.cx.sabe_desfocar = h.sabe_desfocar;
                i.suja = true;
            }
        }
    }
}
impl Dispatch<dsup::ExtBackgroundEffectSurfaceV1, ()> for Host {
    fn event(_: &mut Self, _: &dsup::ExtBackgroundEffectSurfaceV1, _: dsup::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<fesc::WpFractionalScaleV1, u64> for Host {
    fn event(h: &mut Self, _: &fesc::WpFractionalScaleV1, e: fesc::Event, id: &u64, _: &Connection, _: &QueueHandle<Self>) {
        if let fesc::Event::PreferredScale { scale } = e {
            h.escala(*id, scale as f32 / 120.0);
        }
    }
}

fn laco(fonte: ping::PingSource, porta: Porta) -> Result<(), String> {
    fn txt(e: impl std::fmt::Display) -> String {
        e.to_string()
    }
    let conn = Connection::connect_to_env().map_err(txt)?;
    let (globals, queue) = registry_queue_init::<Host>(&conn).map_err(txt)?;
    let qh = queue.handle();
    let mut ev: EventLoop<'static, Host> = EventLoop::try_new().map_err(txt)?;
    WaylandSource::new(conn.clone(), queue).insert(ev.handle()).map_err(txt)?;
    ev.handle().insert_source(fonte, |_, _, h: &mut Host| h.pedidos()).map_err(txt)?;
    let mut h = Host {
        porta,
        registry: RegistryState::new(&globals),
        seat: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(txt)?,
        shm: Shm::bind(&globals, &qh).map_err(txt)?,
        xdg: XdgShell::bind(&globals, &qh).map_err(txt)?,
        camadas: LayerShell::bind(&globals, &qh).ok(),
        dados: DataDeviceManagerState::bind(&globals, &qh).ok(),
        dispositivo: None,
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        fracoes: globals.bind(&qh, 1..=1, ()).ok(),
        ativacao: globals.bind(&qh, 1..=1, ()).ok(),
        desfoques: globals.bind(&qh, 1..=1, ()).ok(),
        sabe_desfocar: false,
        plasma: Plasma::default(),
        laco: ev.handle(),
        conn,
        qh,
        assento: None,
        teclado: None,
        ponteiro: None,
        cursor: Cursor::Default,
        serial: 0,
        mods: Mods::default(),
        itens: Vec::new(),
        prox: 1,
        com_foco: None,
        sob_mouse: None,
        copia: None,
        arrasto: None,
        sobre: None,
    };
    h.pedidos();
    #[cfg(debug_assertions)]
    roteiro();
    loop {
        if h.itens.is_empty() {
            // some junto com a última janela, sem perder um pedido que chegou agora
            let mut g = porta.lock().unwrap();
            if g.fila.is_empty() {
                g.acorda = None;
                g.abertas.clear();
                break;
            }
            drop(g);
            h.pedidos();
            continue;
        }
        let espera = h.espera();
        ev.dispatch(espera, &mut h).map_err(txt)?;
        h.relogio();
        h.avisa_abertas();
        h.pinta();
    }
    drop(h);
    drop(ev);
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::malloc_trim(0); // devolve ao sistema a memória das janelas
    }
    Ok(())
}

impl Host {
    fn pedidos(&mut self) {
        let lista = std::mem::take(&mut self.porta.lock().unwrap().fila);
        for p in lista {
            match p {
                Pedido::Abrir(o, criar, passe) => self.abrir(o, criar, passe),
                Pedido::Fechar(c) => {
                    if let Some(id) = self.itens.iter().find(|i| i.cx.chave == c).map(|i| i.id) {
                        self.fechar(id);
                    }
                }
                Pedido::Aviso(c, m, w, l) => {
                    if let Some(id) = self.itens.iter().find(|i| i.cx.chave == c).map(|i| i.id) {
                        self.manda(id, Evento::Aviso(m, w, l));
                    }
                }
                Pedido::Mandar(c, e) => {
                    if let Some(id) = self.itens.iter().find(|i| i.cx.chave == c).map(|i| i.id) {
                        self.manda(id, e);
                    }
                }
                Pedido::Evento(id, e) => self.manda(id, e),
                #[cfg(debug_assertions)]
                Pedido::Mods(m) => self.mods = m,
                #[cfg(debug_assertions)]
                Pedido::Foto(chave, arq) => {
                    self.pinta();
                    match self.itens.iter_mut().find(|i| i.cx.chave == chave) {
                        Some(i) => {
                            // o quadro pode estar à espera do compositor: a foto não espera
                            i.r.begin();
                            i.corpo.desenhar(&mut i.r, &mut i.cx);
                            i.suja = true;
                            if let Err(e) = i.r.save_png(&arq.to_string_lossy()) {
                                eprintln!("foto: {e}");
                            }
                        }
                        None => eprintln!("foto: a janela {chave} não está aberta"),
                    }
                }
            }
        }
    }

    fn abrir(&mut self, o: Opcoes, criar: Criar, passe: Option<String>) {
        if let Some(i) = self.itens.iter().find(|i| i.cx.chave == o.chave) {
            if let (Some(a), Some(p)) = (&self.ativacao, passe) {
                a.activate(p, i.surf.wl());
            }
            return;
        }
        let id = self.prox;
        self.prox += 1;
        let surface = self.compositor.create_surface(&self.qh);
        let viewport = self.viewporter.as_ref().map(|v| v.get_viewport(&surface, &self.qh, ()));
        // sem viewport a escala fracionada não tem como ser aplicada
        let fracao = self.fracoes.as_ref().filter(|_| viewport.is_some()).map(|f| f.get_fractional_scale(&surface, &self.qh, id));
        let (w, h) = (o.largura.max(1), o.altura.max(1));
        // painel aberto a partir da dock nasce no monitor dela
        let saida = self.sob_mouse.and_then(|m| self.pos(m)).and_then(|p| self.itens[p].saida.clone());
        let mut sem_borda = false;
        let surf = match (&o.tipo, &self.camadas) {
            (Tipo::Camada { camada, ancora, reserva, margem, teclado }, Some(shell)) => {
                let l = shell.create_layer_surface(&self.qh, surface, *camada, Some(o.chave.clone()), saida.as_ref());
                l.set_anchor(*ancora);
                l.set_exclusive_zone(*reserva);
                l.set_margin(margem.0, margem.1, margem.2, margem.3);
                l.set_keyboard_interactivity(*teclado);
                l.set_size(o.largura, o.altura);
                l.commit();
                Surf::Camada(l)
            }
            (t, _) => {
                sem_borda = matches!(t, Tipo::SemBorda);
                let deco = if sem_borda { WindowDecorations::RequestClient } else { WindowDecorations::RequestServer };
                let win = self.xdg.create_window(surface, deco, &self.qh);
                win.set_title(&o.titulo);
                win.set_app_id("ilhota");
                win.set_min_size(Some(o.min));
                win.commit();
                Surf::Janela(win)
            }
        };
        let (Ok(pool), Ok(r)) = (SlotPool::new((w * h * 4) as usize, &self.shm), Renderer::new(w as i32, h as i32, 1.0, &o.fonte)) else {
            crate::log("janelas: sem memória para abrir");
            return;
        };
        let mut cx = Cx { w: w as f32, h: h as f32, s: 1.0, mods: self.mods, maximizada: false, ativa: false, chave: o.chave.clone(), tela: self.tela(saida.as_ref()), alfa: 1.0, sabe_desfocar: self.sabe_desfocar, so_em: None, so: None, cmds: Vec::new() };
        let corpo = criar(&mut cx);
        self.itens.push(Item {
            id,
            surf,
            corpo,
            cx,
            r,
            pool,
            lw: w,
            lh: h,
            livre: (w, h),
            sem_borda,
            inteira: 1,
            viewport,
            fracao,
            desfoque: None,
            saida,
            vigia: false,
            pronta: false,
            suja: true,
            cheio: None,
            pintado: (0, 0),
            quadro: None,
            timers: Vec::new(),
            borda: None,
            clique: None,
            passe,
        });
        self.porta.lock().unwrap().abertas.push(o.chave);
        self.executa(id);
    }

    fn pos(&self, id: u64) -> Option<usize> {
        self.itens.iter().position(|i| i.id == id)
    }

    fn da_surface(&self, s: &wl_surface::WlSurface) -> Option<u64> {
        self.itens.iter().find(|i| i.surf.wl() == s).map(|i| i.id)
    }

    fn manda(&mut self, id: u64, e: Evento) {
        let mods = self.mods;
        let Some(p) = self.pos(id) else { return };
        let i = &mut self.itens[p];
        i.cx.mods = mods;
        i.corpo.evento(e, &mut i.cx);
        self.executa(id);
    }

    fn fechar(&mut self, id: u64) {
        let Some(p) = self.pos(id) else { return };
        let i = &mut self.itens[p];
        if !i.corpo.fechando(&mut i.cx) {
            self.executa(id);
            return;
        }
        let i = self.itens.remove(p);
        if let Some(d) = &i.desfoque {
            d.destroy();
        }
        if let Some(f) = &i.fracao {
            f.destroy();
        }
        if let Some(v) = &i.viewport {
            v.destroy();
        }
        self.porta.lock().unwrap().abertas.retain(|c| *c != i.cx.chave);
        self.com_foco = self.com_foco.filter(|f| *f != id);
        self.sob_mouse = self.sob_mouse.filter(|f| *f != id);
        self.sobre = self.sobre.filter(|f| f.0 != id);
    }

    /// Cumpre os pedidos que a janela deixou em `cx`.
    fn executa(&mut self, id: u64) {
        let Some(p) = self.pos(id) else { return };
        let cmds = std::mem::take(&mut self.itens[p].cx.cmds);
        for c in cmds {
            let Some(p) = self.pos(id) else { return };
            let i = &mut self.itens[p];
            match c {
                Cmd::Redesenhar => i.suja = true,
                Cmd::Timer(t, ms) => {
                    i.timers.retain(|x| x.0 != t);
                    if let Some(ms) = ms {
                        let d = Duration::from_millis(ms.max(1) as u64);
                        i.timers.push((t, d, Instant::now() + d));
                    }
                }
                Cmd::Fechar => return self.fechar(id),
                Cmd::Titulo(t) => {
                    if let Surf::Janela(w) = &i.surf {
                        w.set_title(t);
                    }
                }
                Cmd::Maximizar => {
                    if let Surf::Janela(w) = &i.surf {
                        if i.cx.maximizada { w.unset_maximized() } else { w.set_maximized() }
                    }
                }
                Cmd::Minimizar => {
                    if let Surf::Janela(w) = &i.surf {
                        w.set_minimized();
                    }
                }
                Cmd::Mover => {
                    if let (Surf::Janela(w), Some(s)) = (&i.surf, &self.assento) {
                        w.move_(s, self.serial);
                    }
                }
                Cmd::Redimensionar(b) => {
                    if let (Surf::Janela(w), Some(s)) = (&i.surf, &self.assento) {
                        w.resize(s, self.serial, b);
                    }
                }
                Cmd::Cursor(c) => {
                    if i.borda.is_none() {
                        self.poe_cursor(c);
                    }
                }
                Cmd::Copiar(c) => self.copiar(c),
                Cmd::Colar => self.colar(id),
                Cmd::Arrastar(a) => self.arrastar(id, a),
                Cmd::Tamanho(w, h) => {
                    match &i.surf {
                        Surf::Camada(l) => {
                            l.set_size(w, h);
                            l.commit();
                        }
                        Surf::Janela(_) => i.livre = (w, h),
                    }
                    // 0 = a tela toda: a largura de verdade vem no configure
                    let (w, h) = (if w == 0 { i.lw } else { w }, if h == 0 { i.lh } else { h });
                    self.redimensiona(id, w, h);
                }
                Cmd::Margem(t, d, b, e) => {
                    if let Surf::Camada(l) = &i.surf {
                        l.set_margin(t, d, b, e);
                        l.commit();
                    }
                }
                Cmd::Reserva(px) => {
                    if let Surf::Camada(l) = &i.surf {
                        l.set_exclusive_zone(px);
                        l.commit();
                    }
                }
                Cmd::Entrada(areas) => {
                    if let Ok(reg) = Region::new(&self.compositor) {
                        let s = i.cx.s;
                        for a in areas {
                            reg.add((a.x / s).floor() as i32, (a.y / s).floor() as i32, (a.w / s).ceil() as i32, (a.h / s).ceil() as i32);
                        }
                        i.surf.wl().set_input_region(Some(reg.wl_region()));
                        i.surf.wl().commit();
                    }
                }
                Cmd::Teclado(k) => {
                    if let Surf::Camada(l) = &i.surf {
                        l.set_keyboard_interactivity(k);
                        l.commit();
                    }
                }
                Cmd::Desfoque(area) => {
                    let Some(m) = &self.desfoques else { continue };
                    let d = i.desfoque.get_or_insert_with(|| m.get_background_effect(i.surf.wl(), &self.qh, ()));
                    if let Ok(reg) = Region::new(&self.compositor) {
                        for (x, y, w, h) in area.map(|(r, raio)| faixas(r, raio, i.cx.s)).unwrap_or_default() {
                            reg.add(x, y, w, h);
                        }
                        d.set_blur_region(area.is_some().then(|| reg.wl_region()));
                        i.surf.wl().commit();
                    }
                }
                Cmd::VigiarAbertas => {
                    i.vigia = true;
                    self.plasma.ligar(&self.registry, &self.qh);
                }
                Cmd::Aberta(j, a) => self.plasma.agir(j, a),
                Cmd::IconeEm(j, r) => {
                    let s = i.cx.s;
                    let r = r.map(|r| ((r.x / s).max(0.0) as u32, (r.y / s).max(0.0) as u32, (r.w / s) as u32, (r.h / s) as u32));
                    self.plasma.icone_em(j, i.surf.wl(), r);
                }
                Cmd::MostrarMesa => self.plasma.mostrar_mesa(),
            }
        }
    }

    fn avisa_abertas(&mut self) {
        if std::mem::take(&mut self.plasma.mudou) {
            let l = self.plasma.lista();
            for id in self.itens.iter().filter(|i| i.vigia).map(|i| i.id).collect::<Vec<_>>() {
                self.manda(id, Evento::Abertas(l.clone()));
            }
        }
    }

    /// Lugar e tamanho lógicos do monitor (sem saber qual, o primeiro).
    fn tela(&self, o: Option<&wl_output::WlOutput>) -> Rect {
        let i = match o {
            Some(o) => self.outputs.info(o),
            None => self.outputs.outputs().next().and_then(|o| self.outputs.info(&o)),
        };
        let Some(i) = i else { return Rect::default() };
        let ((x, y), (w, h)) = (i.logical_position.unwrap_or(i.location), i.logical_size.unwrap_or_default());
        Rect::new(x as f32, y as f32, w as f32, h as f32)
    }

    fn poe_cursor(&mut self, c: Cursor) {
        if self.cursor != c {
            self.cursor = c;
            if let Some(p) = &self.ponteiro {
                let _ = p.set_cursor(&self.conn, c);
            }
        }
    }

    fn escala(&mut self, id: u64, s: f32) {
        let Some(p) = self.pos(id) else { return };
        if (self.itens[p].cx.s - s).abs() > 0.001 {
            self.itens[p].cx.s = s;
            let (w, h) = (self.itens[p].lw, self.itens[p].lh);
            self.redimensiona(id, w, h);
        }
    }

    fn redimensiona(&mut self, id: u64, w: u32, h: u32) {
        let Some(p) = self.pos(id) else { return };
        let i = &mut self.itens[p];
        (i.lw, i.lh) = (w.max(1), h.max(1));
        let (pw, ph) = ((i.lw as f32 * i.cx.s).round(), (i.lh as f32 * i.cx.s).round());
        i.suja = true;
        if (pw, ph) == (i.cx.w, i.cx.h) && i.r.scale == i.cx.s {
            return;
        }
        (i.cx.w, i.cx.h) = (pw, ph);
        i.r.set_scale(i.cx.s);
        let _ = i.r.resize(pw as i32, ph as i32);
        // a reserva de quadros só cresce: quem encolheu começa outra (os quadros em uso
        // continuam valendo até o compositor soltar)
        let quadro = i.r.width as usize * i.r.height as usize * 4;
        if i.pool.len() > 4 * quadro {
            if let Ok(p) = SlotPool::new(2 * quadro, &self.shm) {
                i.pool = p;
            }
        }
        self.manda(id, Evento::Tamanho);
    }

    // ---------- tempo ----------

    fn espera(&self) -> Option<Duration> {
        let agora = Instant::now();
        let mut m: Option<Instant> = None;
        for i in &self.itens {
            for t in &i.timers {
                m = Some(m.map_or(t.2, |x| x.min(t.2)));
            }
            if i.pronta && i.suja {
                // esperando o quadro anterior; escondida, o compositor nem responde
                let v = i.quadro.map_or(agora, |q| q + Duration::from_secs(1));
                m = Some(m.map_or(v, |x| x.min(v)));
            }
        }
        m.map(|t| t.saturating_duration_since(agora))
    }

    fn relogio(&mut self) {
        let agora = Instant::now();
        let mut venceu = Vec::new();
        for i in &mut self.itens {
            for t in &mut i.timers {
                if t.2 <= agora {
                    t.2 = agora + t.1;
                    venceu.push((i.id, t.0));
                }
            }
        }
        for (id, t) in venceu {
            // um timer pode ter cancelado o outro no caminho
            if self.itens.iter().any(|i| i.id == id && i.timers.iter().any(|x| x.0 == t)) {
                self.manda(id, Evento::Timer(t));
            }
        }
    }

    // ---------- desenho ----------

    fn pinta(&mut self) {
        for p in 0..self.itens.len() {
            // uma janela pode ter fechado ao desenhar a anterior; quem sobrou suja vem na volta seguinte
            let Some(i) = self.itens.get_mut(p) else { break };
            if !i.pronta || !i.suja || i.quadro.is_some_and(|q| q.elapsed() < Duration::from_secs(1)) {
                continue;
            }
            let id = i.id;
            i.corpo.antes(&mut i.cx);
            self.executa(id);
            let Some(p) = self.pos(id) else { break };
            let i = &mut self.itens[p];
            i.suja = false;
            if i.cx.so.is_none() {
                i.r.begin();
            }
            i.cx.mods = self.mods;
            i.corpo.desenhar(&mut i.r, &mut i.cx);
            if i.sem_borda && !i.cx.maximizada {
                i.r.arredonda_cantos(10.0 * i.cx.s);
            }
            let (bw, bh) = (i.r.width, i.r.height);
            let Ok((buffer, tela)) = i.pool.create_buffer(bw, bh, bw * 4, wl_shm::Format::Argb8888) else {
                i.suja = true;
                i.quadro = Some(Instant::now());
                continue;
            };
            let todo = Rect::new(0.0, 0.0, bw as f32, bh as f32);
            let area = i.cx.so_em.take().map(|a| cabe(a, todo));
            i.r.copy_bgra_linhas(tela, area.map(|a| (a.y as usize, (a.y + a.h) as usize)));
            // o que muda na tela: onde há desenho agora e onde havia antes
            let dano = match (i.cx.so.take(), area, i.cheio) {
                (Some(a), ..) => cabe(a.inflate(1.0), todo),
                (_, Some(a), Some(b)) if i.pintado == (bw, bh) => uniao(a, b),
                _ => todo,
            };
            (i.cheio, i.pintado) = (area, (bw, bh));
            if i.cx.alfa < 1.0 {
                // premultiplicado: a opacidade vale para os quatro canais
                let a = (i.cx.alfa.max(0.0) * 256.0) as u16;
                tela.iter_mut().for_each(|b| *b = ((*b as u16 * a) >> 8) as u8);
            }
            let s = i.surf.wl();
            match &i.viewport {
                Some(v) if i.fracao.is_some() => v.set_destination(i.lw as i32, i.lh as i32),
                _ => s.set_buffer_scale(i.inteira),
            }
            if let Surf::Janela(w) = &i.surf {
                // sem transparência no meio: o compositor não precisa pintar o que está atrás
                let c = if i.sem_borda && !i.cx.maximizada { 10 } else { 0 };
                if let Ok(reg) = Region::new(&self.compositor) {
                    reg.add(0, c, i.lw as i32, i.lh as i32 - 2 * c);
                    s.set_opaque_region(Some(reg.wl_region()));
                }
                w.xdg_surface().set_window_geometry(0, 0, i.lw as i32, i.lh as i32);
            }
            s.damage_buffer(dano.x as i32, dano.y as i32, dano.w as i32, dano.h as i32);
            s.frame(&self.qh, s.clone());
            i.quadro = Some(Instant::now());
            let _ = buffer.attach_to(s);
            s.commit();
            let id = i.id;
            if let (Some(a), Some(t)) = (&self.ativacao, i.passe.take()) {
                a.activate(t, i.surf.wl());
            }
            self.executa(id);
            if self.itens.len() <= p {
                break; // fechou durante o desenho
            }
        }
    }

    // ---------- área de transferência e arrasto ----------

    fn copiar(&mut self, c: Conteudo) {
        let (Some(m), Some(d)) = (&self.dados, &self.dispositivo) else { return };
        let src = m.create_copy_paste_source(&self.qh, tipos(&c));
        src.set_selection(d, self.serial);
        self.copia = Some((src, c));
    }

    fn colar(&mut self, id: u64) {
        let Some(oferta) = self.dispositivo.as_ref().and_then(|d| d.data().selection_offer()) else {
            return self.manda(id, Evento::Colou(Conteudo::default()));
        };
        let canos = canos(&oferta.with_mime_types(|m| m.to_vec()), |m| oferta.receive(m).ok());
        let _ = self.conn.flush();
        let porta = self.porta;
        ler_canos(canos, move |c| pedir(porta, Pedido::Evento(id, Evento::Colou(c))));
    }

    fn arrastar(&mut self, id: u64, arquivos: Vec<PathBuf>) {
        let (Some(m), Some(d), Some(p)) = (&self.dados, &self.dispositivo, self.pos(id)) else { return };
        if arquivos.is_empty() {
            return;
        }
        let c = Conteudo { arquivos: arquivos.clone(), ..Default::default() };
        let src = m.create_drag_and_drop_source(&self.qh, tipos(&c), DndAction::Copy | DndAction::Move);
        src.start_drag(d, self.itens[p].surf.wl(), None, self.serial);
        self.arrasto = Some((src, arquivos, id, false));
    }

    // ---------- teclado ----------

    fn tecla(&mut self, e: &KeyEvent, repetida: bool) {
        let Some(id) = self.com_foco else { return };
        let v = vk_de(e.keysym);
        self.manda(id, Evento::Tecla { vk: v, sim: e.keysym, repetida });
        for c in letras(v, e.utf8.as_deref(), self.mods) {
            self.manda(id, Evento::Letra(c));
        }
    }
}

/// Retângulo de cantos redondos (pixels) em faixas lógicas, que é o que uma região aceita.
fn faixas(r: Rect, raio: f32, s: f32) -> Vec<(i32, i32, i32, i32)> {
    let (x0, y0, x1, y1) = (r.x / s, r.y / s, (r.x + r.w) / s, (r.y + r.h) / s);
    let q = (raio / s).min((x1 - x0) / 2.0).min((y1 - y0) / 2.0).max(0.0);
    let n = q.ceil() as i32;
    let faixa = |y: i32, h: i32, dentro: f32| {
        let (a, b) = ((x0 + dentro).ceil() as i32, (x1 - dentro).floor() as i32);
        (a, y, (b - a).max(0), h)
    };
    let (topo, base) = (y0.ceil() as i32, y1.floor() as i32);
    let mut v = vec![faixa(topo + n, (base - topo - 2 * n).max(0), 0.0)];
    for i in 0..n {
        let d = q - (i as f32 + 0.5);
        let dentro = q - (q * q - d * d).max(0.0).sqrt();
        v.push(faixa(topo + i, 1, dentro));
        v.push(faixa(base - 1 - i, 1, dentro));
    }
    v
}

/// O que o WM_CHAR do Windows mandaria para esta tecla.
fn letras(v: u32, utf8: Option<&str>, m: Mods) -> Vec<char> {
    match v {
        vk::BACK => vec![if m.ctrl { '\x7f' } else { '\x08' }],
        vk::RETURN => vec![if m.ctrl { '\n' } else { '\r' }],
        vk::ESCAPE => vec!['\x1b'],
        vk::TAB => vec!['\t'],
        vk::DELETE => vec![],
        0x41..=0x5A if m.ctrl && !m.alt => vec![(v as u8 - 0x40) as char],
        _ if (m.ctrl && !m.alt) || m.logo => vec![],
        _ => utf8.unwrap_or("").chars().filter(|c| !c.is_control()).collect(),
    }
}

/// Tecla do xkb → código do Windows.
pub fn vk_de(k: Keysym) -> u32 {
    match k {
        Keysym::BackSpace => vk::BACK,
        Keysym::Tab | Keysym::ISO_Left_Tab => vk::TAB,
        Keysym::Return | Keysym::KP_Enter => vk::RETURN,
        Keysym::Escape => vk::ESCAPE,
        Keysym::space => vk::SPACE,
        Keysym::Prior | Keysym::KP_Prior => vk::PRIOR,
        Keysym::Next | Keysym::KP_Next => vk::NEXT,
        Keysym::End | Keysym::KP_End => vk::END,
        Keysym::Home | Keysym::KP_Home => vk::HOME,
        Keysym::Left | Keysym::KP_Left => vk::LEFT,
        Keysym::Up | Keysym::KP_Up => vk::UP,
        Keysym::Right | Keysym::KP_Right => vk::RIGHT,
        Keysym::Down | Keysym::KP_Down => vk::DOWN,
        Keysym::Insert | Keysym::KP_Insert => vk::INSERT,
        Keysym::Delete | Keysym::KP_Delete => vk::DELETE,
        Keysym::Menu => vk::APPS,
        Keysym::KP_Add => vk::ADD,
        Keysym::KP_Subtract => vk::SUBTRACT,
        Keysym::plus | Keysym::equal => vk::OEM_PLUS,
        Keysym::minus | Keysym::underscore => vk::OEM_MINUS,
        Keysym::comma => vk::OEM_COMMA,
        Keysym::period => vk::OEM_PERIOD,
        _ => match k.raw() {
            c @ 0x30..=0x39 => c,
            c @ 0x41..=0x5A => c,
            c @ 0x61..=0x7A => c - 0x20,
            c @ 0xFFB0..=0xFFB9 => c - 0xFFB0 + 0x30, // teclado numérico
            c @ 0xFFBE..=0xFFD5 => c - 0xFFBE + vk::F1,
            _ => 0,
        },
    }
}

const URI: &str = "text/uri-list";
const TEXTO: &str = "text/plain;charset=utf-8";
const RECORTE: &str = "application/x-kde-cutselection";

fn tipos(c: &Conteudo) -> Vec<&'static str> {
    let mut v = Vec::new();
    if !c.arquivos.is_empty() {
        v.push(URI);
        if c.recortar {
            v.push(RECORTE);
        }
    }
    if c.png.is_some() {
        v.push("image/png");
    }
    if c.texto.is_some() || !c.arquivos.is_empty() {
        v.extend([TEXTO, "text/plain", "UTF8_STRING"]);
    }
    v
}

fn bytes_de(c: &Conteudo, mime: &str) -> Vec<u8> {
    match mime {
        URI => c.arquivos.iter().map(|p| format!("{}\r\n", uri(p))).collect::<String>().into_bytes(),
        RECORTE => b"1".to_vec(),
        "image/png" => c.png.clone().unwrap_or_default(),
        _ => match &c.texto {
            Some(t) => t.clone().into_bytes(),
            None => c.arquivos.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n").into_bytes(),
        },
    }
}

/// Caminho → `file://` com os bytes especiais em %XX.
pub fn uri(p: &std::path::Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            s.push(b as char);
        } else {
            s += &format!("%{b:02X}");
        }
    }
    s
}

/// `file://…` → caminho (`None` para outros endereços).
pub fn caminho_de(u: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let r = u.trim().strip_prefix("file://")?;
    let r = &r[r.find('/')?..]; // file://maquina/caminho
    let b = r.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    Some(std::ffi::OsString::from_vec(out).into())
}

type Canos = Vec<(String, ReadPipe)>;

/// Pede à origem cada formato que interessa.
fn canos(mimes: &[String], receber: impl Fn(String) -> Option<ReadPipe>) -> Canos {
    let tem = |m: &str| mimes.iter().any(|x| x == m);
    let texto = [TEXTO, "UTF8_STRING", "text/plain"].into_iter().find(|m| tem(m));
    [Some(URI).filter(|m| tem(m)), Some(RECORTE).filter(|m| tem(m)), Some("image/png").filter(|m| tem(m)), texto].into_iter().flatten().filter_map(|m| Some((m.to_string(), receber(m.to_string())?))).collect()
}

/// Lê numa thread: a origem pode demorar, e pode ser esta mesma janela.
fn ler_canos(canos: Canos, pronto: impl FnOnce(Conteudo) + Send + 'static) {
    let _ = std::thread::Builder::new().name("colar".into()).spawn(move || {
        let mut c = Conteudo::default();
        for (m, cano) in canos {
            let mut b = Vec::new();
            // 64 MB: uma origem maluca não enche a memória
            let _ = std::fs::File::from(std::os::fd::OwnedFd::from(cano)).take(64 << 20).read_to_end(&mut b);
            match m.as_str() {
                URI => c.arquivos = String::from_utf8_lossy(&b).lines().filter(|l| !l.starts_with('#')).filter_map(caminho_de).collect(),
                RECORTE => c.recortar = b.first() == Some(&b'1'),
                "image/png" => c.png = Some(b).filter(|b| !b.is_empty()),
                _ => c.texto = Some(String::from_utf8_lossy(&b).replace("\r\n", "\n")).filter(|t| !t.is_empty()),
            }
        }
        pronto(c);
    });
}

// ---------- Wayland ----------

impl CompositorHandler for Host {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, f: i32) {
        let Some(id) = self.da_surface(s) else { return };
        let Some(p) = self.pos(id) else { return };
        if self.itens[p].fracao.is_none() {
            self.itens[p].inteira = f.max(1);
            self.escala(id, f.max(1) as f32);
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, _: u32) {
        if let Some(i) = self.itens.iter_mut().find(|i| i.surf.wl() == s) {
            i.quadro = None;
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &wl_surface::WlSurface, o: &wl_output::WlOutput) {
        let tela = self.tela(Some(o));
        if let Some(i) = self.itens.iter_mut().find(|i| i.surf.wl() == s) {
            i.saida = Some(o.clone());
            i.cx.tela = tela;
            self.plasma.mudou = true; // quem mede tela cheia confere no monitor certo
        }
    }
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for Host {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, o: wl_output::WlOutput) {
        let tela = self.tela(Some(&o));
        self.itens.iter_mut().filter(|i| i.saida.as_ref() == Some(&o)).for_each(|i| i.cx.tela = tela);
    }
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl WindowHandler for Host {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, w: &Window) {
        if let Some(id) = self.da_surface(w.wl_surface()) {
            self.fechar(id);
        }
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, w: &Window, c: WindowConfigure, _: u32) {
        let Some(id) = self.da_surface(w.wl_surface()) else { return };
        let Some(p) = self.pos(id) else { return };
        let i = &mut self.itens[p];
        let solta = !c.is_maximized() && !c.is_fullscreen() && !c.is_tiled();
        let maxi = c.is_maximized() || c.is_fullscreen();
        let mudou = i.cx.maximizada != maxi || i.cx.ativa != c.is_activated();
        i.cx.maximizada = maxi;
        i.cx.ativa = c.is_activated();
        // compositor sem barra de título própria: a janela pelo menos se move e redimensiona
        if c.decoration_mode == DecorationMode::Client && !i.sem_borda {
            i.sem_borda = true;
        }
        let nw = c.new_size.0.map_or(i.livre.0, |v| v.get());
        let nh = c.new_size.1.map_or(i.livre.1, |v| v.get());
        if solta {
            i.livre = (nw, nh);
        }
        i.pronta = true;
        i.suja |= mudou;
        self.redimensiona(id, nw, nh);
    }
}

impl LayerShellHandler for Host {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, l: &LayerSurface) {
        if let Some(id) = self.da_surface(l.wl_surface()) {
            self.fechar(id);
        }
    }
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, l: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        let Some(id) = self.da_surface(l.wl_surface()) else { return };
        let Some(p) = self.pos(id) else { return };
        let i = &mut self.itens[p];
        i.pronta = true;
        // 0 = "você escolhe"
        let w = if c.new_size.0 > 0 { c.new_size.0 } else { i.lw };
        let h = if c.new_size.1 > 0 { c.new_size.1 } else { i.lh };
        self.redimensiona(id, w, h);
    }
}

impl SeatHandler for Host {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, cap: Capability) {
        if self.dispositivo.is_none() {
            self.dispositivo = self.dados.as_ref().map(|d| d.get_data_device(qh, &seat));
        }
        if cap == Capability::Pointer && self.ponteiro.is_none() {
            let surf = self.compositor.create_surface(qh);
            self.ponteiro = self.seat.get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), surf, ThemeSpec::default()).ok();
        }
        if cap == Capability::Keyboard && self.teclado.is_none() {
            let repete = Box::new(|h: &mut Host, _: &wl_keyboard::WlKeyboard, e: KeyEvent| h.tecla(&e, true));
            self.teclado = self.seat.get_keyboard_with_repeat(qh, &seat, None, self.laco.clone(), repete).ok();
        }
        self.assento = Some(seat);
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, cap: Capability) {
        match cap {
            Capability::Pointer => self.ponteiro = None,
            Capability::Keyboard => {
                if let Some(t) = self.teclado.take() {
                    t.release();
                }
            }
            _ => {}
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for Host {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, s: &wl_surface::WlSurface, serial: u32, _: &[u32], _: &[Keysym]) {
        self.serial = serial;
        self.com_foco = self.da_surface(s);
        if let Some(id) = self.com_foco {
            self.manda(id, Evento::Foco(true));
        }
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {
        self.mods = Mods::default();
        if let Some(id) = self.com_foco.take() {
            self.manda(id, Evento::Foco(false));
        }
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, serial: u32, e: KeyEvent) {
        self.serial = serial;
        self.tecla(&e, false);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, e: KeyEvent) {
        if let Some(id) = self.com_foco {
            self.manda(id, Evento::TeclaSolta { vk: vk_de(e.keysym) });
        }
    }
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, m: Modifiers, _: u32) {
        self.mods = Mods { ctrl: m.ctrl, shift: m.shift, alt: m.alt, logo: m.logo };
    }
}

/// Borda de redimensionar sob o ponto (6 px lógicos), nas janelas sem barra do sistema.
fn borda_em(x: f32, y: f32, w: f32, h: f32, s: f32) -> Option<Borda> {
    let (b, q) = (6.0 * s, 14.0 * s);
    let (e, d, t, f) = (x < b, x >= w - b, y < b, y >= h - b);
    if !(e || d || t || f) {
        return None;
    }
    // perto do canto vale o canto
    let (e, d, t, f) = (x < q && (e || t || f), x >= w - q && (d || t || f), y < q && (t || e || d), y >= h - q && (f || e || d));
    Some(match (e, d, t, f) {
        (true, _, true, _) => Borda::TopLeft,
        (_, true, true, _) => Borda::TopRight,
        (true, _, _, true) => Borda::BottomLeft,
        (_, true, _, true) => Borda::BottomRight,
        (true, ..) => Borda::Left,
        (_, true, ..) => Borda::Right,
        (_, _, true, _) => Borda::Top,
        _ => Borda::Bottom,
    })
}

impl PointerHandler for Host {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, eventos: &[PointerEvent]) {
        for e in eventos {
            let Some(id) = self.da_surface(&e.surface) else { continue };
            let Some(p) = self.pos(id) else { continue };
            let i = &mut self.itens[p];
            let s = i.cx.s;
            let (x, y) = (e.position.0 as f32 * s, e.position.1 as f32 * s);
            match e.kind {
                PointerEventKind::Enter { serial } => {
                    self.serial = serial;
                    self.sob_mouse = Some(id);
                    self.cursor = Cursor::Default;
                    if let Some(p) = &self.ponteiro {
                        let _ = p.set_cursor(&self.conn, Cursor::Default);
                    }
                    self.manda(id, Evento::Mover { x, y });
                }
                PointerEventKind::Leave { .. } => {
                    i.borda = None;
                    self.sob_mouse = None;
                    self.manda(id, Evento::Sair);
                }
                PointerEventKind::Motion { .. } => {
                    let b = if i.sem_borda && !i.cx.maximizada { borda_em(x, y, i.cx.w, i.cx.h, s) } else { None };
                    if b != i.borda {
                        i.borda = b;
                        self.poe_cursor(match b {
                            None => Cursor::Default,
                            Some(Borda::Left | Borda::Right) => Cursor::EwResize,
                            Some(Borda::Top | Borda::Bottom) => Cursor::NsResize,
                            Some(Borda::TopLeft | Borda::BottomRight) => Cursor::NwseResize,
                            _ => Cursor::NeswResize,
                        });
                    }
                    self.manda(id, Evento::Mover { x, y });
                }
                PointerEventKind::Press { button, serial, .. } => {
                    self.serial = serial;
                    let Some(botao) = botao_de(button) else { continue };
                    if let (Some(b), Botao::Esq, Surf::Janela(w), Some(seat)) = (i.borda, botao, &i.surf, &self.assento) {
                        w.resize(seat, serial, b);
                        continue;
                    }
                    let agora = Instant::now();
                    let cliques = match i.clique {
                        Some((t, cx, cy, b, n)) if b == botao && agora - t < Duration::from_millis(400) && (cx - x).hypot(cy - y) < 5.0 * s => n % 3 + 1,
                        _ => 1,
                    };
                    i.clique = Some((agora, x, y, botao, cliques));
                    self.manda(id, Evento::Apertar { x, y, botao, cliques });
                }
                PointerEventKind::Release { button, .. } => {
                    if let Some(botao) = botao_de(button) {
                        self.manda(id, Evento::Soltar { x, y, botao });
                    }
                }
                PointerEventKind::Axis { horizontal, vertical, .. } => {
                    let dentes = |a: smithay_client_toolkit::seat::pointer::AxisScroll| if a.discrete != 0 { a.discrete as f32 } else { a.absolute as f32 / 15.0 };
                    let (dx, dy) = (dentes(horizontal), -dentes(vertical));
                    if dx != 0.0 || dy != 0.0 {
                        self.manda(id, Evento::Roda { x, y, dx, dy });
                    }
                }
            }
        }
    }
}

fn botao_de(b: u32) -> Option<Botao> {
    Some(match b {
        0x110 => Botao::Esq,
        0x111 => Botao::Dir,
        0x112 => Botao::Meio,
        0x113 | 0x116 => Botao::Voltar,
        0x114 | 0x115 => Botao::Avancar,
        _ => return None,
    })
}

impl DataDeviceHandler for Host {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice, x: f64, y: f64, s: &wl_surface::WlSurface) {
        let Some(id) = self.da_surface(s) else { return };
        if let Some(o) = self.dispositivo.as_ref().and_then(|d| d.data().drag_offer()) {
            let mime = o.with_mime_types(|m| [URI, TEXTO, "text/plain"].into_iter().find(|t| m.iter().any(|x| x == t)));
            o.accept_mime_type(o.serial, mime.map(String::from));
            // soltar na dock abre ou copia: aceitar "mover" faria a origem apagar o dela
            let camada = self.pos(id).is_some_and(|p| matches!(self.itens[p].surf, Surf::Camada(_)));
            let (pode, prefere) = if camada { (DndAction::Copy, DndAction::Copy) } else { (DndAction::Copy | DndAction::Move, DndAction::Move) };
            o.set_actions(pode, prefere);
        }
        self.arrasto_em(id, x, y);
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {
        if let Some((id, ..)) = self.sobre.take() {
            self.manda(id, Evento::ArrastoSaiu);
        }
    }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice, x: f64, y: f64) {
        if let Some((id, ..)) = self.sobre {
            self.arrasto_em(id, x, y);
        }
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_device::WlDataDevice) {
        let (Some((id, x, y)), Some(o)) = (self.sobre.take(), self.dispositivo.as_ref().and_then(|d| d.data().drag_offer())) else { return };
        let canos = canos(&o.with_mime_types(|m| m.to_vec()), |m| o.receive(m).ok());
        let _ = self.conn.flush();
        let conn = self.conn.clone();
        let porta = self.porta;
        ler_canos(canos, move |dados| {
            o.finish();
            o.destroy();
            let _ = conn.flush();
            pedir(porta, Pedido::Evento(id, Evento::Largou { x, y, dados }));
        });
    }
}

impl Host {
    fn arrasto_em(&mut self, id: u64, x: f64, y: f64) {
        let Some(p) = self.pos(id) else { return };
        let s = self.itens[p].cx.s;
        let (x, y) = (x as f32 * s, y as f32 * s);
        self.sobre = Some((id, x, y));
        self.manda(id, Evento::ArrastoSobre { x, y });
    }
}

impl DataOfferHandler for Host {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}

impl DataSourceHandler for Host {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_source::WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, src: &wl_data_source::WlDataSource, mime: String, fd: WritePipe) {
        let b = match (&self.copia, &self.arrasto) {
            (Some((s, c)), _) if s.inner() == src => bytes_de(c, &mime),
            (_, Some((s, a, ..))) if s.inner() == src => bytes_de(&Conteudo { arquivos: a.clone(), ..Default::default() }, &mime),
            _ => return,
        };
        // numa thread: quem lê pode ser lento, ou ser esta mesma janela
        let _ = std::thread::Builder::new().name("copiar".into()).spawn(move || {
            let _ = std::fs::File::from(std::os::fd::OwnedFd::from(fd)).write_all(&b);
        });
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, src: &wl_data_source::WlDataSource) {
        if self.copia.as_ref().is_some_and(|c| c.0.inner() == src) {
            self.copia = None;
        }
        self.fim_arrasto(src, false);
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_source::WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, src: &wl_data_source::WlDataSource) {
        self.fim_arrasto(src, true);
    }
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_data_source::WlDataSource, a: DndAction) {
        if let Some(x) = &mut self.arrasto {
            x.3 = a.contains(DndAction::Move);
        }
    }
}

impl Host {
    fn fim_arrasto(&mut self, src: &wl_data_source::WlDataSource, ok: bool) {
        if self.arrasto.as_ref().is_some_and(|a| a.0.inner() == src) {
            if let Some((_, _, id, moveu)) = self.arrasto.take() {
                self.manda(id, Evento::ArrastoFim(ok && moveu));
            }
        }
    }
}

impl ShmHandler for Host {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Host {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(Host);
delegate_output!(Host);
delegate_shm!(Host);
delegate_seat!(Host);
delegate_pointer!(Host);
delegate_keyboard!(Host);
delegate_layer!(Host);
delegate_xdg_shell!(Host);
delegate_xdg_window!(Host);
delegate_data_device!(Host);
delegate_registry!(Host);

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn uri_vai_e_volta_com_acento_espaco_e_percento() {
        for p in ["/home/x/Área de Trabalho/100% ok#1.txt", "/a/b?c", "/ç"] {
            let u = uri(std::path::Path::new(p));
            assert!(u.is_ascii() && !u.contains(' '));
            assert_eq!(caminho_de(&u), Some(PathBuf::from(p)));
        }
        assert_eq!(caminho_de("https://x.com/a"), None);
        assert_eq!(caminho_de("file:///tmp/a%zz"), Some(PathBuf::from("/tmp/a%zz")));
    }

    #[test]
    fn letras_como_no_windows() {
        let ctrl = Mods { ctrl: true, ..Default::default() };
        assert_eq!(letras(0x41, Some("\u{1}"), ctrl), ['\u{1}']);
        assert_eq!(letras(0x41, Some("a"), Mods::default()), ['a']);
        assert_eq!(letras(0, Some("ã"), Mods::default()), ['ã']);
        assert_eq!(letras(vk::BACK, Some("\u{8}"), ctrl), ['\u{7f}']);
        assert!(letras(vk::DELETE, Some("\u{7f}"), Mods::default()).is_empty());
        assert_eq!(vk_de(Keysym::from_char('q')), 0x51);
        assert_eq!(vk_de(Keysym::F5), 0x74);
    }

    #[test]
    fn faixas_do_desfoque_ficam_dentro_e_fecham_a_altura() {
        let v = faixas(Rect::new(10.0, 20.0, 200.0, 50.0), 20.0, 1.25);
        assert_eq!(v.iter().map(|f| f.3).sum::<i32>(), 40);
        assert!(v.iter().all(|f| f.0 >= 8 && f.0 + f.2 <= 168 && f.1 >= 16 && f.1 + f.3 <= 56));
        // a primeira linha é mais curta que o meio
        assert!(v[1].2 < v[0].2);
    }

    #[test]
    fn bordas_e_cantos() {
        assert_eq!(borda_em(50.0, 50.0, 100.0, 100.0, 1.0), None);
        assert_eq!(borda_em(2.0, 50.0, 100.0, 100.0, 1.0), Some(Borda::Left));
        assert_eq!(borda_em(2.0, 10.0, 100.0, 100.0, 1.0), Some(Borda::TopLeft));
        assert_eq!(borda_em(99.0, 99.0, 100.0, 100.0, 1.0), Some(Borda::BottomRight));
    }
}
