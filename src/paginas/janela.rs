//! Janela das Páginas no Windows: uma só instância, entrega as mensagens para `logica.rs`.

use super::armazem;
use super::cores::Pal;
use super::desenho::{ALTURA, LARGURA, LARGURA_MIN};
use super::logica::{nome_png, Clique, Comando, Doc, Estado};
use super::modelo::Tipo;
use super::quadro_gesto::{Cursor as CursorQuadro, Mods};
use crate::render::{Color, Renderer};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{FileOpenDialog, FileSaveDialog, IFileDialog, FOS_FORCEFILESYSTEM, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::*;

const T_GRAVAR: usize = 1;
const T_PISCA: usize = 2;

thread_local! {
    static JANELA: RefCell<Option<(isize, Rc<RefCell<Estado>>)>> = const { RefCell::new(None) };
    /// Aberta por `--paginas`: fechar a janela encerra o processo.
    static SOZINHA: Cell<bool> = const { Cell::new(false) };
}

fn com<R>(hwnd: HWND, f: impl FnOnce(&mut Estado) -> R) -> Option<R> {
    let rc = JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().filter(|(h, _)| *h == hwnd.0 as isize).map(|(_, e)| e.clone())))?;
    let mut g = rc.try_borrow_mut().ok()?;
    let r = f(&mut g);
    cumprir(hwnd, &mut g);
    Some(r)
}

/// O que o `Estado` pediu: timers e redesenho.
fn cumprir(hwnd: HWND, e: &mut Estado) {
    unsafe {
        if let Some(ms) = e.gravar_em.take() {
            if let Some(ms) = ms {
                SetTimer(hwnd, T_GRAVAR, ms, None);
            } else {
                let _ = KillTimer(hwnd, T_GRAVAR);
            }
        }
        if let Some(pisca) = e.pisca.take() {
            let t = GetCaretBlinkTime();
            // INFINITE = o usuário desligou a piscada: fica aceso
            if pisca && t != 0 && t != u32::MAX {
                SetTimer(hwnd, T_PISCA, t, None);
            } else {
                let _ = KillTimer(hwnd, T_PISCA);
            }
        }
        if std::mem::take(&mut e.sujo) {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

fn aberta() -> Option<HWND> {
    JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().map(|(h, _)| HWND(*h as _))))
}

/// Mostra e foca a janela; abre se ainda não existe. Chamar na thread principal.
pub fn abrir(pal: Pal) {
    if let Some(hwnd) = aberta() {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    if let Err(e) = criar(pal) {
        crate::log(&format!("paginas: a janela não abriu: {e:?}"));
    }
}

/// A barra de título do Windows nas cores da barra lateral.
fn legenda(hwnd: HWND, pal: &Pal) {
    let bgr = |c: Color| c[..3].iter().rev().fold(0u32, |n, v| n << 8 | (v.clamp(0.0, 1.0) * 255.0).round() as u32);
    let (escuro, fundo, texto) = (BOOL::from(pal.escuro()), bgr(pal.barra), bgr(pal.texto));
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &escuro as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &fundo as *const _ as _, 4);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_TEXT_COLOR, &texto as *const _ as _, 4);
    }
}

/// O tema da ilha mudou: a janela aberta acompanha. Chamar na thread principal.
pub fn mudar_tema(pal: Pal) {
    let Some(hwnd) = aberta() else { return };
    legenda(hwnd, &pal);
    com(hwnd, |e| e.mudar_tema(pal));
}

/// Grava o que estiver pendente. O app sai por `TerminateProcess` e esta janela não
/// recebe `WM_CLOSE`: a principal chama isto antes de morrer.
pub fn salvar_tudo() {
    if let Some(hwnd) = aberta() {
        com(hwnd, |e| e.encerrar());
    }
}

