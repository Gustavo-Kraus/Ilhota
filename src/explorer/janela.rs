//! A janela do Windows: criar, pôr duas lado a lado (F3), moldura e barra de título
//! próprias (botões, hit test) e o wndproc.

use super::desenho::caption_buttons;
use super::*;
use windows::core::w;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{RegisterDragDrop, RevokeDragDrop};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

/// Relê unidades e aparelhos (lateral e "Este Computador") depois de plugar/tirar.
fn reler_dispositivos(e: &mut Explorer) {
    e.side_drives = fs::drives();
    e.rebuild_side();
    if e.path.is_none() {
        e.drives = e.side_drives.clone();
        e.resort();
    }
    e.invalidate();
}

/// F3: duas janelas lado a lado (abre a segunda na mesma pasta se precisar).
/// F3 de novo com as duas abertas: volta a arrumar lado a lado.
fn split(from: HWND) {
    let path = with_win(from, |e| e.path.clone()).flatten();
    if all_hwnds().len() < 2 {
        *LAST_PATH.lock().unwrap() = path;
        let accent = *ACCENT.lock().unwrap();
        if let Err(e) = create(accent) {
            crate::log(&format!("explorador: segunda janela não abriu: {e:?}"));
            return;
        }
    }
    let wins = all_hwnds();
    let other = wins.iter().copied().find(|h| *h != from);
    let Some(other) = other else { return };
    unsafe {
        let mon = MonitorFromWindow(from, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let w = mi.rcWork;
        let half = (w.right - w.left) / 2;
        place(from, RECT { left: w.left, top: w.top, right: w.left + half, bottom: w.bottom });
        place(other, RECT { left: w.left + half, top: w.top, right: w.right, bottom: w.bottom });
        let _ = SetForegroundWindow(from);
    }
}

/// Põe a janela exatamente neste retângulo (descontando a borda invisível).
unsafe fn place(h: HWND, want: RECT) {
    if IsIconic(h).as_bool() || IsZoomed(h).as_bool() {
        let _ = ShowWindow(h, SW_RESTORE);
    }
    let mut wr = RECT::default();
    let mut fr = RECT::default();
    let _ = GetWindowRect(h, &mut wr);
    let ok = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(h, windows::Win32::Graphics::Dwm::DWMWA_EXTENDED_FRAME_BOUNDS, &mut fr as *mut RECT as *mut _, std::mem::size_of::<RECT>() as u32).is_ok();
    let (l, t, r, b) = if ok { (fr.left - wr.left, fr.top - wr.top, wr.right - fr.right, wr.bottom - fr.bottom) } else { (0, 0, 0, 0) };
    let _ = SetWindowPos(h, None, want.left - l, want.top - t, want.right - want.left + l + r, want.bottom - want.top + t + b, SWP_NOZORDER | SWP_NOACTIVATE);
}

pub(super) fn create(accent: Color) -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let ico = crate::icon::hicon(GetSystemMetrics(SM_CXICON).max(32));
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("IlhotaExplorer"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: ico.unwrap_or_default(),
            ..Default::default()
        };
        // a classe só fica com o ícone na primeira vez: nas outras o ícone novo é descartado
        if RegisterClassW(&wc) == 0 {
            if let Some(i) = ico {
                super::shell::destroy_icon(i);
            }
        }
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let work = mi.rcWork;
        let dpi = windows::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0;
        let (w, h) = ((1240.0 * dpi) as i32, (780.0 * dpi) as i32);
        let (w, h) = (w.min(work.right - work.left), h.min(work.bottom - work.top));
        let x = work.left + ((work.right - work.left) - w) / 2;
        let y = work.top + ((work.bottom - work.top) - h) / 2;
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, w!("IlhotaExplorer"), w!("Explorador · Ilhota"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h, None, None, hinst, None)?;
        let pal = Pal::new(accent);
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &dark as *const _ as _, 4);
        let cap = Pal::rgb(pal.side);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_CAPTION_COLOR, &cap as *const _ as _, 4);
        // recalcula a moldura (tira a barra de título; ver WM_NCCALCSIZE)
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);

        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let r = match Renderer::new((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1), s, "Segoe UI Variable Text") {
            Ok(r) => r,
            Err(e) => {
                // sem o renderizador a janela não serve: não pode ficar viva e oculta
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };
        let _ = RegisterDragDrop(hwnd, &dnd::Target::new(hwnd));
        let onedrive = fs::onedrive_roots();
        // uma trava só, fora do `Explorer { .. }`: lá dentro ela duraria até o fim e a segunda travaria a janela para sempre
        let ordem = *LAST_SORT.lock().unwrap();
        let mut e = Explorer {
            hwnd,
            pick: None,
            pick_name: String::new(),
            r,
            pal,
            s,
            path: None,
            back: Vec::new(),
            fwd: Vec::new(),
            tabs: vec![TabState::default()],
            active: 0,
            all: Vec::new(),
            view: Vec::new(),
            drives: Vec::new(),
            sort: ordem.map_or(SortKey::Modified, |s| s.0),
            desc: ordem.map_or(true, |s| s.1),
            show_hidden: false,
            mode: LAST_MODE.lock().unwrap().unwrap_or(ViewMode::List),
            types: HashMap::new(),
            sel: None,
            multi: BTreeSet::new(),
            anchor: None,
            scroll: 0.0,
            side_scroll: 0.0,
            hover: None,
            hits: Vec::new(),
            press: None,
            edit: None,
            text: String::new(),
            caret: 0,
            text_all: false,
            search: String::new(),
            filtros: Vec::new(),
            painel_filtros: false,
            subpastas: false,
            etiqueta_saiu: None,
            show_preview: true,
            preview: None,
            preview_path: None,
            preview_kind: PreviewKind::Nothing,
            error: None,
            erro_visto: None,
            digitado: None,
            pasta_ruim: None,
            lendo: None,
            procura: None,
            cesta_vai: None,
            espiando: None,
            mudou: None,
            onedrive_roots: onedrive.iter().map(|(_, p)| p.clone()).collect(),
            side: std::rc::Rc::new(Vec::new()),
            watch_stop: 0,
            watch_gen: 0,
            icones: super::icones::Carregador::new(hwnd),
            deep: None,
            pinned_quick: Vec::new(),
            quick_loading: false,
            look: false,
            side_od: Vec::new(),
            side_drives: Vec::new(),
            tab_drag: None,
            groups: Vec::new(),
            sizes_job: None,
            sizes_dirs: Vec::new(),
            mapa: false,
            mapa_lugares: Vec::new(),
            lembra: false,
            undo: None,
            arquivo: None,
            quick_recebe: Default::default(),
            cleanup: None,
            crumb_paths: Vec::new(),
            sort_btn: Rect::new(0.0, 0.0, 0.0, 0.0),
            win_press: None,
            basket: basket_raw(),
            phones_gen: PHONE_GEN.load(std::sync::atomic::Ordering::Relaxed),
            phones: phones(),
        };
        e.build_side(&onedrive);
        e.load_quick_async();
        let start = LAST_PATH.lock().unwrap().clone();
        e.navigate(start, false);
        EXPS.with(|x| x.borrow_mut().push((hwnd.0 as isize, std::rc::Rc::new(RefCell::new(e)))));
        FRONT.with(|f| f.set(hwnd.0 as isize));
        SetTimer(hwnd, T_CACHES, CACHES_MS, None);
        if !OFFSCREEN.with(|o| o.get()) {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }
    }
    Ok(())
}

