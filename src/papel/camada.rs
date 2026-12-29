//! A camada atrás dos ícones: achar o `WorkerW`, listar os monitores e encaixar as nossas janelas.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, ScreenToClient, DISPLAY_DEVICEW, HDC, HMONITOR, MONITORINFOEXW};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Classe das janelas que desenham (a nossa na camada é reconhecida por ela).
pub const CLASSE: PCWSTR = w!("IlhotaPapel");

pub enum Lugar {
    #[allow(dead_code)] // o `id` é do contrato; quem encaixa só usa a área
    Monitor { id: String, area: RECT },
    Janela(HWND),
}

#[derive(Debug)]
#[allow(dead_code)] // o erro do Windows só é lido pelo `Debug`, no log
pub enum Falha {
    SemCamada,
    Ocupada,
    Windows(windows::core::Error),
}

impl From<windows::core::Error> for Falha {
    fn from(e: windows::core::Error) -> Self {
        Falha::Windows(e)
    }
}

fn texto(v: &[u16]) -> String {
    String::from_utf16_lossy(&v[..v.iter().position(|&c| c == 0).unwrap_or(v.len())])
}

/// (`monitorDevicePath`, área na tela) de cada monitor.
pub fn monitores() -> Vec<(String, RECT)> {
    unsafe extern "system" fn cada(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> BOOL {
        let v = &mut *(l.0 as *mut Vec<(String, RECT)>);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(m, &mut info.monitorInfo).as_bool() {
            let mut d = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
            // 1 = EDD_GET_DEVICE_INTERFACE_NAME: o caminho não muda quando a ordem dos monitores muda
            let achou = EnumDisplayDevicesW(PCWSTR(info.szDevice.as_ptr()), 0, &mut d, 1).as_bool();
            let id = Some(texto(&d.DeviceID)).filter(|s| achou && !s.is_empty()).unwrap_or_else(|| texto(&info.szDevice));
            v.push((id, info.monitorInfo.rcMonitor));
        }
        true.into()
    }
    let mut v: Vec<(String, RECT)> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(cada), LPARAM(&mut v as *mut _ as isize));
    }
    v
}

/// Para cada tela em uso, onde ela está na lista nova (casada pelo id, não pela posição).
pub fn casar(em_uso: &[&str], novos: &[(String, RECT)]) -> Vec<Option<usize>> {
    em_uso.iter().map(|id| novos.iter().position(|(n, _)| n == id)).collect()
}

unsafe fn filha(pai: HWND, depois: HWND, classe: PCWSTR) -> Option<HWND> {
    FindWindowExW(pai, depois, classe, None).ok().filter(|h| !h.is_invalid())
}

/// A camada que já existe: filha do `Progman` (Windows 11 novo) ou a `WorkerW` solta depois da dos ícones (antigo).
pub fn atual() -> Option<HWND> {
    unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok()?;
        if let Some(h) = filha(progman, HWND::default(), w!("WorkerW")) {
            return Some(h);
        }
        let mut topo = HWND::default();
        while let Some(h) = filha(HWND::default(), topo, w!("WorkerW")) {
            if filha(h, HWND::default(), w!("SHELLDLL_DefView")).is_some() {
                return filha(HWND::default(), h, w!("WorkerW"));
            }
            topo = h;
        }
        None
    }
}

/// Como `atual`, pedindo ao Explorer que crie a camada se ela não existir.
fn camada() -> Option<HWND> {
    atual().or_else(|| unsafe {
        let progman = FindWindowW(w!("Progman"), None).ok()?;
        // mensagem não documentada; com prazo, para um Explorer preso não nos prender
        let _ = SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_ABORTIFHUNG, 1000, None);
        atual()
    })
}

/// Quem está na camada além de nós: `(outro programa, motor nosso de outro processo)`.
pub fn ocupantes() -> (bool, bool) {
    let (mut outro, mut velho) = (false, false);
    let Some(c) = atual() else { return (false, false) };
    unsafe {
        let mut dono = 0;
        GetWindowThreadProcessId(c, Some(&mut dono));
        let mut h = HWND::default();
        while let Some(x) = filha(c, h, PCWSTR::null()) {
            h = x;
            if !IsWindowVisible(x).as_bool() {
                continue;
            }
            let mut classe = [0u16; 32];
            let n = GetClassNameW(x, &mut classe);
            let mut pid = 0;
            GetWindowThreadProcessId(x, Some(&mut pid));
            let (o, v) = ocupante(&texto(&classe[..n.max(0) as usize]), pid, dono, GetCurrentProcessId());
            (outro, velho) = (outro || o, velho || v);
        }
    }
    (outro, velho)
}

