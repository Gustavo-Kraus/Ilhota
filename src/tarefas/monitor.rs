//! Monitor na área de trabalho: janelinha em camadas, sempre no topo e arrastável,
//! com CPU, memória, GPU e rede. Vive na thread da interface (continua com o
//! gerenciador fechado) e tem a própria thread de amostra, encerrada junto com ela.

use super::ajustes::{self, Ajustes};
use super::base::*;
use crate::render::{Align, Color, Rect, Renderer};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_LEITURA: u32 = WM_APP + 1;
/// Tamanho lógico.
pub const LARGURA: f32 = 264.0;
pub const ALTURA: f32 = 232.0;

/// Uma leitura da thread de amostra.
#[derive(Clone, Copy, Default)]
struct Amostra {
    cpu: f32,
    mem_usada: f32,
    mem_total: f32,
    gpu: Option<f32>,
    baixar: f64,
    enviar: f64,
}

/// O que o desenho mostra: valores atuais e o histórico curto (CPU, memória e GPU em 0..1, rede em bytes/s).
#[derive(Default)]
pub struct Leitura {
    pub cpu: f32,
    pub mem: f32,
    pub gpu: Option<f32>,
    pub baixar: f64,
    pub enviar: f64,
    pub hist: [VecDeque<f32>; 4],
}

impl Leitura {
    fn guardar(&mut self, a: Amostra) {
        self.cpu = a.cpu;
        self.mem = if a.mem_total > 0.0 { a.mem_usada / a.mem_total } else { 0.0 };
        self.gpu = a.gpu;
        (self.baixar, self.enviar) = (a.baixar, a.enviar);
        for (h, v) in self.hist.iter_mut().zip([self.cpu, self.mem, self.gpu.unwrap_or(0.0), (a.baixar + a.enviar) as f32]) {
            h.push_back(v);
            while h.len() > PONTOS {
                h.pop_front();
            }
        }
    }
}

/// Desenha o monitor em `area` (`LARGURA` x `ALTURA` lógicos).
pub fn desenhar(ui: &mut Ui, area: Rect, l: &Leitura) {
    ui.moldura(area, 10.0, cor::FUNDO, cor::BORDA);
    let (m, vao) = (ui.px(8.0), ui.px(6.0));
    let lh = (area.h - 2.0 * m - 3.0 * vao) / 4.0;
    let pico = l.hist[3].iter().copied().fold(102_400.0f32, f32::max);
    let linhas: [(&str, Color, f32); 4] = [("CPU", cor::CPU, 1.0), ("Memória", cor::MEM, 1.0), ("GPU", cor::GPU, 1.0), ("Rede", cor::REDE, pico)];
    for (i, (nome, c, max)) in linhas.into_iter().enumerate() {
        let rc = Rect::new(area.x + m, (area.y + m + i as f32 * (lh + vao)).round(), area.w - 2.0 * m, lh.floor());
        ui.cartao(rc);
        ui.texto(nome, Rect::new(rc.x + ui.px(10.0), rc.y, ui.px(60.0), rc.h), 12.0, cor::TEXTO2, Align::Left);
        let gr = Rect::new(rc.x + ui.px(68.0), rc.y + ui.px(9.0), ui.px(84.0), rc.h - ui.px(18.0));
        ui.grafico(gr, &Grafico { dados: &l.hist[i], tracejado: None, max, cor: c, grade: false });
        let vr = Rect::new(gr.x + gr.w + ui.px(6.0), rc.y, rc.x + rc.w - gr.x - gr.w - ui.px(16.0), rc.h);
        if i == 3 {
            let meia = (rc.h / 2.0).floor();
            ui.texto(&format!("↓ {}", taxa(l.baixar)), Rect::new(vr.x, vr.y + ui.px(3.0), vr.w, meia - ui.px(3.0)), 11.5, cor::TEXTO, Align::Right);
            ui.texto(&format!("↑ {}", taxa(l.enviar)), Rect::new(vr.x, vr.y + meia, vr.w, meia - ui.px(3.0)), 11.5, cor::TEXTO, Align::Right);
        } else {
            let v = [Some(l.cpu), Some(l.mem), l.gpu][i];
            let t = v.map_or("—".to_string(), |v| format!("{:.0}%", v * 100.0));
            ui.forte(&t, vr, 16.0, cor::TEXTO, Align::Right);
        }
    }
}

struct Monitor {
    hwnd: HWND,
    ui: Ui,
    leitura: Leitura,
    saida: Arc<Mutex<Option<Amostra>>>,
    opacidade: u8,
    travado: bool,
    /// Soltar encerra a thread de amostra.
    _parar: Sender<()>,
}

impl Monitor {
    fn pintar(&mut self) {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(self.hwnd, &mut rc) }.is_err() {
            return;
        }
        let area = Rect::new(0.0, 0.0, self.ui.r.width as f32, self.ui.r.height as f32);
        self.ui.r.begin();
        desenhar(&mut self.ui, area, &self.leitura);
        self.ui.hits.clear();
        let alfa = (self.opacidade as u32 * 255 / 100) as u8;
        let _ = self.ui.r.present_alpha(self.hwnd, rc.left, rc.top, alfa);
    }
}

thread_local! {
    static MONITOR: RefCell<Option<Rc<RefCell<Monitor>>>> = const { RefCell::new(None) };
}