/// Espessura da borda de redimensionar (em pixels da janela).
unsafe fn frame_thickness(hwnd: HWND) -> i32 {
    let dpi = GetDpiForWindow(hwnd);
    windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CYFRAME, dpi) + windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
}

/// O que o WM_NCHITTEST devolve num ponto (x, y) da área do cliente. `border` é
/// a faixa de redimensionar em cima (0 com a janela maximizada); `on_tab` diz se
/// ali há aba, "x" de aba ou "+". O maximizar responde HTMAXBUTTON para o
/// Windows 11 mostrar os layouts de ajuste (Snap Layouts) ao parar o mouse nele.
pub(super) fn caption_ht(x: f32, y: f32, w: f32, s: f32, border: f32, on_tab: bool) -> u32 {
    if y < border {
        return HTTOP;
    }
    if y >= TABS_H * s {
        return HTCLIENT;
    }
    match caption_buttons(w, s).iter().find(|(r, _)| r.contains(x, y)).map(|(_, h)| *h) {
        Some(Hit::WinMax) => HTMAXBUTTON,
        Some(_) => HTCLIENT,
        None if on_tab => HTCLIENT,
        None => HTCAPTION,
    }
}

/// Pede um WM_MOUSELEAVE (ou WM_NCMOUSELEAVE, se `nc`) quando o mouse sair dessa área.
unsafe fn track_leave(hwnd: HWND, nc: bool) {
    let flags = if nc { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE };
    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: hwnd, dwHoverTime: 0 };
    let _ = TrackMouseEvent(&mut tme);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // submenus do menu de contexto do Windows (precisa vir antes de tudo)
    if let Some(r) = shell::forward_menu_msg(msg, wp, lp) {
        return r;
    }
    let xy = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            with_win(hwnd, |e| e.paint(hdc));
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            with_win(hwnd, |e| e.resized());
        }
        WM_GETMINMAXINFO => {
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: 640, y: 420 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            with_win(hwnd, |e| {
                e.s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
                e.r.set_scale(e.s);
                e.r.clear_images();
                e.resized();
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy();
            let _ = SetFocus(hwnd);
            SetCapture(hwnd);
            with_win(hwnd, |e| e.mouse_down(x, y));
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            let _ = ReleaseCapture();
            with_win(hwnd, |e| e.mouse_up(x, y));
        }
        WM_LBUTTONDBLCLK => {
            let (x, y) = xy();
            with_win(hwnd, |e| e.double_click(x, y));
        }
        WM_MBUTTONUP => {
            let (x, y) = xy();
            with_win(hwnd, |e| e.middle_click(x, y));
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            // barra de endereço: menu próprio de copiar/colar o caminho
            let barra = with_win(hwnd, |e| {
                if !matches!(e.hit(x, y), Some(Hit::Address | Hit::Crumb(_))) {
                    return None;
                }
                if let Some(Edit::Rename(_)) = e.edit {
                    e.commit_rename();
                }
                Some(e.path.clone())
            });
            if let Some(pasta) = barra.flatten() {
                let menu = CreatePopupMenu().unwrap_or_default();
                let pode_colar = windows::Win32::System::DataExchange::IsClipboardFormatAvailable(13 /* CF_UNICODETEXT */).is_ok();
                let cinza = |ok: bool| if ok { MF_STRING } else { MF_STRING | MF_GRAYED };
                let _ = AppendMenuW(menu, cinza(pasta.is_some()), 1, w!("Copiar caminho"));
                let _ = AppendMenuW(menu, cinza(pode_colar), 2, w!("Colar e abrir"));
                let mut pt = POINT { x: x as i32, y: y as i32 };
                let _ = ClientToScreen(hwnd, &mut pt);
                let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, hwnd, None).0;
                let _ = DestroyMenu(menu);
                match (cmd, pasta) {
                    (1, Some(p)) => {
                        crate::set_clipboard(&p.to_string_lossy());
                    }
                    (2, _) => {
                        with_win(hwnd, |e| {
                            e.colar_e_abrir();
                            e.invalidate();
                        });
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            // o menu do Windows pode chamar a janela de volta: não segura o estado durante o menu
            let target = with_win(hwnd, |e| {
                e.desistir_de_abrir();
                let h = e.hit(x, y);
                match h {
                    Some(Hit::Row(i)) if !e.multi.contains(&i) => e.set_single(i),
                    Some(Hit::Row(i)) => e.sel = Some(i),
                    Some(Hit::Content) => e.clear_sel(),
                    _ => {}
                }
                e.invalidate();
                match h {
                    Some(Hit::Row(_)) => e.path.clone().map(|f| (f, e.selected_paths())),
                    Some(Hit::Content) => e.path.clone().map(|f| (f, Vec::new())),
                    // pasta da lateral: o menu dela (com fixar/desafixar)
                    Some(Hit::Side(i)) => match e.side.get(i) {
                        Some(Side::Item { path: Some(p), tag: None, .. }) => p.parent().map(|f| (f.to_path_buf(), vec![p.clone()])),
                        _ => None,
                    },
                    _ => None,
                }
            });
            let _ = UpdateWindow(hwnd);
            // itens de pastas diferentes (busca nas subpastas, cesta): o shell não resolve
            let target = target.flatten().filter(|(_, items)| {
                let ok = shell::mesma_pasta(items);
                if !ok {
                    with_win(hwnd, |e| {
                        e.error = Some("Os itens estão em pastas diferentes".into());
                        e.invalidate();
                    });
                }
                ok
            });
            if let Some((folder, items)) = target {
                let mut pt = POINT { x: x as i32, y: y as i32 };
                let _ = ClientToScreen(hwnd, &mut pt);
                let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                let extras = with_win(hwnd, |e| e.menu_extras(&items)).unwrap_or_default();
                match shell::context_menu(hwnd, &folder, &items, pt, shift, &extras) {
                    shell::MenuResult::Custom(id) => {
                        with_win(hwnd, |e| e.menu_action(id, &folder, &items));
                    }
                    shell::MenuResult::Rename => {
                        with_win(hwnd, |e| e.begin_rename());
                    }
                    shell::MenuResult::Changed => {
                        SetTimer(hwnd, T_REFRESH, 300, None);
                        // "Fixar no Acesso rápido" do próprio menu do Windows também
                        with_win(hwnd, |e| e.load_quick_async());
                    }
                    shell::MenuResult::Delete => {
                        with_win(hwnd, |e| e.delete_selected());
                    }
                    shell::MenuResult::Paste => {
                        with_win(hwnd, |e| e.paste());
                    }
                    shell::MenuResult::None => {}
                }
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            let left_down = wp.0 & 0x0001 != 0;
            let drag = if left_down { with_win(hwnd, |e| e.drag_check(x, y)).flatten() } else { None };
            if let Some((folder, items)) = drag {
                // fora do empréstimo: o Windows roda o laço do arrasto e chama a gente de volta
                let _ = ReleaseCapture();
                dnd::drag_out(hwnd, &folder, &items);
                SetTimer(hwnd, T_REFRESH, 400, None);
            } else {
                with_win(hwnd, |e| e.mouse_move(x, y));
                // sair da janela direto de um botão não deixa o realce aceso
                track_leave(hwnd, false);
            }
        }
        WM_MOUSELEAVE => {
            with_win(hwnd, |e| e.leave(false));
        }
        // o maximizar é área "não cliente" (Snap Layouts): realce e clique ficam por nossa conta
        WM_NCMOUSEMOVE => {
            let over_max = wp.0 as u32 == HTMAXBUTTON;
            with_win(hwnd, |e| e.nc_hover(over_max));
            track_leave(hwnd, true);
            // segue para o DefWindowProc: é ele que leva aos layouts de ajuste
        }
        WM_NCMOUSELEAVE => {
            // apertando o botão a captura é nossa e o WM_MOUSEMOVE cuida do realce
            if GetCapture() != hwnd {
                with_win(hwnd, |e| e.leave(true));
            }
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTMAXBUTTON => {
            // o DefWindowProc desenharia o botão antigo do Windows por cima e rodaria o próprio laço;
            // com a captura, o WM_LBUTTONUP chega mesmo soltando fora e o mouse_up decide
            with_win(hwnd, |e| e.press_max());
            SetCapture(hwnd);
            return LRESULT(0);
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            with_win(hwnd, |e| e.win_press = None);
        }
        WM_NCLBUTTONUP => {
            let pressed = with_win(hwnd, |e| e.win_press.take()).flatten();
            if wp.0 as u32 == HTMAXBUTTON {
                // só chega aqui sem a captura (perdida no meio do clique)
                if pressed == Some(Hit::WinMax) {
                    with_win(hwnd, |e| e.win_action(Hit::WinMax));
                }
                return LRESULT(0);
            }
        }
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xffff) as u16 as i16;
            // a roda vem em coordenadas de tela
            let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut pt);
            with_win(hwnd, |e| e.wheel(d, pt.x as f32, pt.y as f32));
        }
        WM_XBUTTONUP => {
            let b = ((wp.0 >> 16) & 0xffff) as u16;
            with_win(hwnd, |e| if b == 1 { e.go_back() } else { e.go_fwd() });
            return LRESULT(1);
        }
        WM_CHAR => {
            with_win(hwnd, |e| e.char_in(wp.0 as u32));
        }
        WM_KEYDOWN => {
            if wp.0 as u16 == VK_F3.0 {
                split(hwnd);
                return LRESULT(0);
            }
            if with_win(hwnd, |e| e.key(wp.0 as u16, false)).unwrap_or(false) {
                return LRESULT(0);
            }
        }
        // Alt+P e Alt+D já foram tratados: o Windows procuraria um menu e apitaria
        WM_SYSCHAR if matches!(wp.0 as u8 | 0x20, b'p' | b'd') => return LRESULT(0),
        WM_SYSKEYDOWN => {
            if with_win(hwnd, |e| e.key(wp.0 as u16, true)).unwrap_or(false) {
                return LRESULT(0);
            }
        }
        // pendrive/cartão/celular entrou ou saiu. 0x8000/0x8004 são de volume; 0x0007
        // (DBT_DEVNODES_CHANGED) é o que avisa celular (MTP não tem letra). Chega em
        // rajada: relê uma vez, 1 s depois do último aviso
        WM_DEVICECHANGE if matches!(wp.0, 0x8000 | 0x8004 | 0x0007) => {
            SetTimer(hwnd, T_DEVICES, 1000, None);
            return LRESULT(1);
        }
        WM_TIMER => {
            let _ = KillTimer(hwnd, wp.0);
            match wp.0 {
                T_REFRESH => {
                    // renomeando: a lista não muda de lugar embaixo do campo
                    with_win(hwnd, |e| if matches!(e.edit, Some(Edit::Rename(_) | Edit::Batch)) { e.timer(T_REFRESH, 500) } else { e.refresh() });
                }
                T_LISTA => {
                    if with_win(hwnd, |e| e.lista_chegou()).is_none() {
                        SetTimer(hwnd, T_LISTA, 200, None);
                    }
                }
                T_ERRO => {
                    if with_win(hwnd, |e| e.erro_venceu()).is_none() {
                        SetTimer(hwnd, T_ERRO, 1000, None);
                    }
                }
                T_DEVICES => {
                    with_win(hwnd, |e| reler_dispositivos(e));
                }
                T_ARQUIVO => {
                    if with_win(hwnd, |e| e.arquivo_chegou()).is_none() {
                        SetTimer(hwnd, T_ARQUIVO, 200, None);
                    }
                }
                super::seletor::T_PICK => {
                    with_win(hwnd, |e| e.pick_conferir());
                }
                T_PREVIEW => {
                    with_win(hwnd, |e| e.update_preview(false));
                }
                T_GIRAR => {
                    entregar_icones(hwnd, None);
                    with_win(hwnd, |e| e.invalidate());
                }
                T_UNDO => {
                    with_win(hwnd, |e| e.undo_tick());
                }
                // no meio de colar/desfazer (janela do Windows aberta): confere depois,
                // senão o resultado do soltar se perderia com a janela ocupada
                dnd::T_DROP if busy(hwnd) => {
                    SetTimer(hwnd, dnd::T_DROP, dnd::WATCH_MS, None);
                }
                dnd::T_DROP => match dnd::watch_tick(hwnd) {
                    dnd::Watch::Wait => {
                        SetTimer(hwnd, dnd::T_DROP, dnd::WATCH_MS, None);
                    }
                    dnd::Watch::Done(resultado) => {
                        if let Some((o, dest)) = resultado {
                            with_win(hwnd, |e| e.dropped(o, &dest));
                        }
                        if dnd::pendente(hwnd) {
                            SetTimer(hwnd, dnd::T_DROP, dnd::WATCH_MS, None);
                        }
                    }
                },
                T_CACHES => {
                    SetTimer(hwnd, T_CACHES, CACHES_MS, None);
                    with_win(hwnd, |e| e.refresh_caches());
                }
                T_DEEP => {
                    let _ = KillTimer(hwnd, T_DEEP);
                    with_win(hwnd, |e| {
                        if e.edit == Some(Edit::Search) && e.deep.is_none() && e.busca_basta() {
                            e.start_deep();
                        }
                    });
                }
                _ => {}
            }
        }
        WM_SEARCH => {
            let gen = wp.0 as u64;
            with_win(hwnd, |e| e.deep_arrived(gen));
        }
        WM_ACTIVATE => {
            if (wp.0 & 0xffff) != 0 {
                FRONT.with(|f| f.set(hwnd.0 as isize));
                // o Acesso rápido pode ter mudado em outro lugar (fixar no Explorer)
                with_win(hwnd, |e| {
                    e.load_quick_async();
                    e.refresh_caches();
                });
            }
        }
        WM_NCCALCSIZE if wp.0 != 0 => {
            // sem a barra de título do Windows: as abas ficam no lugar dela
            let params = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
            let top = params.rgrc[0].top;
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            params.rgrc[0].top = top;
            if IsZoomed(hwnd).as_bool() {
                // maximizada, a janela passa da tela pela espessura da borda
                params.rgrc[0].top += frame_thickness(hwnd);
            }
            return r;
        }
        WM_NCHITTEST => {
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            if r.0 as u32 != HTCLIENT {
                return r;
            }
            let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
            let _ = ScreenToClient(hwnd, &mut pt);
            // maximizada não tem borda em cima: o topo da tela é dos botões e das abas
            let border = if IsZoomed(hwnd).as_bool() { 0 } else { frame_thickness(hwnd) };
            if pt.y < border {
                return LRESULT(HTTOP as isize);
            }
            if let Some(ht) = with_win(hwnd, |e| e.nc_hit(pt.x as f32, pt.y as f32, border as f32)) {
                return LRESULT(ht as isize);
            }
            return r;
        }
        WM_SORTMENU => {
            // fora do empréstimo: o menu roda o próprio laço de mensagens
            if let Some((key, desc, r)) = with_win(hwnd, |e| (e.sort, e.desc, e.sort_btn)) {
                let menu = CreatePopupMenu().unwrap_or_default();
                let keys = [(SortKey::Name, "Nome"), (SortKey::Modified, "Data de modificação"), (SortKey::Type, "Tipo"), (SortKey::Size, "Tamanho")];
                for (k, (sk, t)) in keys.iter().enumerate() {
                    let flags = if *sk == key { MF_STRING | MF_CHECKED } else { MF_STRING };
                    let _ = AppendMenuW(menu, flags, k + 1, &HSTRING::from(*t));
                }
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(menu, if !desc { MF_STRING | MF_CHECKED } else { MF_STRING }, 10, w!("Crescente"));
                let _ = AppendMenuW(menu, if desc { MF_STRING | MF_CHECKED } else { MF_STRING }, 11, w!("Decrescente"));
                let mut pt = POINT { x: r.x as i32, y: (r.y + r.h) as i32 + 4 };
                let _ = ClientToScreen(hwnd, &mut pt);
                let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_LEFTBUTTON).0, pt.x, pt.y, hwnd, None).0 as usize;
                let _ = DestroyMenu(menu);
                match cmd {
                    1..=4 => {
                        let k = keys[cmd - 1].0;
                        let d = matches!(k, SortKey::Modified | SortKey::Size);
                        with_win(hwnd, |e| e.sort_by(k, d));
                    }
                    10 | 11 => {
                        with_win(hwnd, |e| e.sort_by(e.sort, cmd == 11));
                    }
                    _ => {}
                }
            }
        }
        super::icones::WM_ICONE => {
            let r = *Box::from_raw(lp.0 as *mut super::icones::Resposta);
            entregar_icones(hwnd, Some(r));
        }
        // com a janela ocupada, o T_LISTA confere depois
        WM_LISTA => {
            with_win(hwnd, |e| e.lista_chegou());
        }
        WM_SIZES => {
            with_win(hwnd, |e| e.invalidate());
        }
        WM_CACHES => {
            with_win(hwnd, |e| e.refresh_caches());
        }
        WM_ARQUIVO => {
            if with_win(hwnd, |e| e.arquivo_chegou()).is_none() {
                SetTimer(hwnd, T_ARQUIVO, 200, None);
            }
        }
        WM_QUICK => {
            with_win(hwnd, |e| {
                let list = e.quick_recebe.lock().ok().and_then(|mut g| g.take());
                if let Some(list) = list {
                    e.quick_arrived(list);
                }
            });
            return LRESULT(0);
        }
        WM_DIRCHANGED => {
            let gen = wp.0 as u64;
            with_win(hwnd, |e| {
                if e.watch_gen == gen {
                    e.pasta_mudou();
                }
            });
        }
        WM_CLOSE => {
            // solta a prévia antes da janela sumir
            with_win(hwnd, |e| e.close_preview());
            let _ = RevokeDragDrop(hwnd);
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            // ícones que ainda iam chegar para esta janela: solta os handles (ninguém mais os recebe)
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, hwnd, super::icones::WM_ICONE, super::icones::WM_ICONE, PM_REMOVE).as_bool() {
                    (*Box::from_raw(msg.lParam.0 as *mut super::icones::Resposta)).descartar();
                }
            }
            let h = hwnd.0 as isize;
            ICONES_ESPERANDO.with(|q| {
                let mut q = q.borrow_mut();
                let (minhas, outras): (Vec<_>, Vec<_>) = q.drain(..).partition(|(w, _)| *w == h);
                *q = outras;
                for (_, r) in minhas {
                    r.descartar();
                }
            });
            // devolve memória (renderizador, ícones, prévia)
            let gone = EXPS.with(|x| x.try_borrow_mut().ok().and_then(|mut v| v.iter().position(|(h, _)| *h == hwnd.0 as isize).map(|i| v.remove(i))));
            drop(gone);
            dnd::forget(hwnd);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// O que a parte comum do explorador pede à janela.