/// Uma filha visível da camada é `(outro programa, motor nosso antigo)`? As do próprio dono da camada
/// (o Explorer) e as nossas não contam.
fn ocupante(classe: &str, pid: u32, dono: u32, eu: u32) -> (bool, bool) {
    if pid == dono || pid == eu {
        (false, false)
    } else if classe == "IlhotaPapel" {
        (false, true)
    } else {
        (true, false)
    }
}

/// Retângulo da tela nas coordenadas do pai.
unsafe fn no_pai(pai: HWND, area: &RECT) -> (i32, i32, i32, i32) {
    let mut p = POINT { x: area.left, y: area.top };
    let _ = ScreenToClient(pai, &mut p);
    (p.x, p.y, area.right - area.left, area.bottom - area.top)
}

/// Põe uma janela já encaixada na área nova.
pub fn reposicionar(h: HWND, area: &RECT) {
    unsafe {
        if let Ok(pai) = GetParent(h) {
            let (x, y, l, a) = no_pai(pai, area);
            let _ = SetWindowPos(h, HWND_TOP, x, y, l, a, SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
        }
    }
}

/// Cria a janela (escondida) dentro da camada ou da janela dada. A classe `CLASSE` já deve estar registrada.
pub fn encaixar(l: &Lugar) -> Result<HWND, Falha> {
    unsafe {
        let (pai, area) = match l {
            Lugar::Monitor { area, .. } => {
                let c = camada().ok_or(Falha::SemCamada)?;
                let (outro, velho) = ocupantes();
                if outro || velho {
                    return Err(Falha::Ocupada);
                }
                (c, *area)
            }
            Lugar::Janela(h) => {
                let mut r = RECT::default();
                GetClientRect(*h, &mut r)?;
                (*h, r)
            }
        };
        let (l_, a) = (area.right - area.left, area.bottom - area.top);
        let inst: HINSTANCE = GetModuleHandleW(None)?.into();
        // criar direto como filha da camada falha: nasce solta e troca de pai
        let h = CreateWindowExW(WS_EX_NOACTIVATE, CLASSE, None, WS_POPUP, 0, 0, l_, a, None, None, inst, None)?;
        let r = (|| {
            SetWindowLongPtrW(h, GWL_STYLE, WS_CHILD.0 as isize);
            SetParent(h, pai)?;
            let (x, y) = match l {
                Lugar::Monitor { .. } => {
                    let (x, y, ..) = no_pai(pai, &area);
                    (x, y)
                }
                Lugar::Janela(_) => (0, 0),
            };
            SetWindowPos(h, HWND_TOP, x, y, l_, a, SWP_NOACTIVATE)
        })();
        if let Err(e) = r {
            let _ = DestroyWindow(h);
            return Err(e.into());
        }
        Ok(h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_trocado_acha_o_mesmo() {
        let r = |x| RECT { left: x, top: 0, right: x + 1920, bottom: 1080 };
        // os dois trocaram de lado e um terceiro apareceu; o que sumiu não casa
        let novos = [("B".to_string(), r(0)), ("C".to_string(), r(1920)), ("A".to_string(), r(-1920))];
        assert_eq!(casar(&["A", "B", "Z"], &novos), [Some(2), Some(0), None]);
        assert_eq!(novos[casar(&["A"], &novos)[0].unwrap()].1.left, -1920);
    }

    #[test]
    fn explorer_nao_ocupa_a_camada() {
        assert_eq!(ocupante("Qualquer", 10, 10, 99), (false, false));
        assert_eq!(ocupante("WPEDesktopDX11Window", 20, 10, 99), (true, false));
        assert_eq!(ocupante("IlhotaPapel", 20, 10, 99), (false, true));
        assert_eq!(ocupante("IlhotaPapel", 99, 10, 99), (false, false));
    }

    #[test]
    #[ignore = "mostra os monitores e quem está na camada (só leitura)"]
    fn monitores_ao_vivo() {
        for (id, r) in monitores() {
            println!("{id} {r:?}");
        }
        println!("camada {:?}, ocupantes {:?}", atual(), ocupantes());
    }
}
