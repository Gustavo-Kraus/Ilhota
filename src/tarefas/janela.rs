//! Janela do gerenciador de tarefas: barra de título própria com a busca, abas,
//! barra de estado e a execução dos `Efeito`s das páginas. Uma só instância; os
//! dados vêm da thread de `coleta.rs` (que para quando a janela fecha).

use super::ajustes::{self, Ajustes, INTERVALOS};
use super::base::*;
pub(super) use super::casca::ICONE;
use super::casca::{area_busca, botoes_janela, dados_falsos, desenhar, Casca, ALTURA, LARGURA, MIN_A, MIN_L, TITULO_H};
use super::coleta::Coleta;
use super::gravacao::{self, Gravador};
use super::pagina::{Dados, Efeito, ItemMenu, Pagina, AVISAR, WM_PAGINA};
use super::{monitor, paginas};
use crate::render::{Color, Renderer};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Fora do windows-rs (feature de controles que não usamos).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// A thread de coleta avisa que há amostra nova.
const WM_AMOSTRA: u32 = WM_APP + 1;
struct Janela {
    hwnd: HWND,
    ui: Ui,
    casca: Casca,
    coleta: Coleta,
    gravador: Gravador,
    /// Barra de rolagem sendo arrastada.
    arrasto: Option<Id>,
    /// Onde o botão do mouse desceu: os botões da janela só agem se soltar no mesmo.
    apertado: Option<Id>,
}

thread_local! {
    static JANELA: RefCell<Option<(isize, Rc<RefCell<Janela>>)>> = const { RefCell::new(None) };
}

fn com<R>(hwnd: HWND, f: impl FnOnce(&mut Janela) -> R) -> Option<R> {
    let rc = JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().filter(|(h, _)| *h == hwnd.0 as isize).map(|(_, e)| e.clone())))?;
    let mut g = rc.try_borrow_mut().ok()?;
    Some(f(&mut g))
}

/// Entrega algo à página da aba atual; devolve (aba, resposta).
fn na_pagina<R>(hwnd: HWND, f: impl FnOnce(&mut dyn Pagina, &Dados) -> R) -> Option<(usize, R)> {
    com(hwnd, |j| {
        let c = &mut j.casca;
        (c.aba, f(c.paginas[c.aba].as_mut(), &c.dados))
    })
}

impl Janela {
    fn invalidar(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn receber(&mut self) {
        let Some(a) = self.coleta.ultima.lock().ok().and_then(|mut s| s.take()) else { return };
        for (chave, i) in a.icones {
            self.ui.por_icone(&chave, i);
        }
        if !self.casca.receber(a.procs, a.tot, &mut self.gravador) {
            return;
        }
        // minimizada não redesenha
        if !unsafe { IsIconic(self.hwnd) }.as_bool() {
            self.invalidar();
        }
    }

    /// Leva as opções de `dados.ajustes` para a janela, a coleta e as páginas.
    fn aplicar_ajustes(&mut self) {
        let a = self.casca.dados.ajustes.clone();
        self.casca.dados.intervalo_ms = a.intervalo_ms;
        self.casca.fixada = a.sempre_no_topo;
        self.coleta.intervalo_ms.store(a.intervalo_ms, Ordering::Relaxed);
        for p in &mut self.casca.paginas {
            p.aplicar_ajustes(&a);
        }
    }

    /// Texto digitado vai para a busca da página (se ela tiver).
    fn caractere(&mut self, ch: u32) {
        if self.casca.caractere(ch) {
            self.invalidar();
        }
    }

    /// WM_KEYDOWN. `None` = não tratou.
    fn tecla(&mut self, vk: u16) -> Option<Efeito> {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        self.casca.tecla(vk, ctrl, shift)
    }
}

/// Menu no ponteiro; devolve o item escolhido. Chamar fora do empréstimo.
fn menu(hwnd: HWND, itens: &[ItemMenu]) -> Option<u32> {
    if itens.is_empty() {
        return None;
    }
    unsafe {
        let _ = UpdateWindow(hwnd);
        let m = CreatePopupMenu().ok()?;
        for (k, i) in itens.iter().enumerate() {
            let mut f = if i.texto.is_empty() { MF_SEPARATOR } else { MF_STRING };
            if i.marcado {
                f |= MF_CHECKED;
            }
            if !i.ativo {
                f |= MF_GRAYED;
            }
            // posição+1: o 0 é "nada escolhido"
            let _ = AppendMenuW(m, f, k + 1, &HSTRING::from(i.texto.as_str()));
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let cmd = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_LEFTBUTTON).0, pt.x, pt.y, hwnd, None).0 as usize;
        let _ = DestroyMenu(m);
        itens.get(cmd.checked_sub(1)?).map(|i| i.id)
    }
}

