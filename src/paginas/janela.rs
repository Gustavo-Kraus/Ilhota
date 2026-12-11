//! Janela das Páginas. Uma só instância; o texto vive no `Editor` de `modelo.rs`, o
//! desenho é o de `desenho.rs` e a gravação a de `armazem.rs`. `Doc` é a parte sem
//! Win32 (testável); `Estado` é a janela em volta dele.

use super::armazem;
use super::desenho::*;
use super::modelo::{Editor, Mov, Pagina, Pos};
use crate::conexoes::modelo::novo_id;
use crate::render::{Color, Rect, Renderer};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const T_GRAVAR: usize = 1;
const T_PISCA: usize = 2;
/// Grava este tanto depois da última edição.
const GRAVAR_MS: u32 = 800;
/// Depois de uma falha: tenta de novo sem encher o log.
const REPETIR_MS: u32 = 5000;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Comando {
    Mover(Mov, bool),
    /// Seta para cima/baixo, por linha visual.
    Vertical { desce: bool, shift: bool },
    Inicio(bool),
    Fim(bool),
    Enter,
    ApagarAtras,
    ApagarFrente,
    SelecionarTudo,
    Copiar,
    Recortar,
    Colar,
    Desfazer,
    Refazer,
}

/// WM_KEYDOWN → o que fazer. AltGr chega como Ctrl+Alt e é de quem digita: atalho
/// só com Ctrl sem Alt.
fn tecla(vk: u16, ctrl: bool, alt: bool, shift: bool) -> Option<Comando> {
    let atalho = ctrl && !alt;
    Some(match VIRTUAL_KEY(vk) {
        VK_LEFT => Comando::Mover(if atalho { Mov::PalavraEsq } else { Mov::Esq }, shift),
        VK_RIGHT => Comando::Mover(if atalho { Mov::PalavraDir } else { Mov::Dir }, shift),
        VK_UP => Comando::Vertical { desce: false, shift },
        VK_DOWN => Comando::Vertical { desce: true, shift },
        VK_HOME => Comando::Inicio(shift),
        VK_END => Comando::Fim(shift),
        VK_RETURN if !ctrl => Comando::Enter,
        VK_BACK => Comando::ApagarAtras,
        VK_DELETE => Comando::ApagarFrente,
        VIRTUAL_KEY(0x41) if atalho => Comando::SelecionarTudo, // A
        VIRTUAL_KEY(0x43) if atalho => Comando::Copiar,         // C
        VIRTUAL_KEY(0x58) if atalho => Comando::Recortar,       // X
        VIRTUAL_KEY(0x56) if atalho => Comando::Colar,          // V
        VIRTUAL_KEY(0x5A) if atalho && shift => Comando::Refazer, // Shift+Z
        VIRTUAL_KEY(0x5A) if atalho => Comando::Desfazer,       // Z
        VIRTUAL_KEY(0x59) if atalho => Comando::Refazer,        // Y
        _ => return None,
    })
}

struct Doc {
    dir: PathBuf,
    r: Renderer,
    /// A barra lateral; a página aberta vive em `ed`.
    paginas: Vec<Pagina>,
    ed: Editor,
    v: Vista,
    /// A aberta ainda não tem arquivo (só ela pode: saindo vazia, some).
    nova: bool,
    suja: bool,
    /// A última gravação falhou (o log sai uma vez só).
    falhou: bool,
    /// Metade alta de um par UTF-16 esperando a baixa.
    alta: Option<u16>,
}

fn pagina_nova() -> Pagina {
    Pagina { id: novo_id(), ..Default::default() }
}

impl Doc {
    fn novo(dir: PathBuf, r: Renderer) -> Doc {
        let mut paginas = armazem::listar(&dir);
        let nova = paginas.is_empty();
        if nova {
            paginas.push(pagina_nova());
        }
        let ed = Editor::novo(paginas[0].clone());
        Doc { dir, r, paginas, ed, v: Vista::default(), nova, suja: false, falhou: false, alta: None }
    }

