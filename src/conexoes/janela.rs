//! Janela "Conexões" (Windows): lista e formulário das conexões SSH. Uma só
//! instância; o desenho está em `desenho.rs` e a gravação em `salvar_form`.

use super::cofre::WinCofre;
use super::conectar::{args_citados, conectar, rdp_args};
use super::desenho::*;
pub use super::logica::snapshot;
use super::logica::{Efeito, Estado, ALTURA, ALTURA_MIN, LARGURA, LARGURA_MIN};
use crate::render::{Color, Renderer};
use std::cell::RefCell;
use std::rc::Rc;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Fora do windows-rs (feature de controles que não usamos).
const WM_MOUSELEAVE: u32 = 0x02A3;

struct Win {
    hwnd: HWND,
    r: Renderer,
    e: Estado,
}

thread_local! {
    static JANELA: RefCell<Option<(isize, Rc<RefCell<Win>>)>> = const { RefCell::new(None) };
}

fn com<R>(hwnd: HWND, f: impl FnOnce(&mut Estado) -> R) -> Option<R> {
    com_win(hwnd, |w| f(&mut w.e))
}

fn com_win<R>(hwnd: HWND, f: impl FnOnce(&mut Win) -> R) -> Option<R> {
    let rc = JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().filter(|(h, _)| *h == hwnd.0 as isize).map(|(_, e)| e.clone())))?;
    let mut g = rc.try_borrow_mut().ok()?;
    let r = f(&mut g);
    if std::mem::take(&mut g.e.sujo) {
        unsafe {
            let _ = InvalidateRect(g.hwnd, None, false);
        }
    }
    Some(r)
}

/// Mostra e foca a janela; abre se ainda não existe.
pub fn abrir(accent: Color) {
    if let Some(h) = JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().map(|(h, _)| *h))) {
        unsafe {
            let hwnd = HWND(h as _);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    if let Err(e) = criar(accent) {
        crate::log(&format!("conexões: a janela não abriu: {e:?}"));
    }
}

fn criar(accent: Color) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let ico = crate::icon::hicon(GetSystemMetrics(SM_CXICON).max(32));
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("IlhotaConexoes"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: ico.unwrap_or_default(),
            ..Default::default()
        };
        // a classe só fica com o ícone na primeira vez: nas outras o ícone novo é descartado
        if RegisterClassW(&wc) == 0 {
            if let Some(i) = ico {
                let _ = DestroyIcon(i);
            }
        }
        // no monitor do cursor (o ponto (0,0) caía sempre no primário); sem cursor, fica o primário
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let work = mi.rcWork;
        let dpi = windows::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0;
        let (w, h) = (((LARGURA * dpi) as i32).min(work.right - work.left), ((ALTURA * dpi) as i32).min(work.bottom - work.top));
        let x = work.left + ((work.right - work.left) - w) / 2;
        let y = work.top + ((work.bottom - work.top) - h) / 2;
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, w!("IlhotaConexoes"), w!("Conexões · Ilhota"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h, None, None, hinst, None)?;
        let pal = Pal::new(accent);
        let escuro = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &escuro as *const _ as _, 4);
        let cap = rgb(pal.side);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &cap as *const _ as _, 4);

        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let r = Renderer::new((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1), s, "Segoe UI Variable Text")?;
        let e = Win { hwnd, r, e: Estado::novo(pal, s, Box::new(WinCofre)) };
        JANELA.with(|j| *j.borrow_mut() = Some((hwnd.0 as isize, Rc::new(RefCell::new(e)))));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

fn rgb(c: Color) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
    b(c[0]) | b(c[1]) << 8 | b(c[2]) << 16
}

/// Seletor de arquivo do Windows, começando em `%USERPROFILE%\.ssh`.
unsafe fn escolher_arquivo(dono: HWND) -> Option<String> {
    let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
    let pasta = std::env::var("USERPROFILE").map(|p| format!("{p}\\.ssh")).unwrap_or_default();
    if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&HSTRING::from(pasta), None) {
        let _ = dlg.SetFolder(&item);
    }
    let _ = dlg.SetTitle(w!("Escolher a chave privada"));
    let _ = dlg.SetOptions(FOS_FORCEFILESYSTEM);
    dlg.Show(dono).ok()?;
    let item = dlg.GetResult().ok()?;
    let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let texto = p.to_string().ok();
    CoTaskMemFree(Some(p.0 as *const _));
    texto
}