/// Executa o que a página pediu. Menu, pergunta e ação rodam fora do empréstimo
/// (os dois primeiros têm laço de mensagens próprio).
fn aplicar(hwnd: HWND, origem: usize, ef: Efeito) {
    match ef {
        Efeito::Nada => {}
        Efeito::Menu(itens) => {
            if let Some(id) = menu(hwnd, &itens) {
                if let Some(ef) = com(hwnd, |j| j.casca.paginas[origem].escolher(id, &j.casca.dados)) {
                    aplicar(hwnd, origem, ef);
                }
                lembrar(hwnd, origem);
            }
        }
        Efeito::Confirmar { titulo, texto, codigo } => {
            let r = unsafe { MessageBoxW(hwnd, &HSTRING::from(texto), &HSTRING::from(titulo), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) };
            if r == IDYES {
                if let Some(ef) = com(hwnd, |j| j.casca.paginas[origem].confirmado(codigo, &j.casca.dados)) {
                    aplicar(hwnd, origem, ef);
                }
            }
        }
        Efeito::Executar { codigo, acao } => {
            let erro = acao();
            com(hwnd, |j| j.casca.paginas[origem].concluido(codigo, erro));
        }
        Efeito::Ajustar(f) => ajustar(hwnd, f),
        Efeito::Aba(i) => {
            com(hwnd, |j| j.casca.ir_para(i));
        }
        Efeito::Abrir { aba, item } => {
            com(hwnd, |j| {
                j.casca.ir_para(aba);
                j.casca.paginas[j.casca.aba].receber(item, &j.casca.dados);
            });
        }
        Efeito::SelecionarPid(pid) => {
            com(hwnd, |j| {
                j.casca.ir_para(paginas::PROCESSOS);
                j.casca.paginas[paginas::PROCESSOS].selecionar_pid(pid, &j.casca.dados);
            });
        }
    }
    com(hwnd, |j| j.invalidar());
}

/// Grava a mudança nas opções e aplica na janela.
fn ajustar(hwnd: HWND, f: impl FnOnce(&mut Ajustes)) {
    let a = ajustes::mudar(&ajustes::pasta(), f);
    com(hwnd, |j| {
        let antes = std::mem::replace(&mut j.casca.dados.ajustes, a.clone());
        j.aplicar_ajustes();
        if a.retencao_dias != antes.retencao_dias {
            gravacao::limpar(&gravacao::pasta(), (gravacao::agora() + gravacao::fuso()).div_euclid(86400), a.retencao_dias);
        }
        j.invalidar();
    });
    // fora do empréstimo: os dois mandam mensagens para janelas
    fixar(hwnd, a.sempre_no_topo);
    monitor::aplicar(&a);
}