fn com<R>(f: impl FnOnce(&mut Monitor) -> R) -> Option<R> {
    let rc = MONITOR.with(|m| m.try_borrow().ok().and_then(|m| m.clone()))?;
    let mut g = rc.try_borrow_mut().ok()?;
    Some(f(&mut g))
}

/// Ao abrir a Ilhota: liga o monitor se estava ligado.
pub fn restaurar() {
    aplicar(&ajustes::ler(&ajustes::pasta()));
}

/// Ao sair: fecha a janela antes do fim do processo (deixada aberta, a saída quebra).
pub fn fechar() {
    if let Some(h) = com(|m| m.hwnd) {
        unsafe {
            let _ = DestroyWindow(h);
        }
    }
}

/// Liga, desliga ou atualiza o monitor conforme as opções. Chamar na thread da interface.
pub fn aplicar(a: &Ajustes) {
    let aberto = com(|m| {
        (m.opacidade, m.travado) = (a.monitor_opacidade, a.monitor_travado);
        m.pintar();
        m.hwnd
    });
    match (a.monitor, aberto) {
        (true, None) => {
            if let Err(e) = criar(a) {
                crate::log(&format!("tarefas: o monitor não abriu: {e:?}"));
            }
        }
        (false, Some(h)) => unsafe {
            let _ = DestroyWindow(h);
        },
        _ => {}
    }
}

/// Canto superior esquerdo dentro da área útil do monitor mais próximo.
fn dentro_da_tela(x: i32, y: i32, w: i32, h: i32) -> (i32, i32) {
    let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let _ = GetMonitorInfoW(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), &mut mi);
    }
    let r = mi.rcWork;
    (x.min(r.right - w).max(r.left), y.min(r.bottom - h).max(r.top))
}

fn criar(a: &Ajustes) -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst, lpszClassName: w!("IlhotaMonitor"), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&wc);
        // sem posição salva: canto superior direito
        // -1: o ponto x = largura já é o monitor da direita
        let (px, py) = a.monitor_pos.unwrap_or((GetSystemMetrics(SM_CXSCREEN) - 1, 24));
        let hwnd = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("IlhotaMonitor"), w!("Monitor · Ilhota"), WS_POPUP, px, py, 1, 1, None, None, hinst, None)?;
        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let (w, h) = ((LARGURA * s) as i32, (ALTURA * s) as i32);
        let (x, y) = dentro_da_tela(px, py, w, h);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        let r = match Renderer::new(w, h, s, "Segoe UI Variable Text") {
            Ok(r) => r,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };
        let (tx, rx) = channel::<()>();
        let saida = Arc::new(Mutex::new(None::<Amostra>));
        amostrar(hwnd.0 as isize, saida.clone(), rx);
        let m = Monitor { hwnd, ui: Ui::new(r), leitura: Leitura::default(), saida, opacidade: a.monitor_opacidade, travado: a.monitor_travado, _parar: tx };
        MONITOR.with(|c| *c.borrow_mut() = Some(Rc::new(RefCell::new(m))));
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        com(|m| m.pintar());
    }
    Ok(())
}

/// Uma amostra por segundo até o `Sender` ser solto.
fn amostrar(hwnd: isize, saida: Arc<Mutex<Option<Amostra>>>, parar: std::sync::mpsc::Receiver<()>) {
    let _ = std::thread::Builder::new().name("tarefas-monitor".into()).spawn(move || {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let mut stats = crate::stats::Sampler::default();
        let mut net = crate::netspeed::Meter::default();
        let gpu = crate::gputemp::Gpu::open();
        loop {
            let st = stats.sample();
            net.sample();
            let (baixar, enviar) = net.rate.unwrap_or_default();
            if let Ok(mut s) = saida.lock() {
                *s = Some(Amostra { cpu: st.cpu, mem_usada: st.ram_used_gb, mem_total: st.ram_total_gb, gpu: gpu.as_ref().and_then(|g| g.util()).or(st.gpu), baixar, enviar });
            }
            crate::platform::post(hwnd, WM_LEITURA, 0, 0);
            if parar.recv_timeout(Duration::from_secs(1)) != Err(RecvTimeoutError::Timeout) {
                return;
            }
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_LEITURA => {
            com(|m| {
                let a = m.saida.lock().ok().and_then(|mut s| s.take());
                if let Some(a) = a {
                    m.leitura.guardar(a);
                    m.pintar();
                }
            });
            return LRESULT(0);
        }
        // "barra de título" na janela toda: o Windows arrasta
        WM_NCHITTEST => return LRESULT(if com(|m| m.travado).unwrap_or(true) { HTCLIENT } else { HTCAPTION } as isize),
        // o duplo clique na "barra de título" maximizaria
        WM_NCLBUTTONDBLCLK => return LRESULT(0),
        WM_EXITSIZEMOVE => {
            let mut rc = RECT::default();
            if GetWindowRect(hwnd, &mut rc).is_ok() {
                ajustes::mudar(&ajustes::pasta(), |a| a.monitor_pos = Some((rc.left, rc.top)));
            }
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
            let (w, h) = ((LARGURA * s) as i32, (ALTURA * s) as i32);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
            com(|m| {
                m.ui.r.set_scale(s);
                let _ = m.ui.r.resize(w, h);
                m.pintar();
            });
            return LRESULT(0);
        }
        WM_DESTROY => {
            let fora = MONITOR.with(|m| m.try_borrow_mut().ok().and_then(|mut m| m.take()));
            drop(fora);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
