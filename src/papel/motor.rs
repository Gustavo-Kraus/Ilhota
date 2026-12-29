//! Processo `--papel`: só desenha atrás dos ícones. A thread principal cria janelas e trata mensagens e nunca espera
//! (o `SetParent` ligou a nossa fila à do Explorer); a outra desenha, compila e abre mídia.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant, SystemTime};

use windows::core::{w, Interface, PCWSTR, PWSTR};
use windows::Win32::Foundation::{E_FAIL, HANDLE, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, RECT, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, IWICImagingFactory};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::{RegisterPowerSettingNotification, POWERBROADCAST_SETTING};
use windows::Win32::System::RemoteDesktop::{WTSFreeMemory, WTSQuerySessionInformationW, WTSRegisterSessionNotification, WTSSessionInfoEx, NOTIFY_FOR_THIS_SESSION, WTSINFOEXW, WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION};
use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::camada::{self, Falha, Lugar};
use super::efeito::{self, Efeito, Sombreador};
use super::imagem::Imagem;
use super::modelo::{self, encaixe, Acao, Ajuste, Estado, Papel, Tipo};
use super::regras;
use super::video::Video;

/// Ilha → janela "IlhotaPapelControle": o `estado.json` mudou.
pub const WM_RELER: u32 = WM_APP + 1;
/// Motor → ilha: wparam 1 = este papel tem problema, 2 = camada ocupada, 3 = rodando; lparam = índice do monitor.
pub const WM_PAPEL: u32 = WM_APP + 80;
/// Desenho → janela de controle: soltei a janela do wparam, pode destruir.
const WM_SOLTA: u32 = WM_APP + 2;

const SAIDA_OCUPADA: i32 = 3;
const SAIDA_SEM_VIDEO: i32 = 4;
const SAIDA_TRAVADO: i32 = 5;
const TIQUE_MS: u32 = 300;
/// Teto para abrir um papel (o vídeo desiste antes, em 8 s): só pega um decodificador preso.
const PRAZO_ABRIR: Duration = Duration::from_secs(15);
/// Depois de aberto, o primeiro quadro tem este prazo.
const PRAZO_QUADRO: Duration = Duration::from_secs(8);
/// Prazo estourado: o único erro de abertura que vale tentar de novo.
pub(super) const DEMOROU: &str = "O papel demorou demais para abrir.";

thread_local!(static CANCELADO: std::cell::OnceCell<Arc<AtomicBool>> = const { std::cell::OnceCell::new() });

/// Na thread que abre: ninguém mais espera este papel, pare.
pub(super) fn cancelado() -> bool {
    CANCELADO.with(|c| c.get().is_some_and(|c| c.load(Ordering::SeqCst)))
}

/// Espera antes de tentar de novo depois de `tentativas` falhas passageiras.
fn espera(tentativas: u8) -> Duration {
    Duration::from_secs(match tentativas {
        0 => 5,
        1 => 30,
        _ => 120,
    })
}
/// Volta do tempo dos efeitos: em `f32`, depois de muitas horas o movimento engasgaria.
const VOLTA_DO_TEMPO: f64 = 21_600.0;

static MUDOU: AtomicBool = AtomicBool::new(false);
static RELER: AtomicBool = AtomicBool::new(false);
static BLOQUEADA: AtomicBool = AtomicBool::new(false);
static APAGADA: AtomicBool = AtomicBool::new(false);
static BATIDA: AtomicU32 = AtomicU32::new(0);
static TASKBAR: AtomicU32 = AtomicU32::new(0);

pub trait Fonte {
    /// Desenha em `c.alvo`; `false` se não havia nada novo.
    fn quadro(&mut self, c: &Quadro) -> windows::core::Result<bool>;
    fn pausar(&mut self, p: bool);
    fn volume(&mut self, v: f32);
    /// Tamanho da mídia; `None` desenha no tamanho da tela.
    fn tamanho(&self) -> Option<(u32, u32)> {
        None
    }
    /// Para o `--papel-foto`: o que foi desenhado já serve de retrato?
    fn pronta_para_foto(&self) -> bool {
        true
    }
}

pub struct Quadro<'a> {
    pub ctx: &'a ID3D11DeviceContext,
    pub alvo: &'a ID3D11RenderTargetView,
    pub tam: (u32, u32),
    pub t: f32,
    pub ajuste: &'a Ajuste,
}

struct Gpu {
    dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    fim: Sombreador,
    liso: ID3D11SamplerState,
    duro: ID3D11SamplerState,
}

impl Gpu {
    fn nova(tipo: D3D_DRIVER_TYPE) -> Result<Gpu, String> {
        let (mut dev, mut ctx) = (None, None);
        // VIDEO_SUPPORT é para o vídeo; o WARP não tem
        let bandeiras = if tipo == D3D_DRIVER_TYPE_HARDWARE { D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT } else { D3D11_CREATE_DEVICE_BGRA_SUPPORT };
        unsafe { D3D11CreateDevice(None, tipo, HMODULE::default(), bandeiras, None, D3D11_SDK_VERSION, Some(&mut dev), None, Some(&mut ctx)) }.map_err(|e| e.to_string())?;
        let (dev, ctx) = (dev.ok_or("sem dispositivo")?, ctx.ok_or("sem contexto")?);
        // o vídeo e a abertura de mídia usam o dispositivo de outras threads
        unsafe {
            let _ = dev.cast::<ID3D11Multithread>().map_err(|e| e.to_string())?.SetMultithreadProtected(true);
        }
        let amostra = |filtro| unsafe {
            let d = D3D11_SAMPLER_DESC { Filter: filtro, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
            let mut s = None;
            dev.CreateSamplerState(&d, Some(&mut s)).map(|()| s.unwrap()).map_err(|e| e.to_string())
        };
        let fim = Sombreador::novo(&dev, include_str!("efeitos/final.hlsl"))?;
        let (liso, duro) = (amostra(D3D11_FILTER_MIN_MAG_MIP_LINEAR)?, amostra(D3D11_FILTER_MIN_MAG_MIP_POINT)?);
        Ok(Gpu { dev, ctx, fim, liso, duro })
    }

    /// Janela → cadeia de troca do tamanho dela.
    fn cadeia(&self, hwnd: HWND, tam: (u32, u32)) -> windows::core::Result<IDXGISwapChain1> {
        let d = DXGI_SWAP_CHAIN_DESC1 {
            Width: tam.0,
            Height: tam.1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            ..Default::default()
        };
        unsafe {
            let fabrica: IDXGIFactory2 = self.dev.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
            fabrica.CreateSwapChainForHwnd(&self.dev, hwnd, &d, None, None)
        }
    }

    fn perdido(&self) -> bool {
        unsafe { self.dev.GetDeviceRemovedReason().is_err() }
    }
}

/// Textura BGRA; `dados` = (primeiro ponto, bytes por linha).
pub(super) fn textura(dev: &ID3D11Device, tam: (u32, u32), uso: D3D11_USAGE, ligar: u32, cpu: u32, dados: Option<(*const std::ffi::c_void, u32)>) -> windows::core::Result<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC {
        Width: tam.0,
        Height: tam.1,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: uso,
        BindFlags: ligar,
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    };
    let dados = dados.map(|(p, linha)| D3D11_SUBRESOURCE_DATA { pSysMem: p, SysMemPitch: linha, SysMemSlicePitch: 0 });
    let mut t = None;
    unsafe { dev.CreateTexture2D(&d, dados.as_ref().map(|d| d as *const _), Some(&mut t))? };
    Ok(t.unwrap())
}

