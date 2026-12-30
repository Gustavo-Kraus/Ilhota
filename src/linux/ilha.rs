//! A ilha no Linux: o mesmo app do Windows (`win_app.rs`) dentro de uma superfície do nosso
//! kit de janelas, numa thread só dela. Os eventos viram as mensagens que ele já conhece, e o
//! desenho sai no máximo uma vez por atualização do monitor.

use super::janelas::{self, Anchor, Botao, Conteudo, Cx, Evento, Janela, KeyboardInteractivity, Layer, Opcoes, Tipo};
use super::plasma::{Aberta, Acao};
use super::w32::*;
use super::{atalhos, inotify, quadros};
use crate::render::{Rect, Renderer};
use crate::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CHAVE: &str = "ilha";
/// A captura foi cancelada.
pub const WM_SEM_CAPTURA: u32 = WM_APP + 95;
/// wp = 1: lp é a cor 0xRRGGBB; 0: desistiu.
pub const WM_COR: u32 = WM_APP + 96;
/// Win+1…9 da dock: 200 + n.
const HOTKEY_DOCK: i32 = 200;
const HOTKEY_WIN_E: i32 = 210;

const T_RELOGIO: u32 = 1;
const T_QUADRO: u32 = 2;
/// Só o equalizador ou o rostinho se mexendo: 30 quadros bastam e gastam metade.
const VIVO: Duration = Duration::from_millis(33);
const LONGE: (i32, i32) = (-100_000, -100_000);

thread_local! {
    static SUJA: Cell<bool> = const { Cell::new(true) };
    static SAIR: Cell<bool> = const { Cell::new(false) };
    static TECLADO: Cell<bool> = const { Cell::new(false) };
    static ESCALA: Cell<f32> = const { Cell::new(1.0) };
    static TELA: Cell<Rect> = const { Cell::new(Rect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }) };
    static ORIGEM: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
    static JANELAS: RefCell<Arc<Vec<Aberta>>> = RefCell::new(Arc::new(Vec::new()));
    static AGIR: RefCell<Vec<(u32, Acao)>> = const { RefCell::new(Vec::new()) };
    static COPIAR: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

// ---------- o que o app pergunta e pede ----------

pub fn pintar() {
    SUJA.set(true);
}
pub fn sair() {
    SAIR.set(true);
}
/// Campo de texto aberto: a ilha pega o teclado; fechado, devolve.
pub fn teclado(on: bool) {
    TECLADO.set(on);
}
pub fn escala() -> f32 {
    ESCALA.get()
}
/// O monitor da ilha em pixels, com a origem nele mesmo.
pub fn tela() -> RECT {
    let (t, s) = (TELA.get(), ESCALA.get());
    RECT { left: 0, top: 0, right: (t.w * s).round() as i32, bottom: (t.h * s).round() as i32 }
}
pub fn ponteiro() -> POINT {
    let ((x, y), (ox, oy)) = (ENTRADA.lock().unwrap().ponteiro, ORIGEM.get());
    POINT { x: x + ox, y: y + oy }
}
/// Vai para a área de transferência assim que o evento terminar.
pub fn copiar_arquivos(a: Vec<PathBuf>) -> bool {
    COPIAR.set(a);
    true
}

pub fn janela(id: u32) -> Option<Aberta> {
    JANELAS.with_borrow(|j| j.iter().find(|j| j.id == id).cloned())
}
pub fn ativa() -> Option<Aberta> {
    JANELAS.with_borrow(|j| j.iter().find(|j| j.ativa()).cloned())
}
/// Traz para a frente a primeira janela que serve.
pub fn ativar(f: impl Fn(&Aberta) -> bool) -> bool {
    let id = JANELAS.with_borrow(|j| j.iter().find(|j| f(j)).map(|j| j.id));
    if let Some(id) = id {
        AGIR.with_borrow_mut(|a| a.push((id, Acao::Ativar)));
    }
    id.is_some()
}
pub fn abertas() -> Arc<Vec<Aberta>> {
    JANELAS.with_borrow(Arc::clone)
}