fn fixar(hwnd: HWND, no_topo: bool) {
    unsafe {
        let _ = SetWindowPos(hwnd, if no_topo { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Depois de um clique: se a página mudou algo que deve continuar assim, grava.
fn lembrar(hwnd: HWND, aba: usize) {
    let Some(Some(novo)) = com(hwnd, |j| {
        let mut a = j.casca.dados.ajustes.clone();
        j.casca.paginas[aba].lembrar(&mut a);
        (a != j.casca.dados.ajustes).then_some(a)
    }) else {
        return;
    };
    ajustar(hwnd, |a| (a.visao, a.ocultar_sistema, a.painel) = (novo.visao, novo.ocultar_sistema, novo.painel));
}

fn clique(hwnd: HWND, x: f32, y: f32, duplo: bool) {
    let Some(id) = com(hwnd, |j| {
        let id = j.ui.id_em(x, y);
        j.casca.buscando = id == Some(Id::Busca) && j.casca.paginas[j.casca.aba].dica_busca().is_some();
        j.apertado = id;
        j.invalidar();
        id
    })
    .flatten() else {
        return;
    };
    match id {
        // os botões da janela agem ao soltar
        Id::Busca | Id::Fixar | Id::Minimizar | Id::Maximizar | Id::Fechar => {}
        Id::Aba(i) => {
            com(hwnd, |j| j.casca.ir_para(i));
        }
        Id::Pausa => {
            com(hwnd, |j| j.casca.pausado = !j.casca.pausado);
        }
        Id::Intervalo => {
            let Some(atual) = com(hwnd, |j| j.casca.dados.intervalo_ms) else { return };
            let itens: Vec<ItemMenu> = INTERVALOS.iter().map(|(ms, n)| ItemMenu { marcado: *ms == atual, ..ItemMenu::novo(*ms as u32, n) }).collect();
            if let Some(ms) = menu(hwnd, &itens) {
                ajustar(hwnd, |a| a.intervalo_ms = ms as u64);
            }
        }
        Id::Barra(_) => {
            com(hwnd, |j| {
                j.arrasto = Some(id);
                j.casca.paginas[j.casca.aba].arrastar(id, x, y);
            });
            unsafe {
                SetCapture(hwnd);
            }
        }
        _ => {
            com(hwnd, |j| {
                j.casca.dados.ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                j.casca.dados.shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            });
            if let Some((aba, ef)) = na_pagina(hwnd, |p, d| if duplo { p.duplo(id, d) } else { p.clicar(id, d) }) {
                lembrar(hwnd, aba);
                aplicar(hwnd, aba, ef);
            }
        }
    }
}

fn botao_da_janela(hwnd: HWND, id: Id) {
    let comando = match id {
        Id::Minimizar => SC_MINIMIZE,
        Id::Maximizar if unsafe { IsZoomed(hwnd) }.as_bool() => SC_RESTORE,
        Id::Maximizar => SC_MAXIMIZE,
        Id::Fechar => SC_CLOSE,
        Id::Fixar => {
            if let Some(v) = com(hwnd, |j| !j.casca.fixada) {
                ajustar(hwnd, |a| a.sempre_no_topo = v);
            }
            return;
        }
        _ => return,
    };
    unsafe {
        let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(comando as usize), LPARAM(0));
    }
}

/// Mostra e foca a janela; abre se ainda não existe.
// a paleta é própria (escura, azul): o destaque escolhido nas configurações não entra aqui
pub fn abrir(_accent: Color) {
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
    if let Err(e) = criar() {
        crate::log(&format!("tarefas: a janela não abriu: {e:?}"));
    }
}

thread_local! {
    static SOZINHA: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `--tarefas`: só o gerenciador, sem a ilha (e sem o mutex dela), para testar.
pub fn rodar() {
    if std::env::var_os("ILHOTA_DIR").is_none() {
        crate::log("tarefas: --tarefas é só para testes e exige ILHOTA_DIR");
        return;
    }
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    SOZINHA.set(true);
    abrir(crate::ui::COR_DESTAQUE_PADRAO);
    if JANELA.with(|j| j.borrow().is_none()) {
        return;
    }
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    monitor::fechar();
}

/// O ícone da Ilhota vira imagem do renderizador, para a barra de título.
fn carregar_icone(r: &mut Renderer) {
    if let Some(i) = crate::icon::hicon(64) {
        r.add_hicon(ICONE, i);
        unsafe {
            let _ = DestroyIcon(i);
        }
    }
}

fn criar() -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let ico = crate::icon::hicon(GetSystemMetrics(SM_CXICON).max(32));
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("IlhotaTarefas"),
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
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, w!("IlhotaTarefas"), w!("Gerenciador de tarefas · Ilhota"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h, None, None, hinst, None)?;
        let escuro = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &escuro as *const _ as _, 4);
        // recalcula a moldura (tira a barra de título; ver WM_NCCALCSIZE)
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);

        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let mut r = match Renderer::new((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1), s, "Segoe UI Variable Text") {
            Ok(r) => r,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };
        carregar_icone(&mut r);
        let coleta = Coleta::iniciar(hwnd.0 as isize, WM_AMOSTRA);
        let admin = windows::Win32::UI::Shell::IsUserAnAdmin().as_bool();
        let salvos = ajustes::ler(&ajustes::pasta());
        let mut casca = Casca::nova(Dados { admin, versao: env!("CARGO_PKG_VERSION"), ajustes: salvos.clone(), ..Default::default() });
        casca.aba = salvos.pagina_inicial;
        gravacao::limpar(&gravacao::pasta(), (gravacao::agora() + gravacao::fuso()).div_euclid(86400), salvos.retencao_dias);
        let mut e = Janela { hwnd, ui: Ui::new(r), casca, coleta, gravador: Default::default(), arrasto: None, apertado: None };
        e.aplicar_ajustes();
        AVISAR.store(hwnd.0 as isize, Ordering::Relaxed);
        JANELA.with(|j| *j.borrow_mut() = Some((hwnd.0 as isize, Rc::new(RefCell::new(e)))));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        fixar(hwnd, salvos.sempre_no_topo);
        monitor::aplicar(&salvos);
    }
    Ok(())
}