fn alvo_de(dev: &ID3D11Device, t: &ID3D11Texture2D) -> windows::core::Result<ID3D11RenderTargetView> {
    let mut v = None;
    unsafe { dev.CreateRenderTargetView(t, None, Some(&mut v))? };
    Ok(v.unwrap())
}

/// `lado_max`: o maior lado que vale a pena decodificar.
fn abrir(dev: &ID3D11Device, p: &Papel, lado_max: u32) -> Result<Box<dyn Fonte>, String> {
    Ok(match p.tipo {
        Tipo::Efeito => Box::new(Efeito::abrir(dev, p)?),
        Tipo::Video => Box::new(Video::abrir_ate(dev, &p.arquivo, lado_max)?),
        Tipo::Imagem | Tipo::Gif => Box::new(Imagem::abrir(dev, &p.arquivo, lado_max)?),
    })
}

/// Um papel aberto: a fonte e a textura intermediária onde ela desenha (o tamanho da mídia; nos efeitos, tela × `escala`).
struct Cena {
    fonte: Box<dyn Fonte>,
    alvo: ID3D11RenderTargetView,
    lida: ID3D11ShaderResourceView,
    tam: (u32, u32),
    /// Já tem um quadro: antes disso não se mostra nada.
    pronta: bool,
    aberta: Instant,
    /// Os arquivos como estavam ao abrir.
    assinada: Assinatura,
}

impl Cena {
    fn nova(dev: &ID3D11Device, p: &Papel, tela: (u32, u32), escala: f32) -> Result<Cena, String> {
        let lado = |v: u32| ((v as f32 * escala).round() as u32).max(1);
        // a mídia não depende de `escala`: mudar a escala não a reabre nem muda o "centralizar"
        let fonte = abrir(dev, p, tela.0.max(tela.1))?;
        let tam = fonte.tamanho().unwrap_or((lado(tela.0), lado(tela.1)));
        let r = || -> windows::core::Result<_> {
            let t = textura(dev, tam, D3D11_USAGE_DEFAULT, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, 0, None)?;
            let mut lida = None;
            unsafe { dev.CreateShaderResourceView(&t, None, Some(&mut lida))? };
            Ok((alvo_de(dev, &t)?, lida.unwrap()))
        };
        let (alvo, lida) = r().map_err(|e| e.to_string())?;
        Ok(Cena { fonte, alvo, lida, tam, pronta: false, aberta: Instant::now(), assinada: [None, None] })
    }

    /// Deixa a fonte desenhar; `true` se há quadro novo.
    fn quadro(&mut self, gpu: &Gpu, t: f32, ajuste: &Ajuste) -> windows::core::Result<bool> {
        let novo = self.fonte.quadro(&Quadro { ctx: &gpu.ctx, alvo: &self.alvo, tam: self.tam, t, ajuste })?;
        self.pronta |= novo;
        Ok(novo)
    }

    /// Passa o último quadro para `saida` (tamanho `tela`) com o encaixe e as cores do ajuste.
    fn levar(&self, gpu: &Gpu, saida: &ID3D11RenderTargetView, tela: (u32, u32), ajuste: &Ajuste, suavizar: bool) {
        let t_ = (tela.0 as f32, tela.1 as f32);
        let r = match self.fonte.tamanho() {
            Some((w, h)) => encaixe(t_, (w as f32, h as f32), &ajuste.alinhamento),
            None => crate::render::Rect::new(0.0, 0.0, t_.0, t_.1),
        };
        let mut p = [[0.0; 4]; 16];
        p[0] = [r.x, r.y, r.w, r.h];
        p[1] = [ajuste.brilho, ajuste.contraste, ajuste.saturacao, ajuste.matiz.to_radians()];
        p[2][0] = ajuste.inverter as u8 as f32;
        // a saída é ligada antes da entrada: o contrário faz o D3D soltar a textura
        gpu.fim.desenhar(&gpu.ctx, saida, tela, 0.0, &p, || unsafe {
            gpu.ctx.PSSetShaderResources(0, Some(&[Some(self.lida.clone())]));
            gpu.ctx.PSSetSamplers(0, Some(&[Some(if suavizar { gpu.liso.clone() } else { gpu.duro.clone() })]));
        });
        unsafe { gpu.ctx.PSSetShaderResources(0, Some(&[None])) };
    }
}

/// COM criado numa thread MTA, levado para a do desenho.
struct Enviar<T>(T);
// o D3D11 (protegido), o WIC e o Media Foundation aceitam chamadas de qualquer thread MTA
unsafe impl<T> Send for Enviar<T> {}

impl<T> Enviar<T> {
    fn tirar(self) -> T {
        self.0
    }
}

/// Uma cena sendo aberta fora da thread do desenho: compilar, decodificar ou esperar o vídeo não para os outros monitores.
struct Abrindo {
    pronta: Receiver<(Assinatura, Result<Enviar<Cena>, String>)>,
    desde: Instant,
    cancelar: Arc<AtomicBool>,
}

impl Drop for Abrindo {
    fn drop(&mut self) {
        self.cancelar.store(true, Ordering::SeqCst);
    }
}

/// O resultado de uma abertura: a cena, ou o erro e os arquivos como estavam (`None`: não deu para saber).
type Aberta = Result<Cena, (String, Option<Assinatura>)>;

impl Abrindo {
    fn iniciar(dev: &ID3D11Device, id: &str, tela: (u32, u32), escala: f32) -> Result<Abrindo, String> {
        let (envia, pronta) = channel();
        let (dev, id) = (Enviar(dev.clone()), id.to_string());
        let cancelar = Arc::new(AtomicBool::new(false));
        let cancelado = cancelar.clone();
        let abre = move || {
            CANCELADO.with(|c| c.set(cancelado).ok());
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let dev = dev.tirar();
            // se ninguém espera mais, a cena cai aqui mesmo
            // as datas saem daqui: um disco que não responde não pode parar o desenho
            let datas = assinatura(&id);
            let cena = efeito::papel(&id).and_then(|p| Cena::nova(&dev, &p, tela, escala));
            let _ = envia.send((datas, cena.map(|c| Enviar(Cena { assinada: datas, ..c }))));
        };
        std::thread::Builder::new().name("papel-abrir".into()).spawn(abre).map_err(|e| e.to_string())?;
        Ok(Abrindo { pronta, desde: Instant::now(), cancelar })
    }

    /// `None` enquanto não ficou pronta.
    fn ver(&self) -> Option<Aberta> {
        match self.pronta.try_recv() {
            Ok((datas, r)) => Some(r.map(Enviar::tirar).map_err(|e| (e, Some(datas)))),
            Err(TryRecvError::Empty) if self.desde.elapsed() < PRAZO_ABRIR => None,
            Err(_) => Some(Err((DEMOROU.into(), None))),
        }
    }
}