/// A janela que manda no monitor da ilha: a ativa, se está nele; senão a que está em tela cheia lá.
fn manda(l: &[Aberta], t: Rect) -> Option<&Aberta> {
    let aqui = |j: &&Aberta| {
        let (x, y) = ((j.geo.0 + j.geo.2 / 2) as f32, (j.geo.1 + j.geo.3 / 2) as f32);
        !j.minimizada() && x >= t.x && x < t.x + t.w && y >= t.y && y < t.y + t.h
    };
    l.iter().filter(aqui).find(|j| j.ativa()).or_else(|| l.iter().filter(aqui).find(|j| j.tela_cheia()))
}

pub fn deciding() -> HWND {
    HWND(JANELAS.with_borrow(|l| manda(l, TELA.get()).map_or(0, |j| j.id as usize)) as _)
}

pub fn is_fullscreen(_: HWND, _: HWND) -> bool {
    // a tela do recorte também cobre tudo, mas não é jogo
    JANELAS.with_borrow(|l| manda(l, TELA.get()).is_some_and(|j| j.tela_cheia() && !j.app_id.contains("spectacle")))
}

pub fn nome_atalho(id: i32) -> &'static str {
    const DOCK: [&str; 9] = ["App 1 da dock", "App 2 da dock", "App 3 da dock", "App 4 da dock", "App 5 da dock", "App 6 da dock", "App 7 da dock", "App 8 da dock", "App 9 da dock"];
    match id {
        HOTKEY_EXPLORER => "Explorador de arquivos",
        HOTKEY_LAUNCHER => "Lançador",
        HOTKEY_OCR => "Copiar texto da tela",
        HOTKEY_COLOR => "Conta-gotas",
        HOTKEY_AUDIO => "Trocar a saída de som",
        HOTKEY_WIN_E => "Explorador de arquivos (Win+E)",
        n => DOCK.get((n - HOTKEY_DOCK - 1) as usize).copied().unwrap_or("Ilhota"),
    }
}

/// Teclas que no Windows passam pelo gancho. As de volume ficam com o Plasma: ele muda o som
/// e a ilha mostra o aviso dela.
pub fn teclas(_volume: bool, dock: bool, explorador: bool) {
    thread_local!(static ANTES: Cell<(bool, bool)> = const { Cell::new((false, false)) });
    let antes = ANTES.replace((dock, explorador));
    if antes.0 != dock {
        for n in 1..=9 {
            atalhos::soltar(HOTKEY_DOCK + n);
            if dock {
                atalhos::registrar(HOTKEY_DOCK + n, nome_atalho(HOTKEY_DOCK + n), 8, 0x30 + n as u16);
            }
        }
    }
    if antes.1 != explorador {
        atalhos::soltar(HOTKEY_WIN_E);
        if explorador {
            atalhos::registrar(HOTKEY_WIN_E, nome_atalho(HOTKEY_WIN_E), 8, b'E' as u16);
        }
    }
}

// ---------- a janela ----------

#[derive(Default)]
struct Ilha {
    tam: (u32, u32),
    margem: (i32, i32),
    entrada: Vec<Rect>,
    teclado: bool,
    /// O que está na frente, para só avisar o app quando muda.
    frente: (u32, bool),
    arrastando: bool,
    sobre: bool,
    quadro: Option<Instant>,
    vivo: bool,
}

fn msg(m: u32, wp: usize, lp: isize) {
    // SAFETY: a mesma função de janela do Windows, chamada só desta thread e com valores nossos
    unsafe {
        janela::wndproc(HWND(1 as _), m, WPARAM(wp), LPARAM(lp));
    }
}

fn xy(x: f32, y: f32) -> isize {
    ((x as i32 & 0xffff) | ((y as i32 & 0xffff) << 16)) as isize
}

