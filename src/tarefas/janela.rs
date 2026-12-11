//! Janela do gerenciador de tarefas. Uma só instância; os dados vêm da thread de
//! `coleta.rs` (que para quando a janela fecha) e o desenho é o de `desenho.rs`.

use super::coleta::{encerrar, Coleta, Proc, Totais};
use super::desenho::*;
use crate::conexoes::desenho::Pal;
use crate::render::{Color, Rect, Renderer};
use std::cell::RefCell;
use std::rc::Rc;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Fora do windows-rs (feature de controles que não usamos).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// A thread de coleta avisa que há amostra nova.
const WM_AMOSTRA: u32 = WM_APP + 1;
const LARGURA: f32 = 900.0;
const ALTURA: f32 = 600.0;

struct Estado {
    hwnd: HWND,
    r: Renderer,
    pal: Pal,
    s: f32,
    v: Vista,
    hits: Vec<(Rect, Acao)>,
    hover: Option<Acao>,
    /// As linhas que estão na tela: o clique vale para elas, mesmo que uma
    /// amostra nova já tenha reordenado a lista.
    pintadas: Vec<Linha>,
    coleta: Coleta,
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
        let max = rolagem_max(&self.v, self.s, self.r.height as f32);
        self.v.rolagem = self.v.rolagem.clamp(0.0, max);
        self.hits = desenhar(&mut self.r, &self.pal, &self.v, self.hover);
        self.pintadas = linhas(&self.v);
    }

    fn acao_em(&self, x: f32, y: f32) -> Option<Acao> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    fn receber(&mut self) {
        let Some(a) = self.coleta.ultima.lock().ok().and_then(|mut s| s.take()) else { return };
        for (caminho, h) in a.icones {
            let h = HICON(h as _);
            self.r.add_hicon(&caminho, h);
            crate::explorer::shell::destroy_icon(h);
        }
        self.v.procs = a.procs;
        self.v.tot = a.tot;
        registrar(&mut self.v);
        // minimizada não redesenha
        if !unsafe { IsIconic(self.hwnd) }.as_bool() {
            self.invalidar();
        }
    }

    fn linha(&self, i: usize) -> Option<Linha> {
        self.pintadas.get(i).cloned()
    }

    fn selecionar(&mut self, i: usize) {
        self.v.sel = self.linha(i).as_ref().and_then(sel_de);
        self.v.aviso = None;
    }

    fn abrir_grupo(&mut self, i: usize) {
        if let Some(Linha::Grupo { exe, n, .. }) = self.linha(i) {
            if n > 1 {
                self.alternar(exe);
            }
        }
    }

    fn alternar(&mut self, exe: String) {
        if !self.v.abertos.remove(&exe) {
            self.v.abertos.insert(exe);
        }
    }

    /// Devolve `true` para "Finalizar tarefa" (que pode abrir uma pergunta, fora do empréstimo).
    fn agir(&mut self, a: Acao) -> bool {
        match a {
            Acao::Aba(i) => self.v.aba = i,
            Acao::Linha(i) => self.selecionar(i),
            Acao::Abrir(i) => self.abrir_grupo(i),
            Acao::Ordenar(c) => {
                self.v.inverte = self.v.col == c && !self.v.inverte;
                self.v.col = c;
            }
            Acao::Recurso(i) => self.v.recurso = i,
            Acao::Finalizar => return true,
        }
        self.invalidar();
        false
    }

    /// Setas: anda pelas linhas que aparecem.
    fn mover(&mut self, delta: i32) {
        let l = linhas(&self.v);
        let ordem: Vec<usize> = (0..l.len()).filter(|&i| sel_de(&l[i]).is_some()).collect();
        if ordem.is_empty() {
            return;
        }
        let pos = ordem.iter().position(|&i| self.v.sel.is_some() && sel_de(&l[i]) == self.v.sel);
        let novo = match pos {
            Some(p) => (p as i32 + delta).clamp(0, ordem.len() as i32 - 1) as usize,
            None => 0,
        };
        self.v.sel = sel_de(&l[ordem[novo]]);
        self.v.rolagem = rolar_para(&self.v, ordem[novo], self.s, self.r.height as f32);
    }

    /// Texto digitado vai direto para a busca.
    fn caractere(&mut self, ch: u32) {
        if self.v.aba != 0 || !(ch >= 0x20 || ch == 0x08 || ch == 0x16) {
            return;
        }
        let mut caret = self.v.busca.chars().count();
        crate::edit_char(&mut self.v.busca, &mut caret, ch);
        self.v.rolagem = 0.0;
        self.invalidar();
    }

    /// WM_KEYDOWN. Devolve (tratou, finalizar).
    fn tecla(&mut self, vk: u16) -> (bool, bool) {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        match vk {
            v if ctrl && v == VK_TAB.0 => self.v.aba = 1 - self.v.aba,
            v if v == VK_ESCAPE.0 && !self.v.busca.is_empty() => self.v.busca.clear(),
            _ if self.v.aba != 0 => return (false, false),
            // com texto na busca, Delete é de quem está digitando
            v if v == VK_DELETE.0 && self.v.busca.is_empty() => return (true, true),
            v if v == VK_DOWN.0 || v == VK_UP.0 => self.mover(if v == VK_DOWN.0 { 1 } else { -1 }),
            v if v == VK_RIGHT.0 || v == VK_LEFT.0 => {
                if let Some(Sel::Grupo(exe)) = &self.v.sel {
                    if v == VK_RIGHT.0 {
                        self.v.abertos.insert(exe.clone());
                    } else {
                        self.v.abertos.remove(exe);
                    }
                }
            }
            _ => return (false, false),
        }
        self.invalidar();
        (true, false)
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
        crate::log(&format!("tarefas: a janela não abriu: {e:?}"));
    }
}