    fn vazia(&self) -> bool {
        (0..self.ed.linhas()).all(|l| self.ed.texto(l).is_empty())
    }

    /// Grava a aberta se estiver suja. `false`: não deu, e ela continua suja.
    fn salvar(&mut self) -> bool {
        // página nova só vira arquivo quando tiver texto
        if !self.suja || (self.nova && self.vazia()) {
            self.suja = false;
            return true;
        }
        self.paginas[self.v.atual] = self.ed.pagina.clone();
        if let Err(e) = armazem::salvar(&self.dir, &self.ed.pagina) {
            if !self.falhou {
                crate::log(&format!("paginas: não consegui gravar ({e}); vou tentar de novo"));
            }
            self.falhou = true;
            return false;
        }
        if self.nova {
            let ids: Vec<String> = self.paginas.iter().map(|p| p.id.clone()).collect();
            // sem o índice a página ainda abre (vai para o fim da lista): não segura a gravação
            if let Err(e) = armazem::salvar_indice(&self.dir, &ids) {
                crate::log(&format!("paginas: não consegui gravar o índice ({e})"));
            }
        }
        (self.nova, self.suja, self.falhou) = (false, false, false);
        true
    }

    fn mostrar(&mut self, i: usize) {
        self.ed = Editor::novo(self.paginas[i].clone());
        self.v.atual = i;
        self.v.rolagem = 0.0;
        self.v.fim_de_linha = false;
        self.v.x_desejado = None;
        self.alta = None;
    }

    // shortcut: sem gravar não troca de página (e o desfazer não sobrevive à troca)
    fn abrir_pagina(&mut self, mut i: usize) {
        if i == self.v.atual || i >= self.paginas.len() || !self.salvar() {
            return;
        }
        if self.nova {
            // saiu vazia: nunca teve arquivo, sai da lista
            self.paginas.remove(self.v.atual);
            i -= usize::from(i > self.v.atual);
            self.nova = false;
        }
        self.mostrar(i);
    }

    fn nova_pagina(&mut self) {
        if self.nova && self.vazia() {
            self.ed.ir_para(Pos { linha: 0, car: 0 }, false);
            return;
        }
        if !self.salvar() {
            return;
        }
        self.paginas.push(pagina_nova());
        self.nova = true;
        self.mostrar(self.paginas.len() - 1);
        self.v.rolagem_lista = rolagem_lista_max(&self.r, self.paginas.len());
    }

    fn editado(&mut self) {
        self.suja = true;
        self.v.x_desejado = None;
        self.v.fim_de_linha = false;
    }

    /// A rolagem acompanha o cursor.
    fn seguir(&mut self) {
        self.v.rolagem = rolar_para_cursor(&mut self.r, &self.ed, &mut self.v);
    }

    /// Aplica o destino que o desenho calculou.
    fn ir(&mut self, (p, depois): (Pos, bool), selecionando: bool) {
        self.ed.ir_para(p, selecionando);
        self.v.fim_de_linha = depois;
    }

    /// WM_CHAR (uma unidade UTF-16). `true` se o texto mudou.
    fn digitar(&mut self, u: u16) -> bool {
        let alta = self.alta.take();
        let c = match u {
            0xD800..=0xDBFF => {
                self.alta = Some(u);
                None
            }
            0xDC00..=0xDFFF => alta.and_then(|h| char::decode_utf16([h, u]).next()?.ok()),
            _ => char::from_u32(u.into()),
        };
        // Enter, Backspace, Tab, Esc e Ctrl+letra chegam aqui como controle: são do WM_KEYDOWN
        let Some(c) = c.filter(|c| !c.is_control()) else { return false };
        self.ed.inserir(c.encode_utf8(&mut [0; 4]));
        self.editado();
        self.seguir();
        true
    }

    fn colar(&mut self, texto: &str) {
        self.ed.inserir(texto);
        self.editado();
        self.seguir();
    }