impl Ilha {
    fn nova(cx: &mut Cx) -> Result<Ilha> {
        ESCALA.set(cx.s);
        TELA.set(cx.tela);
        cx.vigiar_abertas();
        let (cfg, err) = config::load();
        if let Some(e) = err {
            log(&format!("config: {e}"));
        }
        let r = Renderer::new(1, 1, cx.s, &cfg.font_family)?;
        let h = HWND(1 as _);
        let cfg_dock = cfg.clone();
        let app = inicio::novo_app(h, h, cfg, r)?;
        APP.with(|a| *a.borrow_mut() = Some(app));
        dock_win::configure(h, &cfg_dock);
        with_app(inicio::preparar);
        inicio::boas_vindas();
        tray::add(h);
        super::clip::ao_copiar(|_| platform::post(0, WM_CLIPBOARDUPDATE, 0, 0));
        let dir = config::dir();
        inotify::vigiar("config", &[&dir], libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO, || {
            platform::post(0, WM_CONFIG_CHANGED, 0, 0);
            true
        });
        // download que já estava rodando quando a ilha abriu
        platform::post(0, transfer::WM_TRANSFER, 0, 0);
        tarefas::monitor::restaurar();
        log("ilhota (linux) iniciou");
        let mut i = Ilha { margem: (i32::MIN, 0), ..Default::default() };
        i.acerta(cx);
        Ok(i)
    }

    /// Depois de cada evento: leva o estado do app para a superfície.
    fn acerta(&mut self, cx: &mut Cx) {
        if SAIR.get() {
            return cx.fechar();
        }
        for (id, a) in AGIR.take() {
            cx.agir(id, a);
        }
        let arq = COPIAR.take();
        if !arq.is_empty() {
            cx.copiar(Conteudo { arquivos: arq, ..Default::default() });
        }
        let s = cx.s;
        let Some((tam, pos, animando, arrasto)) = with_app(|a| {
            let pos = if a.game.is_some() { a.strip_origin() } else { (a.win_x, a.win_y) };
            ORIGEM.set(pos);
            ((a.r.width, a.r.height), pos, a.animating() || a.confete.is_some(), a.shelf_drag.take())
        }) else {
            return;
        };
        let tam = ((tam.0 as f32 / s).round() as u32, (tam.1 as f32 / s).round() as u32);
        if tam != self.tam {
            self.tam = tam;
            cx.tamanho(tam.0, tam.1);
        }
        let margem = ((pos.0 as f32 / s).round() as i32, (pos.1 as f32 / s).round() as i32);
        if margem != self.margem {
            self.margem = margem;
            cx.margem(margem.1, 0, 0, margem.0);
        }
        if TECLADO.get() != self.teclado {
            self.teclado = TECLADO.get();
            // exclusivo só para receber o foco; com ele, `Foco(true)` afrouxa (clicar fora tem que tirar)
            cx.teclado(if self.teclado { KeyboardInteractivity::Exclusive } else { KeyboardInteractivity::None });
        }
        if let Some(a) = arrasto {
            shelf::DRAGGING_OUT.store(true, Ordering::Relaxed);
            self.arrastando = true;
            cx.arrastar(a);
        }
        let ligado = quadros::ligado();
        if SUJA.take() || (ligado && animando) {
            cx.redesenhar();
        }
        // só coisa viva (equalizador, rostinho): um timer calmo no lugar do ritmo do monitor
        let vivo = ligado && !animando;
        if vivo != self.vivo {
            self.vivo = vivo;
            if vivo {
                cx.timer(T_QUADRO, VIVO.as_millis() as u32);
            } else {
                cx.parar_timer(T_QUADRO);
            }
        }
        match proximo() {
            Some(d) => cx.timer(T_RELOGIO, d.as_millis() as u32 + 1),
            None => cx.parar_timer(T_RELOGIO),
        }
    }

    /// A forma da ilha agora, em pixels da superfície.
    fn forma() -> Option<Rect> {
        with_app(|a| ui::island_shape(&a.cfg, a.r.scale, a.r.width as f32, a.open.value, a.mix.value.max(a.claude_mix.value), a.fit_w.value, a.osd.value, a.osd_kind == OsdKind::Notice, a.lyrics_mix.value, a.set_mix.value, a.size_mix.value).rect)
    }

    /// Só a ilha recebe o mouse; a sombra e a folga deixam o clique passar.
    fn area(r: Rect) -> Option<Rect> {
        with_app(|a| {
            if a.hidden || a.game.is_some() {
                return None;
            }
            let escondida = a.cfg.auto_hide && !a.hovering && a.open.value <= 0.001 && a.osd.value <= 0.001;
            // escondida: uma tirinha no topo chama de volta. Aberta: até a borda da tela, para
            // o mouse encostado no topo contar
            Some(if escondida { Rect::new(r.x, 0.0, r.w, 2.0 * a.r.scale) } else { Rect::new(r.x, 0.0, r.w, r.y + r.h) })
        })
        .flatten()
    }
}