impl Explorer {
    /// Avisa daqui a `ms` (uma vez).
    pub(super) fn timer(&self, id: usize, ms: u32) {
        unsafe {
            SetTimer(self.hwnd, id, ms, None);
        }
    }

    pub(super) fn parar_timer(&self, id: usize) {
        unsafe {
            let _ = KillTimer(self.hwnd, id);
        }
    }

    /// Ctrl e Shift apertados agora.
    pub(super) fn ctrl_shift(&self) -> (bool, bool) {
        unsafe { (GetKeyState(VK_CONTROL.0 as i32) < 0, GetKeyState(VK_SHIFT.0 as i32) < 0) }
    }

    pub(super) fn propriedades(&mut self, p: &Path) {
        shell::show_properties(self.hwnd, p);
    }

    pub(super) fn previa_do_sistema(&self, e: &Entry) -> Option<shell::Preview> {
        shell::Preview::open(self.hwnd, &e.path, &e.ext, self.preview_host_rect())
    }

    pub(super) fn maximizada(&self) -> bool {
        unsafe { IsZoomed(self.hwnd).as_bool() }
    }

    pub(super) fn invalidate(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    pub(super) fn pedir_fechar(&self) {
        unsafe {
            let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    /// Manda (mensagem, wparam) para esta janela, de qualquer thread. Se ela já fechou, se perde.
    pub(super) fn avisador(&self) -> impl Fn(u32, usize) + Send + 'static {
        let hwnd = self.hwnd.0 as isize;
        move |msg, wp| unsafe {
            let _ = PostMessageW(HWND(hwnd as _), msg, WPARAM(wp), LPARAM(0));
        }
    }

    pub(super) fn texto_da_barra(&self, t: &str) {
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(t));
        }
    }