/// Um quadro fora da tela, em BGRA sem folga entre as linhas.
pub fn foto(p: &Papel, w: u32, h: u32, t: f32, tipo: D3D_DRIVER_TYPE) -> Result<Vec<u8>, String> {
    let gpu = Gpu::nova(tipo)?;
    let mut cena = Cena::nova(&gpu.dev, p, (w, h), 1.0)?;
    let ajuste = Ajuste::default();
    cena.fonte.pausar(false);
    let mut r = || -> windows::core::Result<Vec<u8>> {
        let saida = textura(&gpu.dev, (w, h), D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0, None)?;
        // o vídeo anda no relógio dele
        let inicio = Instant::now();
        loop {
            cena.quadro(&gpu, t, &ajuste)?;
            if cena.pronta && cena.fonte.pronta_para_foto() || inicio.elapsed() > Duration::from_secs(8) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if !cena.pronta {
            return Err(windows::core::Error::new(E_FAIL, "nenhum quadro chegou"));
        }
        cena.levar(&gpu, &alvo_de(&gpu.dev, &saida)?, (w, h), &ajuste, true);
        ler(&gpu, &saida, (w, h))
    };
    r().map_err(|e| e.to_string())
}

fn ler(gpu: &Gpu, saida: &ID3D11Texture2D, (w, h): (u32, u32)) -> windows::core::Result<Vec<u8>> {
    let leitura = textura(&gpu.dev, (w, h), D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, None)?;
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    let mut v = Vec::with_capacity((w * h * 4) as usize);
    unsafe {
        gpu.ctx.CopyResource(&leitura, saida);
        gpu.ctx.Map(&leitura, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        for y in 0..h as usize {
            v.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), w as usize * 4));
        }
        gpu.ctx.Unmap(&leitura, 0);
    }
    Ok(v)
}

/// Valida o efeito de alguém; a frase do erro sai pela saída padrão, para quem chamou.
fn compila(arquivo: &str) -> i32 {
    match std::fs::read_to_string(arquivo).map_err(|e| e.to_string()).and_then(|f| efeito::compilar(&f)) {
        Ok(_) => 0,
        Err(e) => {
            crate::log(&format!("papel: {arquivo}: {e}"));
            print!("{}", frase(&e));
            1
        }
    }
}

/// O que a pessoa lê; o detalhe técnico fica no log.
fn frase(e: &str) -> String {
    let nossas = [DEMOROU, "arquivo não encontrado"].contains(&e) || super::video::FRASES.contains(&e) || super::imagem::FRASES.contains(&e);
    if nossas {
        return e.to_string();
    }
    match e.split_once("efeito.hlsl(").and_then(|(_, r)| r.split_once(',')) {
        Some((linha, _)) => format!("O efeito tem um erro na linha {linha}."),
        None => "Não consegui mostrar este papel. Os detalhes estão no ilhota.log.".into(),
    }
}

fn gravar_foto(id: &str, png: &str) -> Result<(), String> {
    let p = efeito::papel(id)?;
    let (w, h) = (640, 360);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    // o WARP não toca vídeo: o erro que vale é o da placa
    let v = foto(&p, w, h, 1.0, D3D_DRIVER_TYPE_HARDWARE).or_else(|e| foto(&p, w, h, 1.0, D3D_DRIVER_TYPE_WARP).map_err(|_| e))?;
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(|e| e.to_string())?;
        crate::render::salvar_png(&wic, png, w, h, &v).map_err(|e| e.to_string())
    }
}

/// `--papel <pid da ilha> <hwnd da ilha>` | `--papel-previa <hwnd> <id>` | `--papel-foto <id> <png>`.
pub fn rodar(args: &[String]) -> i32 {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let numero = |i: usize| arg(i).parse::<isize>().unwrap_or(0);
    let r = match arg(1) {
        // o pid 0 ("sem ilha") só vale escrito: um argumento esquecido não vira um motor que nunca sai
        "--papel" if arg(2).parse::<u32>().is_ok() => janelas(Modo::Papel { pid: arg(2).parse().unwrap_or(0), ilha: numero(3) }),
        "--papel-previa" if numero(2) != 0 => janelas(Modo::Previa { pai: numero(2), id: arg(3).to_string() }),
        "--papel-foto" if args.len() > 3 => gravar_foto(arg(2), arg(3)).map(|()| 0),
        "--papel-compila" if args.len() > 2 => Ok(compila(arg(2))),
        _ => Err("uso: --papel <pid> <hwnd> | --papel-previa <hwnd> <id> | --papel-foto <id> <png>".into()),
    };
    r.unwrap_or_else(|e| {
        crate::log(&format!("papel: {e}"));
        1
    })
}

#[derive(Clone)]
enum Modo {
    Papel { pid: u32, ilha: isize },
    Previa { pai: isize, id: String },
}

/// Uma janela nossa, do ponto de vista das duas threads.
#[derive(Clone, PartialEq)]
struct Tela {
    id: String,
    hwnd: isize,
    area: RECT,
    /// Posição do monitor em `camada::monitores()`.
    indice: usize,
}

enum Pedido {
    Telas(Vec<Tela>),
    Reler,
}

fn avisar(ilha: isize, o_que: usize, monitor: usize) {
    if ilha != 0 {
        unsafe {
            let _ = PostMessageW(HWND(ilha as _), WM_PAPEL, WPARAM(o_que), LPARAM(monitor as isize));
        }
    }
}

unsafe extern "system" fn controle(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        // fechada de fora, o motor seguiria desenhando sem cão de guarda: sair
        WM_DESTROY => PostQuitMessage(0),
        WM_DISPLAYCHANGE | WM_DPICHANGED => MUDOU.store(true, Ordering::SeqCst),
        WM_RELER => RELER.store(true, Ordering::SeqCst),
        WM_WTSSESSION_CHANGE if w.0 as u32 == WTS_SESSION_LOCK => BLOQUEADA.store(true, Ordering::SeqCst),
        WM_WTSSESSION_CHANGE if w.0 as u32 == WTS_SESSION_UNLOCK => BLOQUEADA.store(false, Ordering::SeqCst),
        WM_POWERBROADCAST if w.0 as u32 == PBT_POWERSETTINGCHANGE => {
            let s = &*(l.0 as *const POWERBROADCAST_SETTING);
            if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                APAGADA.store(s.Data[0] == 0, Ordering::SeqCst); // 0 apagada, 1 acesa, 2 escurecida
            }
        }
        _ if m != 0 && m == TASKBAR.load(Ordering::SeqCst) => MUDOU.store(true, Ordering::SeqCst),
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

unsafe extern "system" fn simples(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}

/// Pede os avisos de bloqueio e lê como a sessão está agora: o motor pode nascer com ela bloqueada.
unsafe fn vigiar_sessao(ctl: HWND) -> windows::core::Result<()> {
    WTSRegisterSessionNotification(ctl, NOTIFY_FOR_THIS_SESSION)?;
    let (mut dados, mut bytes) = (PWSTR::null(), 0);
    if WTSQuerySessionInformationW(WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut dados, &mut bytes).is_ok() {
        if bytes as usize >= std::mem::size_of::<WTSINFOEXW>() {
            let info = &*(dados.0 as *const WTSINFOEXW);
            if info.Level == 1 {
                // 0 = WTS_SESSIONSTATE_LOCK
                BLOQUEADA.store(info.Data.WTSInfoExLevel1.SessionFlags == 0, Ordering::SeqCst);
            }
        }
        WTSFreeMemory(dados.0 as _);
    }
    Ok(())
}

struct Janelas {
    modo: Modo,
    telas: Vec<Tela>,
    pedidos: Sender<Pedido>,
    acordar: HANDLE,
    /// Desde quando um motor antigo ocupa a camada.
    antigo: Option<Instant>,
    /// Erros já registrados: a tentativa se repete a cada tique, o log não.
    ditos: BTreeSet<String>,
    /// Falta alguma janela: tentar de novo no próximo tique.
    falta: bool,
}

impl Janelas {
    fn pedir(&self, p: Pedido) {
        let _ = self.pedidos.send(p);
        unsafe {
            let _ = SetEvent(self.acordar);
        }
    }

    fn registrar(&mut self, erro: String) {
        if !self.ditos.contains(&erro) {
            crate::log(&erro);
            self.ditos.insert(erro);
        }
    }