/// Espessura da borda de redimensionar (em pixels da janela).
unsafe fn borda(hwnd: HWND) -> i32 {
    let dpi = GetDpiForWindow(hwnd);
    windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CYFRAME, dpi) + windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
}

/// Pede um WM_MOUSELEAVE (ou WM_NCMOUSELEAVE, se `nc`) quando o mouse sair.
unsafe fn vigiar_saida(hwnd: HWND, nc: bool) {
    let flags = if nc { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE };
    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: hwnd, dwHoverTime: 0 };
    let _ = TrackMouseEvent(&mut tme);
}

fn marcar_hover(hwnd: HWND, f: impl FnOnce(&Janela) -> Option<Id>) {
    com(hwnd, |j| {
        let a = f(j);
        if a != j.ui.hover {
            j.ui.hover = a;
            j.invalidar();
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    // NCHITTEST e a roda vêm em coordenadas de tela
    let da_tela = || {
        let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
        let _ = ScreenToClient(hwnd, &mut pt);
        (pt.x as f32, pt.y as f32)
    };
    match msg {
        WM_AMOSTRA => {
            com(hwnd, |j| j.receber());
            return LRESULT(0);
        }
        WM_PAGINA => {
            com(hwnd, |j| j.invalidar());
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            com(hwnd, |j| {
                j.ui.r.begin();
                desenhar(&mut j.ui, &mut j.casca);
                let _ = j.ui.r.present_dc(hdc);
            });
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            com(hwnd, |j| {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let _ = j.ui.r.resize((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
                j.casca.maximizada = IsZoomed(hwnd).as_bool();
                j.invalidar();
            });
        }
        WM_NCCALCSIZE if wp.0 != 0 => {
            // sem a barra de título do Windows: a nossa fica no lugar dela
            let params = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
            let top = params.rgrc[0].top;
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            params.rgrc[0].top = top;
            if IsZoomed(hwnd).as_bool() {
                // maximizada, a janela passa da tela pela espessura da borda
                params.rgrc[0].top += borda(hwnd);
            }
            return r;
        }
        WM_NCHITTEST => {
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            if r.0 as u32 != HTCLIENT {
                return r;
            }
            let (x, y) = da_tela();
            if !IsZoomed(hwnd).as_bool() && y < borda(hwnd) as f32 {
                return LRESULT(HTTOP as isize);
            }
            let ht = com(hwnd, |j| {
                let s = j.ui.r.scale;
                let w = j.ui.r.width as f32;
                if y >= TITULO_H * s || area_busca(w, s).contains(x, y) {
                    return HTCLIENT;
                }
                match botoes_janela(w, s).iter().find(|(r, _)| r.contains(x, y)) {
                    // Snap Layouts do Windows 11
                    Some((_, Id::Maximizar)) => HTMAXBUTTON,
                    Some(_) => HTCLIENT,
                    None => HTCAPTION,
                }
            });
            return ht.map_or(r, |h| LRESULT(h as isize));
        }
        // o maximizar é área "não cliente": realce e clique ficam por nossa conta
        WM_NCMOUSEMOVE => {
            let no_max = wp.0 as u32 == HTMAXBUTTON;
            marcar_hover(hwnd, |_| no_max.then_some(Id::Maximizar));
            vigiar_saida(hwnd, true);
        }
        WM_NCMOUSELEAVE => marcar_hover(hwnd, |_| None),
        // o DefWindowProc desenharia o botão antigo por cima e rodaria o próprio laço
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTMAXBUTTON => {
            com(hwnd, |j| j.apertado = Some(Id::Maximizar));
            return LRESULT(0);
        }
        // aperto em outra parte da moldura: esquece o anterior e segue para o DefWindowProc
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            com(hwnd, |j| j.apertado = None);
        }
        WM_NCLBUTTONUP if wp.0 as u32 == HTMAXBUTTON => {
            if com(hwnd, |j| j.apertado.take()).flatten() == Some(Id::Maximizar) {
                botao_da_janela(hwnd, Id::Maximizar);
            }
            return LRESULT(0);
        }
        WM_GETMINMAXINFO => {
            let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: (MIN_L * s) as i32, y: (MIN_A * s) as i32 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            com(hwnd, |j| {
                j.ui.r.set_scale((GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0));
                j.invalidar();
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = xy();
            let _ = SetFocus(hwnd);
            clique(hwnd, x, y, msg == WM_LBUTTONDBLCLK);
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            if com(hwnd, |j| j.arrasto.take()).flatten().is_some() {
                let _ = ReleaseCapture();
            } else if let Some(id) = com(hwnd, |j| j.apertado.take().filter(|a| j.ui.id_em(x, y) == Some(*a))).flatten() {
                botao_da_janela(hwnd, id);
            }
        }
        WM_CAPTURECHANGED => {
            com(hwnd, |j| j.arrasto = None);
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            if let Some(id) = com(hwnd, |j| j.ui.id_em(x, y)).flatten() {
                if let Some((aba, itens)) = na_pagina(hwnd, |p, d| p.menu(id, d)) {
                    com(hwnd, |j| j.invalidar());
                    aplicar(hwnd, aba, Efeito::Menu(itens));
                }
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            com(hwnd, |j| {
                if let Some(id) = j.arrasto {
                    j.casca.paginas[j.casca.aba].arrastar(id, x, y);
                    j.invalidar();
                }
            });
            marcar_hover(hwnd, |j| j.ui.id_em(x, y));
            vigiar_saida(hwnd, false);
        }
        WM_MOUSELEAVE => marcar_hover(hwnd, |_| None),
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32;
            let (x, y) = da_tela();
            com(hwnd, |j| {
                let passo = -d / 120.0 * 90.0 * j.ui.r.scale;
                j.casca.paginas[j.casca.aba].roda(passo, x, y);
                j.invalidar();
            });
        }
        WM_CHAR => {
            com(hwnd, |j| j.caractere(wp.0 as u32));
        }
        WM_KEYDOWN => {
            if let Some((aba, ef)) = com(hwnd, |j| {
                let aba = j.casca.aba;
                j.tecla(wp.0 as u16).map(|ef| (aba, ef))
            })
            .flatten()
            {
                aplicar(hwnd, aba, ef);
                return LRESULT(0);
            }
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            AVISAR.store(0, Ordering::Relaxed);
            // soltar o estado para a thread de coleta e devolve a memória do desenho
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

/// Parte do `--snapshot`: 80 a 82 (Processos, Desempenho e núcleos) e 83 a 89 (as outras abas).
pub fn snapshot(dir: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let s = 1.25;
    let mut r = Renderer::new((LARGURA * s) as i32, (ALTURA * s) as i32, s, "Segoe UI Variable Text").map_err(|e| format!("{e:?}"))?;
    carregar_icone(&mut r);
    let mut ui = Ui::new(r);
    let mut c = Casca::nova(dados_falsos());
    for p in &mut c.paginas {
        p.dados_falsos();
    }
    let outras = ["83-tarefas-servicos", "84-tarefas-inicializacao", "85-tarefas-conexoes", "86-tarefas-historico", "87-tarefas-componentes", "88-tarefas-ajustes", "89-tarefas-sobre"];
    let mut casos = vec![(0, "80-tarefas-processos"), (1, "81-tarefas-desempenho"), (1, "82-tarefas-nucleos")];
    casos.extend(outras.into_iter().enumerate().map(|(i, n)| (i + 2, n)));
    for (aba, nome) in casos {
        c.aba = aba;
        if nome == "82-tarefas-nucleos" {
            let _ = c.paginas[aba].clicar(Id::Botao(1), &c.dados);
        }
        // cada quadro termina no save_png; o primeiro aquece as fontes
        for _ in 0..2 {
            ui.r.begin();
            desenhar(&mut ui, &mut c);
            ui.r.save_png(&format!("{dir}/{nome}.png")).map_err(|e| format!("{e:?}"))?;
        }
    }
    Ok(())
}