impl Janela for Ilha {
    fn antes(&mut self, cx: &mut Cx) {
        if quadros::ligado() && self.quadro.is_none_or(|q| quadros::falta(q).is_zero()) {
            self.quadro = Some(Instant::now());
            with_app(|a| a.frame());
            SUJA.set(false); // este mesmo quadro já mostra
            self.acerta(cx);
        }
    }

    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx) {
        with_app(|a| {
            if a.hidden {
                return;
            }
            a.r.troca_tela(r);
            a.pinta_agora();
            a.r.troca_tela(r);
        });
        let Some(forma) = Self::forma() else { return };
        // fechada e parada, só um pedacinho da superfície tem desenho: a sombra vai até aqui
        cx.so_em = with_app(|a| (a.open.value <= 0.001 && a.osd.value <= 0.001 && a.game.is_none() && a.confete.is_none()).then(|| forma.inflate((a.cfg.shadow_size * 1.3 + 14.0) * cx.s))).flatten();
        let mut area: Vec<Rect> = Self::area(forma).into_iter().collect();
        if !area.is_empty() {
            // o painel do lançador também recebe o mouse
            area.extend(with_app(|a| a.launcher.as_ref()?.painel_lado().map(|lado| crate::launcher_painel::retangulo(forma, lado, a.r.scale))).flatten());
        }
        if area != self.entrada || self.quadro.is_none() {
            self.entrada = area.clone();
            self.quadro.get_or_insert_with(Instant::now);
            cx.entrada(area);
        }
        self.acerta(cx);
    }

    fn evento(&mut self, e: Evento, cx: &mut Cx) {
        {
            let mut g = ENTRADA.lock().unwrap();
            (g.shift, g.ctrl, g.alt) = (cx.mods.shift, cx.mods.ctrl, cx.mods.alt);
            match &e {
                Evento::Mover { x, y } | Evento::Soltar { x, y, .. } | Evento::Apertar { x, y, .. } | Evento::Roda { x, y, .. } => g.ponteiro = (*x as i32, *y as i32),
                Evento::Sair => g.ponteiro = LONGE,
                _ => {}
            }
            match &e {
                Evento::Apertar { botao: Botao::Esq, .. } => g.botao = true,
                Evento::Soltar { botao: Botao::Esq, .. } => g.botao = false,
                _ => {}
            }
        }
        match e {
            Evento::Aviso(..) => {
                for (m, wp, lp) in platform::take_messages() {
                    match m {
                        WM_SEM_CAPTURA => drop(with_app(|a| (a.capture_pending, a.ocr_pending) = (None, false))),
                        WM_COR => drop(with_app(|a| a.cor_escolhida((wp == 1).then_some(((lp >> 16) as u8, (lp >> 8) as u8, lp as u8))))),
                        WM_HOTKEY if wp as i32 > HOTKEY_DOCK && wp as i32 <= HOTKEY_DOCK + 9 => msg(dock_win::WM_DOCK, wp - 100, 0),
                        WM_HOTKEY if wp as i32 == HOTKEY_WIN_E => msg(WM_WIN_E, 0, 0),
                        _ => msg(m, wp, lp),
                    }
                }
            }
            Evento::Timer(T_RELOGIO) => vencidos().into_iter().for_each(|id| msg(WM_TIMER, id, 0)),
            Evento::Timer(_) => pintar(),
            Evento::Mover { x, y } => msg(WM_MOUSEMOVE, 0, xy(x, y)),
            Evento::Sair => msg(WM_MOUSELEAVE, 0, 0),
            Evento::Apertar { x, y, botao: Botao::Esq, .. } => msg(WM_LBUTTONDOWN, 0, xy(x, y)),
            Evento::Soltar { x, y, botao: Botao::Esq } => msg(WM_LBUTTONUP, 0, xy(x, y)),
            Evento::Soltar { x, y, botao: Botao::Dir } => msg(WM_RBUTTONUP, 0, xy(x, y)),
            Evento::Roda { dy, .. } => {
                // touchpad manda frações: soma até dar um dente
                thread_local!(static RESTO: Cell<f32> = const { Cell::new(0.0) });
                let t = RESTO.get() + dy;
                let n = t.trunc();
                RESTO.set(t - n);
                if n != 0.0 {
                    msg(WM_MOUSEWHEEL, ((n * 120.0) as i16 as u16 as usize) << 16, 0);
                }
            }
            Evento::Tecla { vk, .. } if vk != 0 => msg(WM_KEYDOWN, vk as usize, 0),
            Evento::Letra(c) => c.encode_utf16(&mut [0; 2]).iter().for_each(|u| msg(WM_CHAR, *u as usize, 0)),
            Evento::Foco(true) if self.teclado => cx.teclado(KeyboardInteractivity::OnDemand),
            Evento::Foco(false) => msg(WM_KILLFOCUS, 0, 0),
            Evento::Tamanho => {
                ESCALA.set(cx.s);
                TELA.set(cx.tela);
                if with_app(|a| a.r.scale != cx.s).unwrap_or(false) {
                    msg(WM_DPICHANGED, 0, 0);
                }
            }
            Evento::Abertas(l) => {
                if TELA.get() != cx.tela {
                    TELA.set(cx.tela);
                    msg(WM_DISPLAYCHANGE, 0, 0);
                }
                JANELAS.set(l.unwrap_or_default());
                let f = (deciding().0 as usize as u32, is_fullscreen(HWND::default(), HWND::default()));
                if f != self.frente {
                    self.frente = f;
                    msg(WM_FOREGROUND, 0, 0);
                }
            }
            Evento::ArrastoSobre { .. } if !self.sobre && !self.arrastando && shelf::ENABLED.load(Ordering::Relaxed) => {
                self.sobre = true;
                msg(shelf::WM_SHELF, 1, 0);
            }
            Evento::ArrastoSaiu if self.sobre => {
                self.sobre = false;
                msg(shelf::WM_SHELF, 0, 0);
            }
            Evento::Largou { dados, .. } if self.sobre => {
                self.sobre = false;
                shelf::soltos(dados.arquivos);
            }
            Evento::ArrastoFim(_) if self.arrastando => {
                self.arrastando = false;
                shelf::DRAGGING_OUT.store(false, Ordering::Relaxed);
                with_app(|a| a.after_shelf_drag());
            }
            _ => {}
        }
        self.acerta(cx);
    }

    fn fechando(&mut self, _: &mut Cx) -> bool {
        msg(WM_DESTROY, 0, 0);
        atalhos::soltar_todos();
        APP.with(|a| a.borrow_mut().take());
        true
    }
}