    /// Janela fora do lugar (o Explorer ajusta a camada depois da troca de tela) volta para a área do monitor.
    fn ajeitar(&self) {
        if matches!(self.modo, Modo::Previa { .. }) {
            return;
        }
        for t in &self.telas {
            let (h, mut r) = (HWND(t.hwnd as _), RECT::default());
            if unsafe { GetWindowRect(h, &mut r) }.is_ok() && r != t.area {
                camada::reposicionar(h, &t.area);
            }
        }
    }

    /// Alguma janela morreu ou saiu da camada atual (Explorer reiniciado)?
    fn orfa(&self) -> bool {
        let pai = match &self.modo {
            Modo::Papel { .. } => camada::atual(),
            Modo::Previa { pai, .. } => Some(HWND(*pai as _)),
        };
        self.telas.iter().any(|t| !unsafe { viva(HWND(t.hwnd as _), pai) })
    }

    /// Cria, move e aposenta janelas até combinar com o estado e os monitores.
    fn sincronizar(&mut self) -> Result<(), i32> {
        match self.modo.clone() {
            Modo::Papel { ilha, .. } => self.nos_monitores(ilha),
            Modo::Previa { pai, id } => self.na_previa(HWND(pai as _), &id),
        }
    }

    fn na_previa(&mut self, pai: HWND, id: &str) -> Result<(), i32> {
        let mut area = RECT::default();
        if unsafe { !IsWindow(pai).as_bool() || GetClientRect(pai, &mut area).is_err() } {
            return Err(0);
        }
        let antes = self.telas.clone();
        self.telas.retain(|t| unsafe { viva(HWND(t.hwnd as _), Some(pai)) });
        if let Some(t) = self.telas.first_mut() {
            if t.area != area {
                unsafe {
                    let _ = SetWindowPos(HWND(t.hwnd as _), HWND_TOP, 0, 0, area.right, area.bottom, SWP_NOACTIVATE);
                }
                t.area = area;
            }
        } else if area.right > 0 && area.bottom > 0 {
            match camada::encaixar(&Lugar::Janela(pai)) {
                Ok(h) => self.telas.push(Tela { id: id.to_string(), hwnd: h.0 as isize, area, indice: 0 }),
                Err(e) => self.registrar(format!("papel: prévia sem janela ({e:?})")),
            }
        }
        self.falta = self.telas.is_empty();
        if antes != self.telas {
            self.pedir(Pedido::Telas(self.telas.clone()));
        }
        Ok(())
    }

    fn nos_monitores(&mut self, ilha: isize) -> Result<(), i32> {
        let estado = match modelo::tentar_ler_estado(&modelo::pasta()) {
            Ok(e) => e,
            Err(e) => {
                self.registrar(format!("papel: não consegui ler estado.json ({e})"));
                self.falta = true; // fica como está e tenta no próximo tique
                return Ok(());
            }
        };
        let quer = |id: &str| estado.ligado && estado.monitores.get(id).is_some_and(|p| !estado.problemas.contains(p));
        let monitores = camada::monitores();
        let pai = camada::atual();
        let antes = self.telas.clone();
        let onde = camada::casar(&antes.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), &monitores);
        self.telas.clear();
        for (t, i) in antes.iter().zip(onde) {
            let h = HWND(t.hwnd as _);
            let Some(i) = i.filter(|_| quer(&t.id) && unsafe { viva(h, pai) }) else { continue };
            camada::reposicionar(h, &monitores[i].1);
            self.telas.push(Tela { area: monitores[i].1, indice: i, ..t.clone() });
        }
        self.falta = false;
        for (i, (id, area)) in monitores.iter().enumerate() {
            if !quer(id) || self.telas.iter().any(|t| &t.id == id) {
                continue;
            }
            match camada::encaixar(&Lugar::Monitor { id: id.clone(), area: *area }) {
                Ok(h) => {
                    (self.antigo, self.ditos) = (None, BTreeSet::new());
                    self.telas.push(Tela { id: id.clone(), hwnd: h.0 as isize, area: *area, indice: i });
                }
                Err(Falha::Ocupada) => {
                    // um motor antigo nosso ainda saindo tem 5 s; outro programa, nenhum
                    let (outro, _) = camada::ocupantes();
                    if outro || self.antigo.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(5) {
                        crate::log("papel: a camada atrás dos ícones está ocupada por outro programa");
                        avisar(ilha, 2, i);
                        return Err(SAIDA_OCUPADA);
                    }
                    self.falta = true;
                }
                Err(e) => {
                    if !matches!(e, Falha::SemCamada) {
                        self.registrar(format!("papel: não encaixei a janela ({e:?})"));
                    }
                    self.falta = true;
                }
            }
        }
        if antes != self.telas {
            self.pedir(Pedido::Telas(self.telas.clone()));
        }
        Ok(())
    }
}

unsafe fn viva(h: HWND, pai: Option<HWND>) -> bool {
    IsWindow(h).as_bool() && pai.is_some_and(|p| GetParent(h).ok() == Some(p))
}

/// A thread das janelas.
fn janelas(modo: Modo) -> Result<i32, String> {
    let erro = |e: windows::core::Error| e.to_string();
    let previa = matches!(modo, Modo::Previa { .. });
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None).map_err(erro)?.into();
        // a prévia tem outra classe: o `WM_RELER` da ilha não pode cair nela por engano
        let classe: PCWSTR = if previa { w!("IlhotaPapelPrevia") } else { w!("IlhotaPapelControle") };
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(simples), hInstance: inst, lpszClassName: camada::CLASSE, ..Default::default() });
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(controle), hInstance: inst, lpszClassName: classe, ..Default::default() });
        TASKBAR.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::SeqCst);
        // solta, e não "message-only": precisa receber os avisos para todas as janelas
        let ctl = CreateWindowExW(WS_EX_TOOLWINDOW, classe, None, WS_POPUP, 0, 0, 0, 0, None, None, inst, None).map_err(erro)?;
        let mut sessao = previa; // a prévia não precisa
        if !previa {
            match vigiar_sessao(ctl) {
                Ok(()) => sessao = true,
                Err(e) => crate::log(&format!("papel: sem avisos de bloqueio por enquanto ({e})")),
            }
            let _ = RegisterPowerSettingNotification(HANDLE(ctl.0), &GUID_CONSOLE_DISPLAY_STATE, REGISTER_NOTIFICATION_FLAGS(0));
        }
        let acordar = CreateEventW(None, false, false, None).map_err(erro)?;
        let (pedidos, recebidos) = channel();
        let (m, a, c) = (modo.clone(), acordar.0 as isize, ctl.0 as isize);
        std::thread::Builder::new().name("papel-desenho".into()).spawn(move || desenho(m, recebidos, HANDLE(a as _), c)).map_err(|e| e.to_string())?;

        let mut j = Janelas { modo, telas: Vec::new(), pedidos, acordar, antigo: None, ditos: BTreeSet::new(), falta: false };
        SetTimer(ctl, 1, TIQUE_MS, None);
        let (mut vista, mut parada, mut repetir) = (0, 0, 0u8);
        if let Err(c) = j.sincronizar() {
            return Ok(c);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if msg.hwnd == ctl && msg.message == WM_SOLTA {
                let _ = DestroyWindow(HWND(msg.wParam.0 as _));
                continue;
            }
            DispatchMessageW(&msg);
            let tique = msg.hwnd == ctl && msg.message == WM_TIMER;
            if tique {
                // conta tiques, não o relógio: voltar da suspensão não é travamento
                let b = BATIDA.load(Ordering::SeqCst);
                parada = if b == vista { parada + 1 } else { 0 };
                vista = b;
                if parada > 10_000 / TIQUE_MS {
                    crate::log("papel: o desenho parou de responder");
                    // com o driver preso, o `ExitProcess` esperaria por ele para sempre
                    let _ = TerminateProcess(GetCurrentProcess(), SAIDA_TRAVADO as u32);
                }
                sessao = sessao || vigiar_sessao(ctl).is_ok();
                j.ajeitar();
            }
            let reler = RELER.swap(false, Ordering::SeqCst);
            // depois de mudar a tela o Explorer ainda ajusta a camada: conferir mais umas vezes
            if MUDOU.swap(false, Ordering::SeqCst) {
                repetir = 4;
            }
            let previa_mudou = previa && tique;
            if reler || previa_mudou || (tique && (repetir > 0 || j.falta || j.orfa())) {
                repetir = repetir.saturating_sub(tique as u8);
                if let Err(c) = j.sincronizar() {
                    return Ok(c);
                }
            }
            if reler {
                j.pedir(Pedido::Reler);
            }
        }
        Ok(0)
    }
}