/// Roda o que ficou para fora do empréstimo (janelas do Windows, conectar).
fn executar(hwnd: HWND, efeito: Efeito) {
    match efeito {
        Efeito::Nada => {}
        Efeito::EscolherChave => {
            if let Some(p) = unsafe { escolher_arquivo(hwnd) } {
                com(hwnd, |e| e.chave_escolhida(p));
            }
        }
        Efeito::Conectar(id) => {
            let res = conectar(&id);
            com(hwnd, |e| e.conectou(res));
        }
    }
}

fn menu_contexto(hwnd: HWND, x: f32, y: f32) {
    let Some(i) = com(hwnd, |e| e.linha_do_menu(x, y)).flatten() else { return };
    unsafe {
        let _ = UpdateWindow(hwnd);
        let menu = CreatePopupMenu().unwrap_or_default();
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Conectar"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Editar"));
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("Duplicar"));
        let _ = AppendMenuW(menu, MF_STRING, 4, w!("Copiar comando"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, 5, w!("Apagar…"));
        let mut pt = POINT { x: x as i32, y: y as i32 };
        let _ = ClientToScreen(hwnd, &mut pt);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_LEFTBUTTON).0, pt.x, pt.y, hwnd, None).0 as u32;
        let _ = DestroyMenu(menu);
        let Some(c) = com(hwnd, |e| e.v.lista.get(i).cloned()).flatten() else { return };
        match cmd {
            1 => executar(hwnd, Efeito::Conectar(c.id)),
            2 => {
                com(hwnd, |e| {
                    e.editar(i);
                    e.sujo = true;
                });
            }
            3 => {
                com(hwnd, |e| {
                    e.duplicar(i);
                    e.sujo = true;
                });
            }
            4 => {
                // só quando o usuário escolhe: o comando não leva a senha
                let texto = if c.rdp() {
                    format!("mstsc {}", rdp_args(&c).join(" "))
                } else {
                    format!("ssh {}", args_citados(&c).join(" "))
                };
                crate::set_clipboard(&texto);
            }
            5 => {
                let nome = if c.nome.is_empty() { detalhe(&c) } else { c.nome.clone() };
                let texto = format!("Apagar a conexão \"{nome}\"?\n\nA senha salva dela no cofre do Windows também será removida.");
                let r = MessageBoxW(hwnd, &HSTRING::from(texto), w!("Apagar conexão"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2);
                if r == IDYES {
                    com(hwnd, |e| {
                        e.apagar(i);
                        e.sujo = true;
                    });
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            com_win(hwnd, |w| {
                w.e.desenhar(&mut w.r);
                let _ = w.r.present_dc(hdc);
            });
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            com_win(hwnd, |w| {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let _ = w.r.resize((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
                w.e.h = w.r.height as f32;
                w.e.sujo = true;
            });
        }
        WM_GETMINMAXINFO => {
            let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: (LARGURA_MIN * s) as i32, y: (ALTURA_MIN * s) as i32 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            com_win(hwnd, |w| {
                w.e.s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
                w.r.set_scale(w.e.s);
                w.e.sujo = true;
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy();
            let _ = SetFocus(hwnd);
            let ef = com(hwnd, |e| e.acao_em(x, y).map(|a| e.agir(a))).flatten();
            if let Some(ef) = ef {
                executar(hwnd, ef);
            }
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = xy();
            let id = com(hwnd, |e| match (e.v.form.is_none(), e.acao_em(x, y)) {
                (true, Some(Acao::Linha(i))) => e.v.lista.get(i).map(|c| c.id.clone()),
                _ => None,
            })
            .flatten();
            if let Some(id) = id {
                executar(hwnd, Efeito::Conectar(id));
            }
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            menu_contexto(hwnd, x, y);
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            com(hwnd, |e| {
                let a = e.acao_em(x, y);
                e.passar_mouse(a);
            });
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut tme);
        }
        WM_MOUSELEAVE => {
            com(hwnd, |e| e.passar_mouse(None));
        }
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32;
            com(hwnd, |e| e.roda(d / 120.0));
        }
        WM_CHAR => {
            com(hwnd, |e| e.caractere(wp.0 as u32));
        }
        WM_KEYDOWN => {
            let (ctrl, shift) = (GetKeyState(VK_CONTROL.0 as i32) < 0, GetKeyState(VK_SHIFT.0 as i32) < 0);
            if let Some((true, ef)) = com(hwnd, |e| e.tecla(wp.0 as u16, ctrl, shift)) {
                executar(hwnd, ef);
                return LRESULT(0);
            }
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            // devolve a memória (renderizador, senha digitada)
            let gone = JANELA.with(|j| j.try_borrow_mut().ok().and_then(|mut j| j.take()));
            drop(gone);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
