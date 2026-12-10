//! Janela "Conexões" (Windows): lista e formulário das conexões SSH. Uma só
//! instância; o desenho está em `desenho.rs` e a gravação em `salvar_form`.

use super::cofre::{apagar_conexao, Cofre, MemCofre, WinCofre};
use super::conectar::{args_citados, conectar, rdp_args};
use super::desenho::*;
use super::modelo::{arquivo, carregar, carregar_de, ordenar, Auth, Conexao};
use crate::render::{Color, Rect, Renderer};
use std::cell::RefCell;
use std::path::PathBuf;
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
const LARGURA: f32 = 760.0;
const ALTURA: f32 = 560.0;

struct Estado {
    hwnd: HWND,
    r: Renderer,
    pal: Pal,
    s: f32,
    v: Vista,
    hits: Vec<(Rect, Acao)>,
    hover: Option<Acao>,
    cofre: Box<dyn Cofre>,
    path: PathBuf,
    /// Primeira metade de um emoji (WM_CHAR chega em duas partes).
    alta: Option<u16>,
}

/// O que fazer fora do empréstimo do estado (janelas do Windows rodam laço próprio).
enum Efeito {
    Nada,
    Conectar(String),
    EscolherChave,
}

thread_local! {
    static JANELA: RefCell<Option<(isize, Rc<RefCell<Estado>>)>> = const { RefCell::new(None) };
}

fn com<R>(hwnd: HWND, f: impl FnOnce(&mut Estado) -> R) -> Option<R> {
    let rc = JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().filter(|(h, _)| *h == hwnd.0 as isize).map(|(_, e)| e.clone())))?;
    let mut g = rc.try_borrow_mut().ok()?;
    Some(f(&mut g))
}