/// Cadeia de troca que falha: espera 1 s entre as tentativas e desiste na terceira.
#[derive(Default)]
struct Recuo {
    falhas: u8,
    ate: Option<Instant>,
}

impl Recuo {
    fn pode(&self, agora: Instant) -> bool {
        self.ate.is_none_or(|a| agora >= a)
    }

    /// `true` quando é hora de desistir.
    fn falhou(&mut self, agora: Instant) -> bool {
        self.falhas = self.falhas.saturating_add(1);
        self.ate = Some(agora + Duration::from_secs(1));
        self.falhas >= 3
    }
}

/// Datas do `papel.json` e da fonte; os prontos (dentro do exe) não têm.
type Assinatura = [Option<SystemTime>; 2];

fn assinatura(id: &str) -> Assinatura {
    let data = |c: &std::path::Path| std::fs::metadata(c).and_then(|m| m.modified()).ok();
    [data(&modelo::pasta().join(id).join("papel.json")), efeito::papel(id).ok().and_then(|p| data(&p.arquivo))]
}

/// Uma janela do ponto de vista do desenho.
struct Superficie {
    tela: Tela,
    cadeia: Option<IDXGISwapChain1>,
    cena: Option<Cena>,
    abrindo: Option<Abrindo>,
    /// Tempo do efeito; continua de onde parou.
    t: f64,
    /// Quadros a desenhar mesmo em pausa (janela nova, ajuste mudado).
    sujo: u8,
    visivel: bool,
    /// O papel que falhou aqui e como estavam os arquivos dele: só tenta de novo se algo disso mudar.
    falha: Option<(String, Option<Assinatura>)>,
    /// Os arquivos do papel que falhou sendo olhados de novo, fora desta thread.
    conferindo: Option<Receiver<Assinatura>>,
    /// Falha passageira: quando tentar de novo, e quantas já foram.
    tentar_em: Option<Instant>,
    tentativas: u8,
    /// Falhas seguidas da cadeia de troca.
    recuo: Recuo,
    acao: Acao,
}

impl Superficie {
    fn nova(tela: Tela) -> Self {
        Superficie { tela, cadeia: None, cena: None, abrindo: None, t: 0.0, sujo: 2, visivel: false, falha: None, conferindo: None, tentar_em: None, tentativas: 0, recuo: Recuo::default(), acao: Acao::Continuar }
    }

    fn tam(&self) -> (u32, u32) {
        let a = &self.tela.area;
        ((a.right - a.left).max(1) as u32, (a.bottom - a.top).max(1) as u32)
    }