    /// Teclas, menos a área de transferência (que é da janela). `true` se o texto mudou.
    fn executar(&mut self, c: Comando) -> bool {
        let mut editou = false;
        match c {
            Comando::Mover(m, shift) => {
                self.ed.mover(m, shift);
                self.v.x_desejado = None;
                self.v.fim_de_linha = false;
            }
            Comando::Vertical { desce, shift } => {
                let p = cima_baixo(&mut self.r, &self.ed, &mut self.v, desce);
                self.ir(p, shift);
            }
            Comando::Inicio(shift) => {
                let p = inicio_linha(&mut self.r, &self.ed, &mut self.v);
                self.ir(p, shift);
            }
            Comando::Fim(shift) => {
                let p = fim_linha(&mut self.r, &self.ed, &mut self.v);
                self.ir(p, shift);
            }
            Comando::SelecionarTudo => {
                self.ed.selecionar_tudo();
                self.v.x_desejado = None;
                self.v.fim_de_linha = false;
            }
            Comando::Enter => {
                self.ed.enter();
                editou = true;
            }
            Comando::ApagarAtras => {
                self.ed.apagar_atras();
                editou = true;
            }
            Comando::ApagarFrente => {
                self.ed.apagar_frente();
                editou = true;
            }
            Comando::Desfazer => editou = self.ed.desfazer(),
            Comando::Refazer => editou = self.ed.refazer(),
            Comando::Copiar | Comando::Recortar | Comando::Colar => return false,
        }
        if editou {
            self.editado();
        }
        self.seguir();
        editou
    }

    /// Roda do mouse em `x`; `passos` positivo = para cima.
    fn rodar_roda(&mut self, x: f32, passos: f32) {
        let s = self.r.scale;
        let d = passos * 90.0 * s;
        if x < LATERAL * s {
            let max = rolagem_lista_max(&self.r, self.paginas.len());
            self.v.rolagem_lista = (self.v.rolagem_lista - d).clamp(0.0, max);
        } else {
            let max = rolagem_max(&mut self.r, &self.ed, &mut self.v);
            self.v.rolagem = (self.v.rolagem - d).clamp(0.0, max);
        }
    }
}

struct Estado {
    hwnd: HWND,
    destaque: Color,
    d: Doc,
    hits: Vec<(Rect, Acao)>,
    hover: Option<Acao>,
    /// Botão apertado na página: último ponto visto do arrasto.
    arrasto: Option<(f32, f32)>,
    foco: bool,
}

thread_local! {
    static JANELA: RefCell<Option<(isize, Rc<RefCell<Estado>>)>> = const { RefCell::new(None) };
    /// Aberta por `--paginas`: fechar a janela encerra o processo.
    static SOZINHA: Cell<bool> = const { Cell::new(false) };
}

fn com<R>(hwnd: HWND, f: impl FnOnce(&mut Estado) -> R) -> Option<R> {
    let rc = JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().filter(|(h, _)| *h == hwnd.0 as isize).map(|(_, e)| e.clone())))?;
    let mut g = rc.try_borrow_mut().ok()?;
    Some(f(&mut g))
}

fn aberta() -> Option<HWND> {
    JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().map(|(h, _)| HWND(*h as _))))
}