impl Estado {
    fn invalidar(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn desenhar(&mut self) {
        let max = max_rolagem(&self.v, self.s, self.r.height as f32);
        self.v.rolagem = self.v.rolagem.clamp(0.0, max);
        self.hits = desenhar(&mut self.r, &self.pal, &self.v, self.hover);
    }

    fn acao_em(&self, x: f32, y: f32) -> Option<Acao> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    fn recarregar(&mut self) {
        let id = self.v.sel.and_then(|i| self.v.lista.get(i)).map(|c| c.id.clone());
        let mut l = carregar_de(&self.path);
        ordenar(&mut l);
        self.v.lista = l;
        self.v.sel = id.and_then(|id| self.v.lista.iter().position(|c| c.id == id));
    }

    fn selecionar_id(&mut self, id: &str) {
        self.v.sel = self.v.lista.iter().position(|c| c.id == id);
    }

    fn sel_conexao(&self) -> Option<Conexao> {
        self.v.sel.and_then(|i| self.v.lista.get(i)).cloned()
    }

    fn nova(&mut self) {
        self.v.erro = None;
        self.v.form = Some(Form::novo());
    }

    fn editar(&mut self, i: usize) {
        if let Some(c) = self.v.lista.get(i) {
            self.v.erro = None;
            self.v.form = Some(Form::editar(c, self.cofre.as_ref()));
        }
    }

    fn duplicar(&mut self, i: usize) {
        if let Some(c) = self.v.lista.get(i) {
            self.v.erro = None;
            self.v.form = Some(Form::duplicar(c, self.cofre.as_ref()));
        }
    }

    fn salvar(&mut self) {
        if self.v.form.is_none() {
            return;
        }
        // a lista é relida do disco: o lançador pode ter gravado o `ultimo_uso` desde a última leitura
        let (antes, sel) = (self.v.lista.clone(), self.v.sel);
        self.recarregar();
        let Some(f) = self.v.form.as_ref() else { return };
        let id = f.c.id.clone();
        match salvar_form(f, &mut self.v.lista, self.cofre.as_ref(), &self.path) {
            Ok(()) => {
                self.v.form = None;
                self.v.erro = None;
                self.selecionar_id(&id);
            }
            Err(e) => {
                // ler o disco pode ter falhado (lista vazia): a tela volta à lista que tinha
                self.v.lista = antes;
                self.v.sel = sel;
                self.v.erro = Some(e);
            }
        }
    }

    fn apagar(&mut self, i: usize) {
        let Some(c) = self.v.lista.get(i).cloned() else { return };
        let mut nova = self.v.lista.clone();
        match apagar_conexao(&mut nova, &c.id, self.cofre.as_ref(), &self.path) {
            Ok(()) => {
                self.v.lista = nova;
                self.v.sel = None;
                self.v.erro = None;
            }
            Err(e) => self.v.erro = Some(e),
        }
    }

    /// Clique/ação numa área desenhada.
    fn agir(&mut self, a: Acao) -> Efeito {
        match a {
            Acao::Linha(i) => self.v.sel = Some(i),
            Acao::Nova => self.nova(),
            Acao::Buscar => {}
            Acao::Campo(i) => {
                if let Some(f) = self.v.form.as_mut() {
                    f.ir_para(i);
                }
            }
            Acao::Tipo(t) => {
                if let Some(f) = self.v.form.as_mut() {
                    f.definir_tipo(t);
                    f.ir_para(CAMPO_TIPO);
                }
            }
            Acao::Auth(a) => {
                if let Some(f) = self.v.form.as_mut() {
                    f.c.auth = a;
                    // o campo de frase/segredo pode ter sumido com a troca: foco volta para a autenticação
                    f.ir_para(CAMPO_AUTH);
                }
            }
            Acao::EscolherChave => return Efeito::EscolherChave,
            Acao::Salvar => self.salvar(),
            Acao::Cancelar => {
                self.v.form = None;
                self.v.erro = None;
            }
        }
        self.invalidar();
        Efeito::Nada
    }

    fn rolar_ate_sel(&mut self) {
        if let Some(i) = self.v.sel {
            self.v.rolagem = rolar_para(&self.v, i, self.s, self.r.height as f32);
        }
    }

    /// Setas na lista: anda pela ordem em que as linhas aparecem.
    fn mover_sel(&mut self, delta: i32) {
        let ordem: Vec<usize> = itens(&self.v).into_iter().filter_map(|i| if let Item::Con(c) = i { Some(c) } else { None }).collect();
        if ordem.is_empty() {
            return;
        }
        let pos = self.v.sel.and_then(|s| ordem.iter().position(|&i| i == s));
        let novo = match pos {
            None => if delta > 0 { 0 } else { ordem.len() - 1 },
            Some(p) => (p as i32 + delta).clamp(0, ordem.len() as i32 - 1) as usize,
        };
        self.v.sel = Some(ordem[novo]);
        self.rolar_ate_sel();
    }

    fn caractere(&mut self, ch: u32) {
        // emoji: duas metades (alta, baixa)
        let ch = match ch {
            0xD800..=0xDBFF => {
                self.alta = Some(ch as u16);
                return;
            }
            0xDC00..=0xDFFF => match self.alta.take() {
                Some(a) => 0x10000 + (((a as u32) - 0xD800) << 10) + (ch - 0xDC00),
                None => return,
            },
            c => {
                self.alta = None;
                c
            }
        };
        if let Some(f) = self.v.form.as_mut() {
            let caret = f.caret;
            let mut novo = caret;
            if let Some(t) = f.texto_ativo() {
                crate::edit_char(t, &mut novo, ch);
            }
            f.caret = novo;
        } else if ch == 0x0E {
            self.nova();
        } else if ch >= 0x20 || ch == 0x08 || ch == 0x16 {
            let mut caret = self.v.busca.chars().count();
            crate::edit_char(&mut self.v.busca, &mut caret, ch);
            self.v.rolagem = 0.0;
            // a seleção segue o primeiro resultado
            self.v.sel = filtrar(&self.v.lista, &self.v.busca).first().copied();
        }
        self.invalidar();
    }

    /// WM_KEYDOWN. Devolve (tratou, efeito).
    fn tecla(&mut self, vk: u16) -> (bool, Efeito) {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        if ctrl && vk == b'N' as u16 && self.v.form.is_none() {
            self.nova();
            self.invalidar();
            return (true, Efeito::Nada);
        }
        if self.v.form.is_some() {
            let mut efeito = Efeito::Nada;
            let f = self.v.form.as_mut().unwrap();
            let campo = f.campo;
            match vk {
                v if v == VK_ESCAPE.0 => {
                    self.v.form = None;
                    self.v.erro = None;
                }
                v if v == VK_RETURN.0 => self.salvar(),
                v if v == VK_TAB.0 || v == VK_DOWN.0 || v == VK_UP.0 => f.proximo(if v == VK_UP.0 || (v == VK_TAB.0 && shift) { -1 } else { 1 }),
                v if (v == VK_LEFT.0 || v == VK_RIGHT.0 || v == VK_SPACE.0) && campo == CAMPO_TIPO => {
                    let outro = if f.c.rdp() { "ssh" } else { "rdp" };
                    f.definir_tipo(outro);
                }
                v if (v == VK_LEFT.0 || v == VK_RIGHT.0) && campo == CAMPO_AUTH => {
                    let ordem = [Auth::Senha, Auth::Chave, Auth::Nenhuma];
                    let p = ordem.iter().position(|a| *a == f.c.auth).unwrap_or(0) as i32;
                    f.c.auth = ordem[(p + if v == VK_LEFT.0 { -1 } else { 1 }).clamp(0, 2) as usize];
                }
                v if v == VK_LEFT.0 => f.caret = f.caret.saturating_sub(1),
                v if v == VK_RIGHT.0 => {
                    let n = f.texto_ativo().map(|t| t.chars().count()).unwrap_or(0);
                    f.caret = (f.caret + 1).min(n);
                }
                v if v == VK_HOME.0 => f.caret = 0,
                v if v == VK_END.0 => f.caret = f.texto_ativo().map(|t| t.chars().count()).unwrap_or(0),
                v if v == VK_DELETE.0 => {
                    let caret = f.caret;
                    if let Some(t) = f.texto_ativo() {
                        let mut c: Vec<char> = t.chars().collect();
                        if caret < c.len() {
                            c.remove(caret);
                            *t = c.into_iter().collect();
                        }
                    }
                }
                v if v == VK_SPACE.0 && campo == CAMPO_AUTH => {}
                v if v == VK_F4.0 && campo == CAMPO_SEGREDO && f.c.auth == Auth::Chave => efeito = Efeito::EscolherChave,
                _ => return (false, Efeito::Nada),
            }
            self.invalidar();
            return (true, efeito);
        }
        match vk {
            v if v == VK_ESCAPE.0 => {
                if !self.v.busca.is_empty() {
                    self.v.busca.clear();
                    self.v.rolagem = 0.0;
                    self.invalidar();
                    return (true, Efeito::Nada);
                }
                (false, Efeito::Nada)
            }
            v if v == VK_RETURN.0 => match self.sel_conexao() {
                Some(c) => (true, Efeito::Conectar(c.id)),
                None => (true, Efeito::Nada),
            },
            v if v == VK_DOWN.0 || v == VK_UP.0 => {
                self.mover_sel(if v == VK_DOWN.0 { 1 } else { -1 });
                self.invalidar();
                (true, Efeito::Nada)
            }
            _ => (false, Efeito::Nada),
        }
    }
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
        let mut lista = carregar();
        ordenar(&mut lista);
        let v = Vista { lista, busca: String::new(), sel: None, form: None, erro: None, rolagem: 0.0 };
        let e = Estado { hwnd, r, pal, s, v, hits: Vec::new(), hover: None, cofre: Box::new(WinCofre), path: arquivo(), alta: None };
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
                com(hwnd, |e| {
                    if let Some(f) = e.v.form.as_mut() {
                        f.texto[CAMPO_SEGREDO] = p;
                        f.ir_para(CAMPO_SEGREDO);
                    }
                    e.invalidar();
                });
            }
        }
        Efeito::Conectar(id) => {
            let res = conectar(&id);
            com(hwnd, |e| {
                match res {
                    Ok(()) => {
                        e.v.erro = None;
                        e.recarregar(); // "há X" e a ordem mudam
                    }
                    Err(m) => e.v.erro = Some(m),
                }
                e.invalidar();
            });
        }
    }
}