/// `ilhota --paginas`: só esta janela, para testar sem a ilha.
pub fn rodar() {
    // sem o mutex da ilha: nos dados reais seria um segundo gravador ao lado da instalada
    if std::env::var_os("ILHOTA_DIR").is_none() {
        crate::log("paginas: --paginas é só para testes e exige ILHOTA_DIR");
        return;
    }
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    SOZINHA.set(true);
    abrir(Pal::do_config(&crate::config::load().0));
    if aberta().is_none() {
        return;
    }
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn criar(pal: Pal) -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let ico = crate::icon::hicon(GetSystemMetrics(SM_CXICON).max(32));
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("IlhotaPaginas"),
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
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, w!("IlhotaPaginas"), w!("Páginas · Ilhota"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h, None, None, hinst, None)?;
        legenda(hwnd, &pal);

        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let r = Renderer::new((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1), s, "Segoe UI Variable Text")?;
        let d = Doc::novo(armazem::pasta(), r);
        let e = Estado::novo(d, pal);
        JANELA.with(|j| *j.borrow_mut() = Some((hwnd.0 as isize, Rc::new(RefCell::new(e)))));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(hwnd);
    }
    Ok(())
}

/// WM_KEYDOWN já traduzido. A área de transferência fica fora do empréstimo: ler ou
/// escrever nela pode entregar mensagens à janela no meio.
fn comando(hwnd: HWND, c: Comando) {
    match c {
        Comando::Colar => {
            if let Some(t) = crate::clipboard_text().filter(|t| !t.is_empty()) {
                com(hwnd, |e| {
                    let editou = e.d.colar(&t);
                    e.mudou(editou);
                });
            }
        }
        Comando::Copiar | Comando::Recortar => {
            let Some(t) = com(hwnd, |e| e.d.texto_selecionado()).filter(|t| !t.is_empty()) else { return };
            // só apaga o recorte se ele foi mesmo para a área de transferência
            if crate::set_clipboard(&t.replace('\n', "\r\n")) && c == Comando::Recortar {
                com(hwnd, |e| {
                    let editou = e.d.executar(Comando::ApagarAtras);
                    e.mudou(editou);
                });
            }
        }
        _ => {
            com(hwnd, |e| {
                let editou = e.d.executar(c);
                e.mudou(editou);
            });
        }
    }
}

fn mods() -> Mods {
    let apertada = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    Mods { shift: apertada(VK_SHIFT), ctrl: apertada(VK_CONTROL), alt: apertada(VK_MENU) }
}

/// "+ Nova página": o menu roda um laço de mensagens próprio, fora do empréstimo.
fn menu_nova(hwnd: HWND, x: f32, y: f32) {
    unsafe {
        let _ = UpdateWindow(hwnd);
        let menu = CreatePopupMenu().unwrap_or_default();
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Página de texto"));
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("Desenho"));
        let mut pt = POINT { x: x as i32, y: y as i32 };
        let _ = ClientToScreen(hwnd, &mut pt);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_LEFTBUTTON).0, pt.x, pt.y, hwnd, None).0 as u32;
        let _ = DestroyMenu(menu);
        let tipo = match cmd {
            1 => Tipo::Texto,
            2 => Tipo::Desenho,
            _ => return,
        };
        com(hwnd, |e| e.criar_pagina(tipo));
    }
}

/// "Abrir" (sem `salvar`) ou "Salvar como" (com o nome sugerido). Roda um laço de mensagens
/// próprio: chamar fora do empréstimo.
fn escolher_arquivo(dono: HWND, salvar: Option<&str>) -> Option<PathBuf> {
    unsafe {
        let classe = if salvar.is_some() { &FileSaveDialog } else { &FileOpenDialog };
        let dlg: IFileDialog = CoCreateInstance(classe, None, CLSCTX_INPROC_SERVER).ok()?;
        // o resto das opções fica o padrão (o "Salvar como" já pergunta antes de substituir)
        let opcoes = dlg.GetOptions().unwrap_or_default();
        let _ = dlg.SetOptions(opcoes | FOS_FORCEFILESYSTEM);
        if let Some(nome) = salvar {
            let _ = dlg.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Imagem PNG"), pszSpec: w!("*.png") }]);
            let _ = dlg.SetDefaultExtension(w!("png"));
            let _ = dlg.SetFileName(&HSTRING::from(nome));
        } else {
            let _ = dlg.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Imagens"), pszSpec: w!("*.png;*.jpg;*.jpeg;*.bmp;*.gif") }]);
        }
        dlg.Show(dono).ok()?;
        let p = dlg.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let texto = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        texto.map(PathBuf::from)
    }
}