impl Estado {
    fn invalidar(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn desenhar(&mut self) {
        let d = &mut self.d;
        self.hits = desenhar(&mut d.r, self.destaque, &d.paginas, &d.ed, &mut d.v, self.hover);
        // o cursor do sistema (escondido) acompanha: o painel Win+. e o IME abrem nele
        if self.foco {
            let fim = d.v.fim_de_linha;
            let c = rect_cursor(&mut d.r, &d.ed, &mut d.v, d.ed.cursor, fim);
            unsafe {
                let _ = SetCaretPos(c.x as i32, c.y as i32);
            }
        }
    }

    fn acao_em(&self, x: f32, y: f32) -> Option<Acao> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    /// Acende o cursor e recomeça a piscada (só com foco).
    fn acender(&mut self) {
        self.d.v.cursor_visivel = self.foco;
        let t = unsafe { GetCaretBlinkTime() };
        // INFINITE = o usuário desligou a piscada: fica aceso
        if self.foco && t != 0 && t != u32::MAX {
            unsafe { SetTimer(self.hwnd, T_PISCA, t, None) };
        }
    }

    /// Depois de uma tecla ou clique.
    fn mudou(&mut self, editou: bool) {
        if editou {
            unsafe { SetTimer(self.hwnd, T_GRAVAR, GRAVAR_MS, None) };
        }
        self.acender();
        self.invalidar();
    }

    fn gravar(&mut self) -> bool {
        let ok = self.d.salvar();
        unsafe {
            if ok {
                let _ = KillTimer(self.hwnd, T_GRAVAR);
            } else {
                SetTimer(self.hwnd, T_GRAVAR, REPETIR_MS, None);
            }
        }
        ok
    }

    /// Botão apertado. `true`: começou um arrasto (capturar o mouse fora do empréstimo).
    fn apertar(&mut self, x: f32, y: f32, shift: bool) -> bool {
        match self.acao_em(x, y) {
            Some(Acao::Texto) => {
                let p = pos_em(&mut self.d.r, &self.d.ed, &mut self.d.v, x, y);
                // sem rolar aqui: a página fugiria de baixo do mouse e viraria seleção
                self.d.ir(p, shift);
                self.arrasto = Some((x, y));
            }
            Some(a) => {
                self.gravar();
                match a {
                    Acao::Pagina(i) => self.d.abrir_pagina(i),
                    _ => self.d.nova_pagina(),
                }
                self.hover = None;
            }
            None => return false,
        }
        self.mudou(false);
        self.arrasto.is_some()
    }

    fn mexer(&mut self, x: f32, y: f32) {
        if let Some(antes) = self.arrasto {
            if antes != (x, y) {
                self.arrasto = Some((x, y));
                let p = pos_em(&mut self.d.r, &self.d.ed, &mut self.d.v, x, y);
                self.d.ir(p, true);
                // shortcut: só rola enquanto o mouse mexe; timer de rolagem se fizer falta
                self.d.seguir();
                self.mudou(false);
            }
            return;
        }
        let a = self.acao_em(x, y);
        if a != self.hover {
            self.hover = a;
            self.invalidar();
        }
    }
}

/// Mostra e foca a janela; abre se ainda não existe. Chamar na thread principal.
pub fn abrir(accent: Color) {
    if let Some(hwnd) = aberta() {
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    if let Err(e) = criar(accent) {
        crate::log(&format!("paginas: a janela não abriu: {e:?}"));
    }
}

/// Grava o que estiver pendente. O app sai por `TerminateProcess` e esta janela não
/// recebe `WM_CLOSE`: a principal chama isto antes de morrer.
pub fn salvar_tudo() {
    if let Some(hwnd) = aberta() {
        com(hwnd, |e| e.gravar());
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
    abrir(crate::ui::COR_DESTAQUE_PADRAO);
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

fn criar(accent: Color) -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let ico = crate::icon::hicon(GetSystemMetrics(SM_CXICON).max(32));
        let wc = WNDCLASSW {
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
        let escuro = BOOL(0);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &escuro as *const _ as _, 4);
        let legenda: u32 = 0x00F3F6F7; // #F7F6F3 em BGR
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &legenda as *const _ as _, 4);

        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let r = Renderer::new((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1), s, "Segoe UI Variable Text")?;
        let d = Doc::novo(armazem::pasta(), r);
        let e = Estado { hwnd, destaque: accent, d, hits: Vec::new(), hover: None, arrasto: None, foco: false };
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
                    e.d.colar(&t);
                    e.mudou(true);
                });
            }
        }
        Comando::Copiar | Comando::Recortar => {
            let Some(t) = com(hwnd, |e| e.d.ed.texto_selecionado()).filter(|t| !t.is_empty()) else { return };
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

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    let apertada = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            com(hwnd, |e| {
                e.desenhar();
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
                e.invalidar();
            });
        }
        WM_GETMINMAXINFO => {
            let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: (640.0 * s) as i32, y: (400.0 * s) as i32 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            com(hwnd, |e| {
                e.d.r.set_scale((GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0));
                e.invalidar();
            });
            return LRESULT(0);
        }
        WM_SETFOCUS => {
            com(hwnd, |e| {
                e.foco = true;
                let _ = CreateCaret(hwnd, HBITMAP::default(), 1, (20.0 * e.d.r.scale) as i32);
                e.acender();
                e.invalidar();
            });
        }
        WM_KILLFOCUS => {
            com(hwnd, |e| {
                e.foco = false;
                e.arrasto = None;
                let _ = DestroyCaret();
                let _ = KillTimer(hwnd, T_PISCA);
                e.d.v.cursor_visivel = false;
                e.gravar();
                e.invalidar();
            });
        }
        WM_TIMER => {
            com(hwnd, |e| match wp.0 {
                T_GRAVAR => {
                    e.gravar();
                }
                T_PISCA => {
                    e.d.v.cursor_visivel = !e.d.v.cursor_visivel;
                    e.invalidar();
                }
                _ => {}
            });
            return LRESULT(0);
        }
        WM_SETCURSOR if (lp.0 & 0xffff) as u32 == HTCLIENT => {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let _ = ScreenToClient(hwnd, &mut p);
            if let Some(texto) = com(hwnd, |e| e.arrasto.is_some() || p.x as f32 >= LATERAL * e.d.r.scale) {
                if let Ok(c) = LoadCursorW(None, if texto { IDC_IBEAM } else { IDC_ARROW }) {
                    SetCursor(c);
                    return LRESULT(1);
                }
            }
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy();
            let _ = SetFocus(hwnd);
            let shift = apertada(VK_SHIFT);
            if com(hwnd, |e| e.apertar(x, y, shift)) == Some(true) {
                SetCapture(hwnd);
            }
        }
        WM_LBUTTONUP => {
            com(hwnd, |e| e.arrasto = None);
            // não depende de `arrasto` (o KILLFOCUS o zera no meio de um arrasto); fora do
            // empréstimo, porque soltar manda WM_CAPTURECHANGED na hora
            if GetCapture() == hwnd {
                let _ = ReleaseCapture();
            }
        }
        WM_CAPTURECHANGED => {
            com(hwnd, |e| e.arrasto = None);
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            com(hwnd, |e| e.mexer(x, y));
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut tme);
        }
        // WM_MOUSELEAVE (fora do windows-rs)
        0x02A3 => {
            com(hwnd, |e| {
                if e.hover.take().is_some() {
                    e.invalidar();
                }
            });
        }
        WM_MOUSEWHEEL => {
            let passos = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32 / 120.0;
            // a roda vem em coordenadas de tela
            let (x, y) = xy();
            let mut p = POINT { x: x as i32, y: y as i32 };
            let _ = ScreenToClient(hwnd, &mut p);
            com(hwnd, |e| {
                e.d.rodar_roda(p.x as f32, passos);
                e.invalidar();
            });
        }
        WM_CHAR => {
            com(hwnd, |e| {
                if e.d.digitar(wp.0 as u16) {
                    e.mudou(true);
                }
            });
            return LRESULT(0);
        }
        // nunca chamar ToUnicode aqui: estraga as teclas mortas (´ ~ ^)
        WM_KEYDOWN => {
            if let Some(c) = tecla(wp.0 as u16, apertada(VK_CONTROL), apertada(VK_MENU), apertada(VK_SHIFT)) {
                comando(hwnd, c);
                return LRESULT(0);
            }
        }
        WM_ENDSESSION if wp.0 != 0 => {
            com(hwnd, |e| e.gravar());
        }
        WM_CLOSE => {
            if com(hwnd, |e| e.gravar()) == Some(false) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

    fn renderer() -> Renderer {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Renderer::new(LARGURA as i32, ALTURA as i32, 1.0, "Segoe UI Variable Text").unwrap()
    }

    struct Tmp(PathBuf);

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn tmp() -> Tmp {
        Tmp(std::env::temp_dir().join(format!("ilhota-paginas-janela-{}", novo_id())))
    }

    fn escrever(d: &mut Doc, s: &str) {
        for u in s.encode_utf16() {
            d.digitar(u);
        }
    }

    #[test]
    fn altgr_nao_e_atalho() {
        // AltGr+Q chega como Ctrl+Alt
        assert_eq!(tecla(b'Q' as u16, true, true, false), None);
        assert_eq!(tecla(b'Z' as u16, true, true, false), None);
        assert_eq!(tecla(b'Z' as u16, true, false, false), Some(Comando::Desfazer));
        assert_eq!(tecla(b'Z' as u16, false, false, false), None);
        assert_eq!(tecla(b'Z' as u16, true, false, true), Some(Comando::Refazer));
        assert_eq!(tecla(b'Z' as u16, true, true, true), None);
        assert_eq!(tecla(VK_LEFT.0, true, false, true), Some(Comando::Mover(Mov::PalavraEsq, true)));
        assert_eq!(tecla(VK_RETURN.0, false, false, false), Some(Comando::Enter));
        assert_eq!(tecla(VK_RETURN.0, true, false, false), None);
        assert_eq!(tecla(VK_ESCAPE.0, false, false, false), None);
    }

    #[test]
    fn pagina_nova_so_vira_arquivo_com_texto() {
        let t = tmp();
        let mut d = Doc::novo(t.0.clone(), renderer());
        // controles não entram nem sujam, e Enter/apagar em página vazia não criam arquivo
        for u in [0x08, 0x0D, 0x0A, 0x09, 0x1B, 0x16, 0x7F] {
            assert!(!d.digitar(u));
        }
        d.executar(Comando::ApagarAtras);
        assert!(d.salvar() && !t.0.exists());
        d.nova_pagina();
        assert_eq!(d.paginas.len(), 1);

        // emoji em duas metades; a metade solta é ignorada
        escrever(&mut d, "ação 😀");
        assert!(!d.digitar(0xDE00));
        d.executar(Comando::Enter);
        escrever(&mut d, "corpo");
        assert!(d.salvar() && !d.suja);
        assert_eq!(armazem::listar(&t.0), vec![d.ed.pagina.clone()]);

        // outra nova, abandonada vazia, some da lista e não vira arquivo
        d.nova_pagina();
        assert_eq!((d.paginas.len(), d.v.atual), (2, 1));
        d.abrir_pagina(0);
        assert_eq!((d.paginas.len(), d.v.atual, d.ed.texto(0)), (1, 0, "ação 😀"));
        d.abrir_pagina(7);

        // com texto, entra no índice depois da primeira e reabre
        d.nova_pagina();
        escrever(&mut d, "dois");
        d.abrir_pagina(0);
        let d2 = Doc::novo(t.0.clone(), renderer());
        let titulos: Vec<&str> = d2.paginas.iter().map(|p| p.titulo.as_str()).collect();
        assert_eq!(titulos, ["ação 😀", "dois"]);
        assert_eq!(d2.ed.texto(1), "corpo");
        assert!(!d2.nova);
    }

    #[test]
    fn falha_ao_gravar_mantem_suja_e_nao_troca_de_pagina() {
        let t = tmp();
        // um arquivo no lugar da pasta: gravar falha
        std::fs::write(&t.0, "x").unwrap();
        let mut d = Doc::novo(t.0.clone(), renderer());
        escrever(&mut d, "não perder");
        assert!(!d.salvar() && d.suja);
        d.nova_pagina();
        assert_eq!((d.paginas.len(), d.ed.texto(0)), (1, "não perder"));
        std::fs::remove_file(&t.0).unwrap();
        assert!(d.salvar() && !d.suja);
        assert_eq!(armazem::listar(&t.0)[0].titulo, "não perder");
    }
}