    /// Onde soltar cai: (área, pasta), e a pasta do vazio da lista.
    pub(super) fn publicar_alvos(&mut self, mapa: Vec<(Rect, PathBuf)>, vazio: Option<(Rect, PathBuf)>) {
        dnd::publish(self.hwnd, mapa, vazio);
    }

    /// Pasta sob o arrasto.
    pub(super) fn alvo_do_arrasto(&self) -> Option<PathBuf> {
        dnd::DROP_HOVER.with(|h| h.borrow().clone())
    }
}

thread_local! {
    /// Respostas que chegaram com a janela ocupada (menu aberto...): entram depois.
    static ICONES_ESPERANDO: RefCell<Vec<(isize, super::icones::Resposta)>> = const { RefCell::new(Vec::new()) };
}

/// Entrega ao explorador as imagens que chegaram (e as que esperavam a janela desocupar).
fn entregar_icones(hwnd: HWND, nova: Option<super::icones::Resposta>) {
    let h = hwnd.0 as isize;
    let mut lista: Vec<super::icones::Resposta> = ICONES_ESPERANDO.with(|q| {
        let mut q = q.borrow_mut();
        let (minhas, outras): (Vec<_>, Vec<_>) = q.drain(..).partition(|(w, _)| *w == h);
        *q = outras;
        minhas.into_iter().map(|(_, r)| r).collect()
    });
    lista.extend(nova);
    if lista.is_empty() {
        return;
    }
    let mut lista = Some(lista);
    with_win(hwnd, |e| {
        for r in lista.take().unwrap() {
            e.icone_chegou(r);
        }
    });
    if let Some(lista) = lista {
        if busy(hwnd) {
            ICONES_ESPERANDO.with(|q| q.borrow_mut().extend(lista.into_iter().map(|r| (h, r))));
        } else {
            lista.into_iter().for_each(|r| r.descartar()); // a janela já não existe
        }
    }
}