fn menu_contexto(hwnd: HWND, x: f32, y: f32) {
    let Some(i) = com(hwnd, |e| {
        let a = e.acao_em(x, y);
        if let Some(Acao::Linha(i)) = a {
            e.v.sel = Some(i);
            e.invalidar();
            Some(i)
        } else {
            None
        }
    })
    .flatten() else {
        return;
    };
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
                    e.invalidar();
                });
            }
            3 => {
                com(hwnd, |e| {
                    e.duplicar(i);
                    e.invalidar();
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
                        e.invalidar();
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
            com(hwnd, |e| {
                e.desenhar();
                let _ = e.r.present_dc(hdc);
            });
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            com(hwnd, |e| {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let _ = e.r.resize((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
                e.invalidar();
            });
        }
        WM_GETMINMAXINFO => {
            let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: (560.0 * s) as i32, y: (440.0 * s) as i32 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            com(hwnd, |e| {
                e.s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
                e.r.set_scale(e.s);
                e.invalidar();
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
            if com(hwnd, |e| e.v.form.is_none()).unwrap_or(false) {
                menu_contexto(hwnd, x, y);
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            com(hwnd, |e| {
                let a = e.acao_em(x, y);
                if a != e.hover {
                    e.hover = a;
                    e.invalidar();
                }
            });
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut tme);
        }
        WM_MOUSELEAVE => {
            com(hwnd, |e| {
                if e.hover.take().is_some() {
                    e.invalidar();
                }
            });
        }
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32;
            com(hwnd, |e| {
                if e.v.form.is_none() {
                    e.v.rolagem -= d / 120.0 * 64.0 * e.s;
                    e.invalidar();
                }
            });
        }
        WM_CHAR => {
            com(hwnd, |e| e.caractere(wp.0 as u32));
        }
        WM_KEYDOWN => {
            if let Some((true, ef)) = com(hwnd, |e| e.tecla(wp.0 as u16)) {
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

/// Dados falsos das imagens de teste: nada vem do arquivo nem do cofre do usuário.
fn dados_falsos() -> (Vec<Conexao>, MemCofre) {
    let agora = super::modelo::agora();
    let mk = |id: &str, nome: &str, grupo: &str, host: &str, porta: u16, usuario: &str, uso: i64| Conexao {
        id: id.into(),
        tipo: "ssh".into(),
        nome: nome.into(),
        grupo: grupo.into(),
        host: host.into(),
        porta,
        usuario: usuario.into(),
        auth: Auth::Senha,
        chave: String::new(),
        obs: "Servidor de aplicação".into(),
        ultimo_uso: uso,
    };
    let mut lista = vec![
        mk("demo-matriz", "Matriz · Fafa", "Cliente Fafa", "200.14.141.7", 22, "fafa", agora - 2 * 3600 - 30),
        mk("demo-filial", "Filial São Paulo", "Cliente Fafa", "10.20.0.5", 2222, "root", agora - 3 * 86_400 - 60),
        mk("demo-vps", "VPS pessoal", "", "meu-vps.exemplo.net", 22, "admin", 0),
    ];
    ordenar(&mut lista);
    let cofre = MemCofre::default();
    let _ = cofre.gravar("demo-matriz", "senha-falsa-de-teste");
    (lista, cofre)
}

/// `--conexoes-snapshot <pasta>`: `70-conexoes.png` e `71-conexao-editar.png`,
/// sem janela, com dados falsos (não lê o conexoes.toml nem o cofre do usuário).
pub fn snapshot(dir: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let s = 1.5;
    let (lista, cofre) = dados_falsos();
    let mut r = Renderer::new((LARGURA * s) as i32, (ALTURA * s) as i32, s, "Segoe UI Variable Text").map_err(|e| format!("{e:?}"))?;
    let pal = Pal::new(crate::ui::COR_DESTAQUE_PADRAO);
    let sel = lista.iter().position(|c| c.id == "demo-matriz");
    let mut v = Vista { lista, busca: String::new(), sel, form: None, erro: None, rolagem: 0.0 };
    // cada quadro termina no save_png; o primeiro aquece as fontes
    for _ in 0..2 {
        desenhar(&mut r, &pal, &v, None);
        r.save_png(&format!("{dir}/70-conexoes.png")).map_err(|e| format!("{e:?}"))?;
    }

    let c = v.lista.iter().find(|c| c.id == "demo-matriz").cloned().ok_or("sem dados")?;
    let mut f = Form::editar(&c, &cofre);
    f.ir_para(CAMPO_SEGREDO);
    v.form = Some(f);
    for _ in 0..2 {
        desenhar(&mut r, &pal, &v, None);
        r.save_png(&format!("{dir}/71-conexao-editar.png")).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}