fn avisar(hwnd: HWND, texto: &str) {
    unsafe {
        MessageBoxW(hwnd, &HSTRING::from(texto), w!("Páginas"), MB_OK | MB_ICONWARNING);
    }
}

fn dialogo_exportar(hwnd: HWND) {
    let info = com(hwnd, |e| (e.id().to_string(), e.d.pagina_aberta().titulo, e.d.a_exportar().is_empty()));
    let Some((id, titulo, vazio)) = info else { return };
    if vazio {
        return avisar(hwnd, "Não há nada para exportar.");
    }
    let Some(destino) = escolher_arquivo(hwnd, Some(&nome_png(&titulo))) else { return };
    // a página pode ter sido trocada enquanto o diálogo estava aberto
    let feito = com(hwnd, |e| (e.id() == id).then(|| e.d.exportar(&destino))).flatten();
    if let Some(Err(m)) = feito {
        avisar(hwnd, &m);
    }
}

fn dialogo_imagem(hwnd: HWND) {
    let Some(id) = com(hwnd, |e| e.id().to_string()) else { return };
    let Some(origem) = escolher_arquivo(hwnd, None) else { return };
    let feito = com(hwnd, |e| {
        (e.id() == id).then(|| {
            let r = e.d.inserir_imagem(&origem);
            e.mudou(r.is_ok());
            r
        })
    });
    if let Some(Err(m)) = feito.flatten() {
        avisar(hwnd, &m);
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            com(hwnd, |e| {
                // o cursor do sistema (escondido) acompanha: o painel Win+. e o IME abrem nele
                if let Some(c) = e.desenhar().filter(|_| e.foco) {
                    let _ = SetCaretPos(c.x as i32, c.y as i32);
                }
                let _ = e.d.r.present_dc(hdc);
            });
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE if wp.0 as u32 != SIZE_MINIMIZED => {
            com(hwnd, |e| {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let _ = e.d.r.resize((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
                e.sujo = true;
            });
        }
        WM_GETMINMAXINFO => {
            let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: (LARGURA_MIN * s) as i32, y: (400.0 * s) as i32 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            com(hwnd, |e| {
                e.d.r.set_scale((GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0));
                e.sujo = true;
            });
            return LRESULT(0);
        }
        WM_SETFOCUS => {
            com(hwnd, |e| {
                let _ = CreateCaret(hwnd, HBITMAP::default(), 1, (20.0 * e.d.r.scale) as i32);
                e.focar(true);
            });
        }
        WM_KILLFOCUS => {
            com(hwnd, |e| {
                let _ = DestroyCaret();
                e.focar(false);
            });
        }
        WM_TIMER => {
            com(hwnd, |e| match wp.0 {
                T_GRAVAR => {
                    e.gravar();
                }
                T_PISCA => e.piscar(),
                _ => {}
            });
            return LRESULT(0);
        }
        WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = ScreenToClient(hwnd, &mut p);
            if let Some(c) = com(hwnd, |e| e.cursor(p.x as f32, p.y as f32)) {
                let id = match c {
                    CursorQuadro::Seta => IDC_ARROW,
                    CursorQuadro::Texto => IDC_IBEAM,
                    CursorQuadro::Cruz => IDC_CROSS,
                    CursorQuadro::Mao => IDC_HAND,
                    // o Windows não tem mão fechada
                    CursorQuadro::MaoFechada | CursorQuadro::Mover => IDC_SIZEALL,
                    CursorQuadro::Ns => IDC_SIZENS,
                    CursorQuadro::Lo => IDC_SIZEWE,
                    CursorQuadro::NeSo => IDC_SIZENESW,
                    CursorQuadro::NoSe => IDC_SIZENWSE,
                };
                if let Ok(c) = LoadCursorW(None, id) {
                    SetCursor(c);
                    return LRESULT(1);
                }
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = xy();
            let _ = SetFocus(hwnd);
            let m = mods();
            match com(hwnd, |e| e.apertar(x, y, m, msg == WM_LBUTTONDBLCLK)) {
                Some(Clique::Capturar) => {
                    SetCapture(hwnd);
                }
                Some(Clique::Menu) => menu_nova(hwnd, x, y),
                Some(Clique::Exportar) => dialogo_exportar(hwnd),
                Some(Clique::Imagem) => dialogo_imagem(hwnd),
                Some(Clique::Nada) | None => {}
            }
        }
        WM_RBUTTONDOWN => {
            let (x, y) = xy();
            let _ = SetFocus(hwnd);
            com(hwnd, |e| e.menu_da_pagina(x, y));
        }
        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => {
            let (x, y) = xy();
            let _ = SetFocus(hwnd);
            let m = mods();
            if com(hwnd, |e| e.apertar_meio(x, y, m)) == Some(true) {
                SetCapture(hwnd);
            }
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let (x, y) = xy();
            let m = mods();
            let solta = com(hwnd, |e| e.soltar(msg == WM_MBUTTONUP, x, y, m)) != Some(false);
            // não depende de `arrasto` (o KILLFOCUS o zera no meio de um arrasto); fora do
            // empréstimo, porque soltar manda WM_CAPTURECHANGED na hora
            if solta && GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
        }
        WM_CAPTURECHANGED => {
            // depois de um soltar normal não há arrasto, e o espaço apertado continua valendo
            com(hwnd, |e| {
                if e.arrastando() {
                    e.cancelar();
                }
            });
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            let m = mods();
            com(hwnd, |e| e.mexer(x, y, m));
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut tme);
        }
        // WM_MOUSELEAVE (fora do windows-rs)
        0x02A3 => {
            com(hwnd, |e| e.sair());
        }
        WM_MOUSEWHEEL => {
            let passos = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32 / 120.0;
            // a roda vem em coordenadas de tela
            let (x, y) = xy();
            let mut p = POINT { x: x as i32, y: y as i32 };
            let _ = ScreenToClient(hwnd, &mut p);
            let m = mods();
            com(hwnd, |e| e.roda(p.x as f32, p.y as f32, passos, m));
        }
        WM_CHAR => {
            com(hwnd, |e| {
                if !e.arrastando_item() && e.d.digitar(wp.0 as u16) {
                    e.mudou(true);
                }
            });
            return LRESULT(0);
        }
        // nunca chamar ToUnicode aqui: estraga as teclas mortas (´ ~ ^)
        WM_KEYDOWN | WM_KEYUP => {
            let m = mods();
            if let Some(c) = com(hwnd, |e| e.teclar(wp.0 as u16, m, msg == WM_KEYUP)).flatten() {
                comando(hwnd, c);
                return LRESULT(0);
            }
        }
        WM_ENDSESSION if wp.0 != 0 => {
            com(hwnd, |e| e.gravar());
        }
        WM_CLOSE => {
            let gravou = com(hwnd, |e| e.encerrar());
            if gravou == Some(false) {
                // fora do empréstimo: a pergunta roda um laço de mensagens próprio
                let r = MessageBoxW(hwnd, w!("Não consegui gravar a página (veja o ilhota.log).\n\nFechar mesmo assim e perder as últimas mudanças?"), w!("Páginas"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2);
                if r != IDYES {
                    return LRESULT(0);
                }
            }
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            let fora = JANELA.with(|j| j.try_borrow_mut().ok().and_then(|mut j| j.take()));
            drop(fora);
            if SOZINHA.get() {
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