    fn mostrar(&mut self, sim: bool) {
        if self.visivel != sim {
            self.visivel = sim;
            unsafe {
                let _ = ShowWindowAsync(HWND(self.tela.hwnd as _), if sim { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }

    fn soltar(&mut self, ctx: &ID3D11DeviceContext) {
        (self.cena, self.abrindo, self.sujo) = (None, None, 2);
        self.soltar_cadeia(ctx);
    }

    /// Outro papel, ou os arquivos mudaram: esquece a falha e o que estava aberto.
    fn recomecar(&mut self) {
        (self.falha, self.conferindo, self.tentar_em, self.tentativas) = (None, None, None, 0);
        (self.cena, self.abrindo, self.recuo) = (None, None, Recuo::default());
    }

    fn soltar_cadeia(&mut self, ctx: &ID3D11DeviceContext) {
        // a próxima cadeia nasce vazia: redesenhar mesmo que a fonte não tenha quadro novo
        (self.cadeia, self.sujo) = (None, 2);
        // o D3D11 destrói a cadeia com atraso; sem isto, criar outra na mesma janela é recusado
        unsafe {
            ctx.ClearState();
            ctx.Flush();
        }
    }
}

/// Problemas por monitor, para a ilha ler quando receber o `WM_PAPEL`.
fn gravar_problemas(p: &BTreeMap<String, String>) {
    let r = serde_json::to_vec(p).map_err(std::io::Error::from).and_then(|b| modelo::gravar_atomico(&modelo::pasta(), "motor.json", &b));
    if let Err(e) = r {
        crate::log(&format!("papel: não gravei motor.json ({e})"));
    }
}

fn sem_video(e: &str) -> ! {
    crate::log(&format!("papel: sem dispositivo de vídeo ({e})"));
    std::process::exit(SAIDA_SEM_VIDEO)
}

/// A thread do desenho. Termina o processo quando a ilha morre.
fn desenho(modo: Modo, pedidos: Receiver<Pedido>, acordar: HANDLE, ctl: isize) {
    let (ilha, previa, pid) = match &modo {
        Modo::Papel { pid, ilha } => (*ilha, None, *pid),
        Modo::Previa { id, .. } => (0, Some(id.clone()), 0),
    };
    let processo = (pid != 0).then(|| unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.unwrap_or_else(|_| std::process::exit(0)));
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let relogio = unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0) }.unwrap_or_else(|e| sem_video(&e.to_string()));
    let mut gpu = Gpu::nova(D3D_DRIVER_TYPE_HARDWARE).unwrap_or_else(|e| sem_video(&e));
    let mut recriado = false;
    // leitura que falhou: fica com o que tem e tenta de novo na próxima olhada
    let (mut estado, mut reler): (Estado, bool) = modelo::tentar_ler_estado(&modelo::pasta()).map_or_else(|_| (Estado::default(), true), |e| (e, false));
    let mut telas: Vec<Superficie> = Vec::new();
    let mut problemas = BTreeMap::new();
    if previa.is_none() {
        gravar_problemas(&problemas);
    }
    let agora = Instant::now();
    let (mut proximo, mut anterior, mut observar_em) = (agora, agora, agora);
    loop {
        BATIDA.fetch_add(1, Ordering::SeqCst);
        while let Ok(p) = pedidos.try_recv() {
            match p {
                Pedido::Telas(novas) => {
                    telas.retain_mut(|s| {
                        let fica = novas.iter().any(|n| n.hwnd == s.tela.hwnd);
                        if !fica {
                            s.soltar(&gpu.ctx);
                            unsafe {
                                let _ = PostMessageW(HWND(ctl as _), WM_SOLTA, WPARAM(s.tela.hwnd as usize), LPARAM(0));
                            }
                        }
                        fica
                    });
                    for n in novas {
                        match telas.iter_mut().find(|s| s.tela.hwnd == n.hwnd) {
                            Some(s) => {
                                let antes = s.tam();
                                s.tela = n;
                                if s.tam() != antes {
                                    s.soltar(&gpu.ctx);
                                }
                                s.sujo = 2;
                            }
                            None => telas.push(Superficie::nova(n)),
                        }
                    }
                    observar_em = Instant::now();
                }
                Pedido::Reler => reler = true,
            }
        }

        let agora = Instant::now();
        if reler {
            if let Ok(novo) = modelo::tentar_ler_estado(&modelo::pasta()) {
                for s in &mut telas {
                    let id = previa.as_ref().or_else(|| novo.monitores.get(&s.tela.id));
                    let trocou = previa.is_none() && novo.monitores.get(&s.tela.id) != estado.monitores.get(&s.tela.id);
                    if let Some((falhou, datas)) = &s.falha {
                        // a galeria manda reler a cada passo de um controle: o que falhou igual continua falhado
                        if id != Some(falhou) {
                            s.recomecar();
                        } else if datas.is_some() && s.conferindo.is_none() {
                            let (envia, recebe) = channel();
                            let falhou = falhou.clone();
                            std::thread::spawn(move || envia.send(assinatura(&falhou)));
                            s.conferindo = Some(recebe);
                        }
                    } else if trocou {
                        s.recomecar();
                    } else if novo.geral.escala != estado.geral.escala && s.cena.as_ref().is_none_or(|c| c.fonte.tamanho().is_none()) {
                        // só o efeito desenha no tamanho da escala
                        (s.cena, s.abrindo) = (None, None);
                    }
                    s.sujo = 2;
                }
                // só ficam os problemas de quem continua falhado
                let antes = problemas.len();
                problemas.retain(|m, _| telas.iter().any(|s| &s.tela.id == m && (s.falha.is_some() || s.tentativas > 0)));
                if problemas.len() != antes {
                    gravar_problemas(&problemas);
                    avisar(ilha, 3, 0); // a ilha relê o motor.json e tira o "com problema"
                }
                (estado, reler) = (novo, false);
                observar_em = agora;
            }
        }
        // perder a placa em pausa também precisa ser notado
        let mut perdido = false;
        if agora >= observar_em {
            observar_em = agora + Duration::from_millis(500);
            perdido = gpu.perdido();
            if previa.is_none() && !telas.is_empty() {
                let areas: Vec<(isize, RECT)> = telas.iter().map(|s| (0, s.tela.area)).collect();
                let apagada = BLOQUEADA.load(Ordering::SeqCst) || APAGADA.load(Ordering::SeqCst);
                for (s, mut situacao) in telas.iter_mut().zip(regras::observar(&areas, estado.regras.audio != Acao::Continuar)) {
                    situacao.tela_apagada = apagada;
                    s.acao = regras::decidir(&estado.regras, &situacao);
                    if estado.geral.pausado {
                        s.acao = s.acao.max(Acao::Pausar);
                    }
                }
            }
        }

        let periodo = Duration::from_secs_f64(1.0 / estado.geral.fps as f64);
        let hora = agora >= proximo;
        // teto: depois de uma pausa o efeito continua, não pula
        let passo = if hora { agora.duration_since(anterior).as_secs_f64().min(0.1) } else { 0.0 };
        if hora {
            anterior = agora;
            proximo = (proximo + periodo).max(agora);
        }
        for s in &mut telas {
            let Some(id) = previa.as_ref().or_else(|| estado.monitores.get(&s.tela.id)) else { continue };
            if s.acao == Acao::Parar {
                if s.visivel || s.cadeia.is_some() || s.cena.is_some() || s.abrindo.is_some() {
                    s.mostrar(false);
                    s.soltar(&gpu.ctx);
                }
                continue;
            }
            if let Some(datas) = s.conferindo.as_ref().and_then(|c| c.try_recv().ok()) {
                s.conferindo = None;
                if s.falha.as_ref().is_some_and(|f| f.1 != Some(datas)) {
                    s.recomecar();
                }
            }
            if s.tentar_em.is_some_and(|t| agora >= t) {
                (s.falha, s.tentar_em, s.sujo) = (None, None, 2);
            }
            if s.falha.is_some() || (s.cadeia.is_none() && !s.recuo.pode(agora)) {
                continue;
            }
            let ajuste = estado.ajustes.get(id).cloned().unwrap_or_default();
            let anda = s.acao < Acao::Pausar;
            let tam = s.tam();
            let mut problema = None;
            // o que vale tentar de novo, e os arquivos como estavam
            let (mut passageira, mut datas) = (false, None);
            if s.cena.is_none() {
                match s.abrindo.as_ref().map(Abrindo::ver) {
                    None => match Abrindo::iniciar(&gpu.dev, id, tam, estado.geral.escala) {
                        Ok(a) => s.abrindo = Some(a),
                        Err(e) => problema = Some(e),
                    },
                    Some(None) => {}
                    Some(Some(Ok(c))) => {
                        // mídia começa do começo: um GIF grande teria de decodificar, aqui no desenho, tudo até `s.t`
                        if c.fonte.tamanho().is_some() {
                            s.t = 0.0;
                        }
                        (s.cena, s.abrindo) = (Some(c), None);
                    }
                    Some(Some(Err((e, d)))) => (problema, datas) = (Some(e), d),
                }
            }
            // a fonte só age no que mudou
            if let Some(c) = &mut s.cena {
                // a prévia nunca toca: o mesmo vídeo pode já ser o papel, e o som sairia em dobro
                let mudo = previa.is_some() || estado.geral.mudo || s.acao == Acao::Silenciar;
                c.fonte.pausar(!anda);
                c.fonte.volume(if mudo { 0.0 } else { estado.geral.volume * ajuste.volume });
            }
            if problema.is_none() && (s.cena.is_none() || !(anda && hora) && s.sujo == 0) {
                continue;
            }
            if s.cadeia.is_none() && problema.is_none() {
                match gpu.cadeia(HWND(s.tela.hwnd as _), tam) {
                    Ok(c) => s.cadeia = Some(c),
                    // janela que acabou de morrer (Explorer reiniciado): a thread das janelas troca
                    Err(e) => {
                        if gpu.perdido() {
                            perdido = true;
                            continue;
                        }
                        if unsafe { !IsWindow(HWND(s.tela.hwnd as _)).as_bool() } || !s.recuo.falhou(agora) {
                            continue;
                        }
                        (problema, passageira) = (Some(format!("não abri a cadeia de troca: {e}")), true);
                    }
                }
            }
            if let (Some(cena), Some(cadeia), None) = (&mut s.cena, &s.cadeia, &problema) {
                if anda {
                    s.t = (s.t + passo * ajuste.velocidade as f64) % VOLTA_DO_TEMPO;
                }
                let novo = cena.quadro(&gpu, s.t as f32, &ajuste);
                // sem quadro nenhum ainda, ou nada mudou desde o último: não há o que mostrar
                let atrasado = !cena.pronta && cena.aberta.elapsed() > PRAZO_QUADRO;
                if !atrasado && matches!(novo, Ok(n) if !cena.pronta || !n && s.sujo == 0) {
                    continue;
                }
                let novo = if atrasado && !cena.pronta { Err(windows::core::Error::new(E_FAIL, DEMOROU)) } else { novo };
                let desenhou = novo.and_then(|_| unsafe { cadeia.GetBuffer::<ID3D11Texture2D>(0) }).and_then(|b| alvo_de(&gpu.dev, &b)).map(|alvo| cena.levar(&gpu, &alvo, tam, &ajuste, estado.geral.suavizar));
                match desenhou {
                    Ok(()) => {
                        // sem esperar o vsync: com dois monitores um não atrasa o outro
                        let mostrado = unsafe { cadeia.Present(0, DXGI_PRESENT(0)) };
                        if mostrado.is_ok() {
                            s.recuo = Recuo::default();
                            s.sujo = s.sujo.saturating_sub(1);
                            if !s.visivel {
                                // só um quadro na tela apaga o problema
                                (s.tentativas, s.tentar_em) = (0, None);
                                if problemas.remove(&s.tela.id).is_some() {
                                    gravar_problemas(&problemas);
                                }
                                s.mostrar(true);
                                avisar(ilha, 3, s.tela.indice);
                            }
                        } else if gpu.perdido() {
                            perdido = true;
                        } else {
                            // nada apareceu: cadeia nova daqui a pouco
                            s.soltar_cadeia(&gpu.ctx);
                            if s.recuo.falhou(agora) {
                                (problema, passageira) = (Some(format!("não mostrei o quadro: {mostrado:?}")), true);
                            }
                        }
                    }
                    Err(e) if !gpu.perdido() => problema = Some(e.message()),
                    Err(_) => perdido = true,
                }
            }
            if let Some(e) = problema {
                if gpu.perdido() {
                    perdido = true;
                    continue;
                }
                let datas = datas.or_else(|| s.cena.as_ref().map(|c| c.assinada));
                let (detalhe, e) = (e.clone(), frase(&e));
                if passageira || e == DEMOROU {
                    (s.tentar_em, s.tentativas) = (Some(agora + espera(s.tentativas)), s.tentativas.saturating_add(1));
                }
                s.falha = Some((id.clone(), datas));
                s.mostrar(false);
                s.soltar(&gpu.ctx);
                // a mesma falha numa nova tentativa não repete o log nem o aviso
                if previa.is_some() || problemas.get(&s.tela.id) != Some(&e) {
                    crate::log(&format!("papel: {id}: {detalhe}"));
                    if previa.is_none() {
                        problemas.insert(s.tela.id.clone(), e);
                        gravar_problemas(&problemas); // antes do aviso: a ilha lê ao recebê-lo
                        avisar(ilha, 1, s.tela.indice);
                    }
                }
            }
        }
        if perdido {
            if recriado {
                sem_video("perdido de novo");
            }
            recriado = true;
            crate::log("papel: dispositivo de vídeo perdido; recriando");
            telas.iter_mut().for_each(|s| s.soltar(&gpu.ctx));
            gpu = Gpu::nova(D3D_DRIVER_TYPE_HARDWARE).unwrap_or_else(|e| sem_video(&e));
        }

        // dorme até o próximo quadro (ou a próxima olhada nas janelas), um pedido ou o fim da ilha
        let desenhando = telas.iter().any(|s| s.falha.is_none() && s.acao != Acao::Parar && (s.acao < Acao::Pausar || s.sujo > 0));
        let ate = if desenhando { proximo.min(observar_em) } else { observar_em };
        let falta = ate.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
        unsafe {
            let _ = SetWaitableTimer(relogio, &-((falta.as_nanos() / 100) as i64), 0, None, None, false);
            let mut esperas = vec![acordar, relogio];
            esperas.extend(processo);
            let r = WaitForMultipleObjects(&esperas, false, 1000);
            if processo.is_some() && r.0 == WAIT_OBJECT_0.0 + 2 {
                std::process::exit(0); // a ilha morreu
            }
        }
    }
}

/// Apoio dos testes de mídia.
#[cfg(test)]
pub(super) mod teste {
    use super::*;

    pub fn pasta(nome: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ilhota-midia-{}", std::process::id())).join(nome);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn com() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
    }

    pub fn warp() -> ID3D11Device {
        com();
        Gpu::nova(D3D_DRIVER_TYPE_WARP).unwrap().dev
    }

    /// PNG `w`×`h` cinza.
    pub fn png(caminho: &std::path::Path, w: u32, h: u32) {
        com();
        let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.unwrap();
        crate::render::salvar_png(&wic, caminho.to_str().unwrap(), w, h, &vec![128; (w * h * 4) as usize]).unwrap();
    }

    /// GIF mínimo; cada quadro é (x, y, largura, altura, cor, descarte, centésimos). Cores: 1 vermelho, 2 verde, 3 azul.
    pub fn gif(w: u16, h: u16, quadros: &[(u16, u16, u16, u16, u8, u8, u16)]) -> Vec<u8> {
        let mut g = b"GIF89a".to_vec();
        let par = |g: &mut Vec<u8>, v: u16| g.extend_from_slice(&v.to_le_bytes());
        par(&mut g, w);
        par(&mut g, h);
        g.extend([0x91, 0, 0, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255]);
        for &(x, y, qw, qh, cor, descarte, atraso) in quadros {
            g.extend([0x21, 0xF9, 4, descarte << 2]);
            par(&mut g, atraso);
            g.extend([0, 0, 0x2C]);
            for v in [x, y, qw, qh] {
                par(&mut g, v);
            }
            g.extend([0, 2]); // sem paleta própria; LZW de 2 bits
            // sem comprimir: um "limpar" (4) a cada dois pontos mantém os códigos em 3 bits; 5 = fim
            let mut codigos = Vec::new();
            for i in 0..qw as u32 * qh as u32 {
                if i % 2 == 0 {
                    codigos.push(4);
                }
                codigos.push(cor);
            }
            codigos.push(5);
            let (mut bytes, mut resto, mut n) = (Vec::new(), 0u32, 0);
            for c in codigos {
                resto |= (c as u32) << n;
                n += 3;
                while n >= 8 {
                    bytes.push(resto as u8);
                    resto >>= 8;
                    n -= 8;
                }
            }
            bytes.push(resto as u8);
            for bloco in bytes.chunks(255) {
                g.push(bloco.len() as u8);
                g.extend_from_slice(bloco);
            }
            g.push(0);
        }
        g.push(0x3B);
        g
    }

    /// Um alvo do tamanho pedido, para chamar o `quadro` de uma fonte como o motor faz.
    pub struct Palco {
        gpu: Gpu,
        pub dev: ID3D11Device,
        pub ajuste: Ajuste,
        textura: ID3D11Texture2D,
        alvo: ID3D11RenderTargetView,
        tam: (u32, u32),
    }

    impl Palco {
        pub fn novo(w: u32, h: u32) -> Palco {
            com();
            let gpu = Gpu::nova(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| Gpu::nova(D3D_DRIVER_TYPE_WARP)).unwrap();
            let textura = textura(&gpu.dev, (w, h), D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0, None).unwrap();
            let alvo = alvo_de(&gpu.dev, &textura).unwrap();
            Palco { dev: gpu.dev.clone(), ajuste: Ajuste::default(), gpu, textura, alvo, tam: (w, h) }
        }

        pub fn quadro(&mut self, f: &mut dyn Fonte, t: f32, movimento: bool) -> bool {
            let ajuste = Ajuste { movimento, ..self.ajuste.clone() };
            let novo = f.quadro(&Quadro { ctx: &self.gpu.ctx, alvo: &self.alvo, tam: self.tam, t, ajuste: &ajuste }).unwrap();
            // como o `Present`: empurra o que foi pedido à placa
            unsafe { self.gpu.ctx.Flush() };
            novo
        }

        pub fn ponto(&self, x: u32, y: u32) -> [u8; 4] {
            let v = ler(&self.gpu, &self.textura, self.tam).unwrap();
            let i = ((y * self.tam.0 + x) * 4) as usize;
            v[i..i + 4].try_into().unwrap()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pessoa_nao_le_detalhe_tecnico() {
        assert_eq!(frase(DEMOROU), DEMOROU);
        assert_eq!(frase("efeito.hlsl(7,3-9): error X3004"), "O efeito tem um erro na linha 7.");
        assert!(!frase("não mostrei o quadro: HRESULT(0x887A0005)").contains("HRESULT"));
    }

    #[test]
    fn cadeia_que_falha_espera_e_desiste() {
        let (mut r, t) = (Recuo::default(), Instant::now());
        assert!(r.pode(t) && !r.falhou(t));
        assert!(!r.pode(t) && r.pode(t + Duration::from_secs(1)));
        assert!(!r.falhou(t) && r.falhou(t));
    }

    #[test]
    fn nova_tentativa_espera_cada_vez_mais() {
        assert_eq!([0, 1, 2, 200].map(|n| espera(n).as_secs()), [5, 30, 120, 120]);
    }

    #[test]
    fn papel_sem_pid_e_erro_de_uso() {
        for args in [&["x", "--papel"][..], &["x", "--papel", "abc"]] {
            assert_eq!(rodar(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>()), 1);
        }
    }

    #[test]
    fn assinatura_muda_com_o_arquivo() {
        assert_eq!(assinatura("chuva"), [None, None]); // dentro do exe
        let d = modelo::pasta().join("assinado");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("papel.json"), r#"{"tipo":"efeito","arquivo":"e.hlsl"}"#).unwrap();
        std::fs::write(d.join("e.hlsl"), "a").unwrap();
        let antes = assinatura("assinado");
        assert!(antes.iter().all(Option::is_some));
        assert_eq!(antes, assinatura("assinado"));
        let f = std::fs::File::options().write(true).open(d.join("e.hlsl")).unwrap();
        f.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        assert_ne!(antes, assinatura("assinado"));
    }

    /// Para olhar movimento e precisão: grava quadros dos prontos em `target/testes/quadros`.
    #[test]
    #[ignore = "grava PNGs para olhar (usa a placa de vídeo)"]
    fn quadros_para_olhar() {
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/testes/quadros");
        std::fs::create_dir_all(&d).unwrap();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            let so = std::env::var("SO").unwrap_or_default();
            for mut p in efeito::embutidos().into_iter().filter(|p| so.is_empty() || so.split(',').any(|s| s == p.id)) {
                // lê o `.hlsl` do disco: dá para ajustar sem recompilar
                p.arquivo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/papel/efeitos").join(format!("{}.hlsl", p.id));
                for (w, h, t) in [(1920, 1080, 1.0), (1920, 1080, 9.4), (1280, 720, 5000.0f32)] {
                    let inicio = Instant::now();
                    let v = foto(&p, w, h, t, D3D_DRIVER_TYPE_HARDWARE).unwrap();
                    println!("{} {w}x{h} t={t}: {:?}", p.id, inicio.elapsed());
                    crate::render::salvar_png(&wic, d.join(format!("{}-{t}.png", p.id)).to_str().unwrap(), w, h, &v).unwrap();
                }
            }
        }
    }

    /// Os dez em t = 1,0, numa folha de 2 x 5, em `target/testes/quadros/dez.png`.
    #[test]
    #[ignore = "grava um PNG para olhar (usa a placa de vídeo)"]
    fn folha_dos_dez() {
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/testes/quadros");
        std::fs::create_dir_all(&d).unwrap();
        let (w, h) = (640usize, 360usize);
        let mut folha = vec![0u8; w * 2 * h * 5 * 4];
        for (n, p) in efeito::embutidos().iter().enumerate() {
            let v = foto(p, w as u32, h as u32, 1.0, D3D_DRIVER_TYPE_HARDWARE).unwrap();
            for y in 0..h {
                let i = ((n / 2 * h + y) * w * 2 + n % 2 * w) * 4;
                folha[i..i + w * 4].copy_from_slice(&v[y * w * 4..(y + 1) * w * 4]);
            }
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).unwrap();
            crate::render::salvar_png(&wic, d.join("dez.png").to_str().unwrap(), 1280, 1800, &folha).unwrap();
        }
    }

    /// Tempo de placa por quadro a 1080p, no ritmo de 30 por segundo (sem ritmo o relógio da placa sobe e engana).
    #[test]
    #[ignore = "mede o custo (usa a placa de vídeo)"]
    fn custo_dos_efeitos() {
        let gpu = Gpu::nova(D3D_DRIVER_TYPE_HARDWARE).unwrap();
        let tam = (1920, 1080);
        let saida = textura(&gpu.dev, tam, D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET.0 as u32, 0, None).unwrap();
        let alvo = alvo_de(&gpu.dev, &saida).unwrap();
        let consulta = |q| unsafe {
            let mut c = None;
            gpu.dev.CreateQuery(&D3D11_QUERY_DESC { Query: q, MiscFlags: 0 }, Some(&mut c)).unwrap();
            c.unwrap()
        };
        let (disjunta, a, b) = (consulta(D3D11_QUERY_TIMESTAMP_DISJOINT), consulta(D3D11_QUERY_TIMESTAMP), consulta(D3D11_QUERY_TIMESTAMP));
        // RITMO=0: relógio cheio, número estável para comparar
        let ritmo = std::env::var("RITMO").ok().and_then(|r| r.parse().ok()).unwrap_or(33);
        for p in efeito::embutidos() {
            let mut cena = Cena::nova(&gpu.dev, &p, tam, 1.0).unwrap();
            let ajuste = Ajuste::default();
            cena.fonte.pausar(false);
            let mut ms = Vec::new();
            for n in 0..90 {
                unsafe {
                    gpu.ctx.Begin(&disjunta);
                    gpu.ctx.End(&a);
                    cena.quadro(&gpu, n as f32 / 30.0, &ajuste).unwrap();
                    cena.levar(&gpu, &alvo, tam, &ajuste, true);
                    gpu.ctx.End(&b);
                    gpu.ctx.End(&disjunta);
                    gpu.ctx.Flush();
                }
                std::thread::sleep(Duration::from_millis(ritmo));
                // `GetData` devolve sucesso sem escrever enquanto não termina; o valor inicial denuncia isso
                unsafe fn pegar<T: Default + PartialEq + Copy>(ctx: &ID3D11DeviceContext, q: &ID3D11Query) -> T {
                    let mut v = T::default();
                    while v == T::default() {
                        ctx.GetData(q, Some(&mut v as *mut T as *mut _), std::mem::size_of::<T>() as u32, 0).unwrap();
                        std::thread::yield_now();
                    }
                    v
                }
                unsafe {
                    let (mut freq, mut falha) = (0u64, 0i32);
                    while freq == 0 {
                        let mut d = D3D11_QUERY_DATA_TIMESTAMP_DISJOINT::default();
                        gpu.ctx.GetData(&disjunta, Some(&mut d as *mut _ as *mut _), std::mem::size_of_val(&d) as u32, 0).unwrap();
                        (freq, falha) = (d.Frequency, d.Disjoint.0);
                        std::thread::yield_now();
                    }
                    let (t0, t1) = (pegar::<u64>(&gpu.ctx, &a), pegar::<u64>(&gpu.ctx, &b));
                    if falha == 0 && n >= 10 {
                        ms.push((t1 - t0) as f64 * 1000.0 / freq as f64);
                    }
                }
            }
            ms.sort_by(f64::total_cmp);
            let m = ms[ms.len() / 2];
            println!("CUSTO {:10} {m:.2} ms por quadro = {:.1}% a 30/s (p90 {:.2} ms)", p.id, m * 3.0, ms[ms.len() * 9 / 10]);
        }
    }
}