/// Abre a ilha e fica até ela fechar.
pub fn rodar() {
    platform::set_waker(|| janelas::avisar(CHAVE, 0, 0, 0));
    let o = Opcoes {
        chave: CHAVE.into(),
        titulo: "Ilhota".into(),
        largura: 1,
        altura: 1,
        min: (1, 1),
        tipo: Tipo::Camada { camada: Layer::Top, ancora: Anchor::TOP | Anchor::LEFT, reserva: -1, margem: (0, 0, 0, 0), teclado: KeyboardInteractivity::None },
        fonte: String::new(),
    };
    janelas::abrir(o, |cx| match Ilha::nova(cx) {
        Ok(i) => Box::new(i),
        Err(e) => {
            log(&format!("ilha: {e}"));
            std::process::exit(1);
        }
    });
    janelas::esperar_ilha();
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn tela_cheia_so_conta_no_monitor_da_ilha() {
        let j = |id, x, estado| {
            let mut a = Aberta::default().com_estado(estado);
            (a.id, a.geo) = (id, (x, 0, 1000, 800));
            a
        };
        let t = Rect::new(0.0, 0.0, 1000.0, 800.0);
        // vídeo em tela cheia aqui (8), janela ativa (1) no outro monitor: quem manda é o vídeo
        let l = [j(1, 0, 8), j(2, 1000, 1)];
        assert_eq!(manda(&l, t).unwrap().id, 1);
        // a ativa daqui manda mais que a tela cheia de trás
        let l = [j(1, 0, 8), j(2, 0, 1)];
        assert_eq!(manda(&l, t).unwrap().id, 2);
        // minimizada não conta
        assert!(manda(&[j(1, 0, 8 | 2)], t).is_none());
    }
}