fn rgb(c: Color) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
    b(c[0]) | b(c[1]) << 8 | b(c[2]) << 16
}

fn criar(accent: Color) -> windows::core::Result<()> {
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
        let pal = Pal::new(accent);
        let escuro = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &escuro as *const _ as _, 4);
        let cap = rgb(pal.side);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &cap as *const _ as _, 4);

        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let r = Renderer::new((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1), s, "Segoe UI Variable Text")?;
        let coleta = Coleta::iniciar(hwnd.0 as isize, WM_AMOSTRA);
        let e = Estado { hwnd, r, pal, s, v: Vista::default(), hits: Vec::new(), hover: None, pintadas: Vec::new(), coleta };
        JANELA.with(|j| *j.borrow_mut() = Some((hwnd.0 as isize, Rc::new(RefCell::new(e)))));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

/// "Finalizar tarefa": pergunta se for do sistema, fecha um a um e avisa o que falhou.
fn finalizar(hwnd: HWND) {
    let Some(alvos) = com(hwnd, |e| alvos(&e.v)) else { return };
    if alvos.is_empty() {
        return;
    }
    let eu = std::process::id();
    let sistema = alvos.iter().any(|(pid, exe)| critico(*pid, exe));
    let ilhota = alvos.iter().any(|(pid, _)| *pid == eu);
    if sistema || ilhota {
        let texto = if sistema {
            format!("\"{}\" é um processo do Windows. Finalizar pode travar ou desligar o computador e você perde o que não salvou.\n\nFinalizar mesmo assim?", alvos[0].1)
        } else {
            "Isto fecha a própria Ilhota (ilha, dock e este gerenciador).\n\nFinalizar mesmo assim?".to_string()
        };
        // fora do empréstimo: a pergunta roda um laço de mensagens próprio
        let r = unsafe { MessageBoxW(hwnd, &HSTRING::from(texto), w!("Finalizar tarefa"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) };
        if r != IDYES {
            return;
        }
    }
    // a Ilhota por último, senão os outros ficam sem fechar
    let mut alvos = alvos;
    alvos.sort_by_key(|(pid, _)| *pid == eu);
    let erro = encerrar(&alvos);
    com(hwnd, |e| {
        e.v.aviso = erro;
        e.v.sel = None;
        e.invalidar();
    });
}

fn menu_contexto(hwnd: HWND, x: f32, y: f32) {
    let Some(i) = com(hwnd, |e| match e.acao_em(x, y) {
        Some(Acao::Linha(i) | Acao::Abrir(i)) => {
            e.selecionar(i);
            e.invalidar();
            Some(i)
        }
        _ => None,
    })
    .flatten() else {
        return;
    };
    let Some(l) = com(hwnd, |e| e.linha(i)).flatten() else { return };
    let (grupo, caminho) = match &l {
        Linha::Grupo { n, caminho, .. } => (*n > 1, caminho.clone()),
        Linha::Filho { pid, .. } => (false, com(hwnd, |e| e.v.procs.iter().find(|p| p.pid == *pid).map(|p| p.caminho.clone())).flatten().unwrap_or_default()),
        Linha::Secao(..) => return,
    };
    unsafe {
        let _ = UpdateWindow(hwnd);
        let menu = CreatePopupMenu().unwrap_or_default();
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("Finalizar tarefa"));
        if grupo {
            let _ = AppendMenuW(menu, MF_STRING, 2, w!("Expandir ou recolher"));
        }
        if !caminho.is_empty() {
            let _ = AppendMenuW(menu, MF_STRING, 3, w!("Abrir local do arquivo"));
        }
        let mut pt = POINT { x: x as i32, y: y as i32 };
        let _ = ClientToScreen(hwnd, &mut pt);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_LEFTBUTTON).0, pt.x, pt.y, hwnd, None).0 as u32;
        let _ = DestroyMenu(menu);
        match cmd {
            1 => finalizar(hwnd),
            2 => {
                com(hwnd, |e| {
                    if let Some(Sel::Grupo(exe)) = e.v.sel.clone() {
                        e.alternar(exe);
                    }
                    e.invalidar();
                });
            }
            3 => {
                if let Some(pasta) = std::path::Path::new(&caminho).parent() {
                    crate::explorer::open_folder(pasta, None);
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    match msg {
        WM_AMOSTRA => {
            com(hwnd, |e| e.receber());
            return LRESULT(0);
        }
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
            mmi.ptMinTrackSize = POINT { x: (760.0 * s) as i32, y: (500.0 * s) as i32 };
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
            if com(hwnd, |e| e.acao_em(x, y).map(|a| e.agir(a))).flatten() == Some(true) {
                finalizar(hwnd);
            }
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = xy();
            com(hwnd, |e| {
                if let Some(Acao::Linha(i)) = e.acao_em(x, y) {
                    e.abrir_grupo(i);
                    e.invalidar();
                }
            });
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            menu_contexto(hwnd, x, y);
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
                if e.v.aba == 0 {
                    e.v.rolagem -= d / 120.0 * 90.0 * e.s;
                    e.invalidar();
                }
            });
        }
        WM_CHAR => {
            com(hwnd, |e| e.caractere(wp.0 as u32));
        }
        WM_KEYDOWN => {
            if let Some((true, fechar)) = com(hwnd, |e| e.tecla(wp.0 as u16)) {
                if fechar {
                    finalizar(hwnd);
                }
                return LRESULT(0);
            }
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            // soltar o estado para a thread de coleta e devolve a memória do desenho
            let fora = JANELA.with(|j| j.try_borrow_mut().ok().and_then(|mut j| j.take()));
            drop(fora);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Dados falsos das imagens de teste: nada vem dos processos de verdade.
fn dados_falsos() -> Vista {
    let p = |pid: u32, exe: &str, titulo: &str, cpu: f32, mb: u64, kbs: f64, janela: bool| Proc { pid, exe: exe.into(), titulo: titulo.into(), caminho: String::new(), cpu, mem: mb * 1_048_576, disco: kbs * 1024.0, janela };
    let mut procs = vec![
        p(4120, "firefox.exe", "Firefox", 0.031, 620, 180.0, true),
        p(4388, "firefox.exe", "Firefox", 0.008, 410, 0.0, false),
        p(4410, "firefox.exe", "Firefox", 0.002, 260, 0.0, false),
        p(7204, "code.exe", "Visual Studio Code", 0.062, 1480, 2400.0, true),
        p(9100, "spotify.exe", "Spotify", 0.008, 420, 12.0, true),
        p(2256, "explorer.exe", "Windows Explorer", 0.004, 190, 0.0, true),
        p(1044, "searchhost.exe", "Search", 0.0, 150, 0.0, false),
        p(1860, "msmpeng.exe", "Antimalware Service", 0.019, 310, 900.0, false),
        p(988, "audiodg.exe", "Isolamento de áudio", 0.006, 24, 0.0, false),
        p(4, "System", "System", 0.011, 2, 640.0, false),
    ];
    for i in 0..8 {
        procs.push(p(3000 + i, &format!("servico{i}.exe"), &format!("Serviço de exemplo {}", i + 1), 0.0, 30 - i as u64 * 3, 0.0, false));
    }
    let tot = Totais {
        cpu: 0.17,
        cpu_nome: "AMD Ryzen 7 5700X 8-Core Processor".into(),
        nucleos: 16,
        mem_usada: 11_700 * 1_048_576,
        mem_total: 32_700 * 1_048_576,
        confirmada: 15_300 * 1_048_576,
        limite: 37_500 * 1_048_576,
        disco_ativo: 0.04,
        disco_ler: 2.1 * 1_048_576.0,
        disco_gravar: 640.0 * 1024.0,
        net_baixar: 1.4 * 1_048_576.0,
        net_enviar: 90.0 * 1024.0,
        gpu: Some(0.12),
        gpu_temp: Some(46),
        vram: Some((2_100 * 1_048_576, 12_288 * 1_048_576)),
        processos: 214,
        threads: 3120,
        identificadores: 98_400,
        ligado_ha: 3 * 86400 + 4 * 3600 + 12 * 60 + 9,
    };
    let mut v = Vista { procs, tot, ..Default::default() };
    v.abertos.insert("firefox.exe".into());
    v.sel = Some(Sel::Grupo("code.exe".into()));
    for i in 0..PONTOS {
        let o = (i as f32 * 0.31).sin() * 0.5 + (i as f32 * 0.83).sin() * 0.25;
        for (k, h) in v.hist.iter_mut().enumerate() {
            let base = [0.22, 0.36, 0.08, 900_000.0, 0.15][k];
            h.push_back(if k == 1 { base + o * 0.02 } else { (base * (1.0 + o)).max(0.0) });
        }
    }
    v
}

/// Parte do `--snapshot`: `80-tarefas-processos.png` e `81-tarefas-desempenho.png`.
pub fn snapshot(dir: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let s = 1.25;
    let mut r = Renderer::new((LARGURA * s) as i32, (ALTURA * s) as i32, s, "Segoe UI Variable Text").map_err(|e| format!("{e:?}"))?;
    let pal = Pal::new(crate::ui::COR_DESTAQUE_PADRAO);
    let mut v = dados_falsos();
    for (aba, nome) in [(0, "80-tarefas-processos"), (1, "81-tarefas-desempenho")] {
        v.aba = aba;
        // cada quadro termina no save_png; o primeiro aquece as fontes
        for _ in 0..2 {
            desenhar(&mut r, &pal, &v, None);
            r.save_png(&format!("{dir}/{nome}.png")).map_err(|e| format!("{e:?}"))?;
        }
    }
    Ok(())
}
