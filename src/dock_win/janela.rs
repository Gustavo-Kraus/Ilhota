//! As janelas da dock: as mensagens da dock, do painel, do gênio e do vidro.

use super::*;

fn xy(l: LPARAM) -> (f32, f32) {
    ((l.0 & 0xffff) as i16 as f32, ((l.0 >> 16) & 0xffff) as i16 as f32)
}

fn track_leave(hwnd: HWND) {
    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
    unsafe {
        let _ = TrackMouseEvent(&mut tme);
    }
}

pub(super) unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let shell = SHELL_MSG.load(Ordering::Relaxed);
    if shell != 0 && msg == shell {
        // janela piscando pedindo atenção: o app pula
        const HSHELL_FLASH: usize = 0x8006;
        if wp.0 == HSHELL_FLASH {
            let h = HWND(lp.0 as _);
            with(|d| {
                if let Some(a) = d.apps.iter_mut().find(|a| a.wins.contains(&h) && !a.focused) {
                    if a.attention.is_none_or(|t| t.elapsed().as_secs_f32() > 4.0) {
                        a.attention = Some(Instant::now());
                        d.kick();
                    }
                }
            });
        } else {
            SetTimer(hwnd, T_SOON, 80, None);
        }
        return LRESULT(0);
    }
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            with(|d| {
                if d.mouse.is_none() {
                    track_leave(hwnd);
                }
                d.mouse = Some((x, y));
                d.left_at = None;
                if d.drag.is_some() {
                    d.drag_move(x, y);
                } else {
                    let kinds = d.kinds();
                    let slot = dock::hit(&d.rects, &kinds, x, y, &d.bar);
                    d.update_player(x, y, slot);
                    if slot != d.hover_slot {
                        d.hover_slot = slot;
                        let ai = slot.and_then(|i| d.app_at(i));
                        let peeking = d.panel.as_ref().is_some_and(|p| matches!(p.mode, Some(Mode::Peek { .. })));
                        match ai {
                            // já mostrando miniaturas: troca na hora
                            Some(ai) if peeking && !d.apps[ai].wins.is_empty() && !d.apps[ai].folder => d.show_peek(ai),
                            _ => {
                                if peeking && ai.is_some_and(|ai| d.apps[ai].wins.is_empty() || d.apps[ai].folder) {
                                    d.close_panel();
                                }
                                let _ = KillTimer(hwnd, T_PEEK);
                                // o disco da música mostra o mini player, não as miniaturas
                                if d.cfg.dock_peek && ai.is_some() && d.player_slot.is_none() {
                                    SetTimer(hwnd, T_PEEK, 450, None);
                                }
                            }
                        }
                    }
                }
                d.kick();
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(|d| {
                if d.drag.as_ref().is_some_and(|x| x.active) {
                    return;
                }
                // ainda em cima do mini player (ex.: borda da pílula): não fecha
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                if d.player_hit((pt.x - d.pos.0) as f32, (pt.y - d.pos.1) as f32).is_some() {
                    track_leave(hwnd);
                    return;
                }
                d.mouse = None;
                d.pressed = None;
                d.hover_slot = None;
                d.player_slot = None;
                let _ = KillTimer(hwnd, T_PEEK);
                d.kick();
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            with(|d| {
                if d.player_hit(x, y).is_some() {
                    return;
                }
                let kinds = d.kinds();
                d.pressed = dock::hit(&d.rects, &kinds, x, y, &d.bar);
                let _ = KillTimer(hwnd, T_PEEK);
                if let Some(ai) = d.pressed.and_then(|i| d.app_at(i)).filter(|ai| !d.apps[*ai].leaving && d.apps[*ai].group.is_empty()) {
                    let key = d.apps[ai].key.clone();
                    d.drag = Some(Drag { ai, key, start: (x, y), active: false, out: false, changed: false, merge: None });
                    SetCapture(hwnd);
                }
                d.paint();
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            let act = with(|d| {
                if let Some(b) = d.player_hit(x, y) {
                    d.drag_end();
                    d.pressed = None;
                    // ⏮ ⏯ ⏭
                    return (b.map(|b| Do::Main(match b { 0 => 6, 1 => 4, _ => 5 })), d.main);
                }
                let dragged = d.drag.as_ref().is_some_and(|x| x.active);
                d.drag_end();
                let was = d.pressed.take();
                let r = if dragged {
                    None
                } else {
                    let kinds = d.kinds();
                    let at = dock::hit(&d.rects, &kinds, x, y, &d.bar);
                    if at.is_some() && at != was {
                        crate::log("dock: clique ignorado (apertou e soltou em lugares diferentes)");
                    }
                    let r = at.filter(|i| Some(*i) == was).and_then(|i| d.click(i));
                    // clique fecha as miniaturas (a pilha abre/fecha no próprio clique)
                    if !matches!(r, Some(Do::Stack(_) | Do::AppFolder(_) | Do::TrayPanel | Do::Calendar)) {
                        d.close_panel();
                    }
                    r
                };
                d.kick();
                (r, d.main)
            });
            match act {
                Some((Some(a), main)) => run(a, main),
                None => {
                    crate::log("dock: clique ignorado (dock ocupada)");
                    let _ = ReleaseCapture(); // não deixa o mouse preso à dock
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            with(|d| {
                if d.drag.as_ref().is_some_and(|x| !x.active) && HWND(lp.0 as _) != hwnd {
                    d.drag = None;
                }
            });
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            // meio: abre outra janela do app
            let (x, y) = xy(lp);
            let path = with(|d| {
                let kinds = d.kinds();
                let i = dock::hit(&d.rects, &kinds, x, y, &d.bar)?;
                let ai = d.app_at(i)?;
                if own_explorer(&d.apps[ai]) {
                    return Some("::explorer".to_string());
                }
                let a = &mut d.apps[ai];
                // pasta de apps ("@...") não é programa: não tenta abrir
                (!a.path.is_empty() && !a.spacer() && !a.leaving && !a.appfolder()).then(|| {
                    a.launched = Some(Instant::now());
                    a.path.clone()
                })
            })
            .flatten();
            if let Some(p) = path {
                with(|d| d.kick());
                if p == "::explorer" {
                    run(Do::Explorer, HWND::default());
                } else {
                    launch(&p);
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = xy(lp);
            let i = with(|d| {
                let kinds = d.kinds();
                dock::hit(&d.rects, &kinds, x, y, &d.bar)
            })
            .flatten();
            if let Some(i) = i {
                context_menu(hwnd, i);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as i16 as i32;
            let (sx, sy) = xy(lp);
            let act = with(|d| {
                let (x, y) = (sx - d.pos.0 as f32, sy - d.pos.1 as f32);
                let kinds = d.kinds();
                let i = dock::hit(&d.rects, &kinds, x, y, &d.bar)?;
                // setinha da bandeja: volume geral (a ilha mostra a barra)
                if kinds.get(i) == Some(&Kind::Tray) {
                    return Some(Do::Main(8));
                }
                let ai = d.app_at(i)?;
                let a = &d.apps[ai];
                if a.leaving || !a.group.is_empty() {
                    return None;
                }
                let music = d.media.as_ref().is_some_and(|m| a.matches(&m.app));
                if a.wins.len() >= 2 && !music {
                    // várias janelas: a roda passa por elas
                    let fg = GetAncestor(GetForegroundWindow(), GA_ROOTOWNER);
                    let n = a.wins.len();
                    let cur = a.wins.iter().position(|w| *w == fg);
                    let next = match cur {
                        Some(p) if delta < 0 => (p + 1) % n,
                        Some(p) => (p + n - 1) % n,
                        None => 0,
                    };
                    return Some(Do::Activate(a.wins[next]));
                }
                // senão: volume do app
                let hint = if music { d.media.as_ref().map(|m| m.app.clone()).unwrap_or_default() } else if !a.exe.is_empty() { a.exe.clone() } else if a.path.is_empty() { a.name.clone() } else { a.path.clone() };
                *WHEEL_APP.lock().unwrap() = hint;
                Some(Do::Main(7))
            })
            .flatten();
            match act {
                Some(Do::Main(n @ (7 | 8))) => {
                    let main = with(|d| d.main).unwrap_or_default();
                    let _ = PostMessageW(main, WM_DOCK, WPARAM(n), LPARAM(delta as isize));
                }
                Some(a) => run(a, HWND::default()),
                None => {}
            }
            LRESULT(0)
        }
        WM_TRASH => {
            with(|d| {
                if d.check_trash() {
                    d.paint();
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            match wp.0 {
                T_ANIM => {
                    let go = with(|d| d.step()).unwrap_or(false);
                    if !go {
                        with(|d| d.anim = false);
                        let _ = KillTimer(hwnd, T_ANIM);
                    }
                }
                T_REFRESH => {
                    // tela cheia primeiro: é barato e decide o resto do tique
                    let (plan, back) = with(|d| {
                        d.ticks += 1;
                        let back = d.update_fullscreen() && !d.fullscreen;
                        (tick_plan(d.ticks, d.fullscreen, back), back)
                    })
                    .unwrap_or((tick_plan(0, false, false), false));
                    // bandeja: a barra do Windows aparece um pouco (enquanto o mouse estiver nela)
                    let peek = *TRAY_PEEK.lock().unwrap();
                    if let Some(t) = peek {
                        let over = taskbars().first().is_some_and(|b| {
                            let (mut rc, mut pt) = (RECT::default(), POINT::default());
                            GetWindowRect(*b, &mut rc).is_ok() && GetCursorPos(&mut pt).is_ok() && pt.y >= rc.top - 8 && pt.x >= rc.left && pt.x < rc.right
                        });
                        if over {
                            *TRAY_PEEK.lock().unwrap() = Some(Instant::now());
                        } else if t.elapsed().as_secs() >= 12 {
                            *TRAY_PEEK.lock().unwrap() = None;
                            if with(|d| d.cfg.dock_hide_taskbar).unwrap_or(false) {
                                set_taskbar(true);
                            }
                        }
                    } else if plan.taskbar && TASKBAR_HIDDEN.load(Ordering::Relaxed) {
                        // o Explorer às vezes mostra a barra de novo (reiniciou, mudou a tela)
                        set_taskbar(true);
                    }
                    if plan.work {
                        with(|d| {
                            let files = d.cfg.dock_files && crate::explorer::is_open() != d.files_open;
                            d.files_open = crate::explorer::is_open();
                            let tick = d.tick_clock() | d.check_trash() | d.sample_load() | d.update_stacks() | files;
                            // voltou da tela cheia: lugar e desenho de novo (ficaram parados)
                            if (plan.windows && d.refresh()) || back {
                                d.place();
                                d.paint();
                            } else if tick && !d.anim {
                                d.paint();
                            }
                            d.update_spin();
                        });
                    }
                }
                T_FADE => {
                    with(|d| d.fade_step());
                }
                T_LIVE => {
                    let _ = KillTimer(hwnd, T_LIVE);
                    with(|d| d.start_live());
                }
                T_GENIE => {
                    if !with(|d| d.genie_frame()).unwrap_or(false) {
                        let _ = KillTimer(hwnd, T_GENIE);
                    }
                }
                T_MERGE => {
                    let _ = KillTimer(hwnd, T_MERGE);
                    with(|d| d.paint());
                }
                T_SOON => {
                    let _ = KillTimer(hwnd, T_SOON);
                    with(|d| {
                        // trocou o foco: entra/sai da tela cheia na hora. Escondida, a lista
                        // de janelas espera (ao sair da tela cheia ela é relida inteira).
                        let changed = d.update_fullscreen();
                        if d.fullscreen {
                            return;
                        }
                        if d.refresh() || changed {
                            d.place();
                            d.update_spin();
                            d.paint();
                        }
                    });
                }
                T_EDGE => {
                    with(|d| d.edge_check());
                }
                T_PEEK => {
                    let _ = KillTimer(hwnd, T_PEEK);
                    with(|d| {
                        if d.drag.as_ref().is_some_and(|x| x.active) || d.pressed.is_some() || d.mouse.is_none() {
                            return;
                        }
                        if let Some(ai) = d.hover_slot.and_then(|i| d.app_at(i)) {
                            if !d.apps[ai].folder {
                                d.show_peek(ai);
                                d.kick();
                            }
                        }
                    });
                }
                T_SPIN => {
                    with(|d| {
                        let dt = d.spin_last.elapsed().as_secs_f32().min(0.2);
                        d.spin_last = Instant::now();
                        if d.media.as_ref().is_some_and(|m| m.playing) {
                            // uma volta a cada 10 s
                            d.spin = (d.spin + dt * std::f32::consts::TAU / 10.0) % std::f32::consts::TAU;
                        }
                        if !d.anim {
                            d.paint();
                        }
                    });
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_APPBAR => {
            if wp.0 as u32 == ABN_POSCHANGED as u32 {
                with(|d| {
                    d.place();
                    d.paint();
                });
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
            with(|d| {
                d.scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
                d.r.set_scale(d.scale);
                if let Some(p) = d.panel.as_mut() {
                    p.r.set_scale(d.scale);
                }
                // WM_SETTINGCHANGE chega à toa: só tela/DPI refazem os ícones que falharam antes
                if msg != WM_SETTINGCHANGE {
                    d.close_panel();
                    d.tried.clear();
                }
                d.blur_rect = (-1, 0, 0, 0);
                d.place();
                d.paint();
            });
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub(super) unsafe extern "system" fn panel_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            with(|d| {
                let hit = d.panel_hit(x, y);
                let Some(p) = d.panel.as_mut() else { return };
                p.away = None;
                if p.hover != hit {
                    if p.hover.is_none() {
                        track_leave(hwnd);
                    }
                    p.hover = hit;
                    d.paint_panel();
                    d.live_hover(hit);
                }
            });
            // arrastar um arquivo da pilha para fora
            let out = with(|d| {
                let (i, sx, sy) = d.panel_press?;
                if wp.0 & 1 == 0 {
                    d.panel_press = None;
                    return None;
                }
                if ((x - sx).powi(2) + (y - sy).powi(2)).sqrt() < 6.0 * d.scale {
                    return None;
                }
                d.panel_press = None;
                match d.panel.as_ref()?.mode.as_ref()? {
                    Mode::Stack { dir, files, .. } => Some((dir.clone(), files.get(i)?.0.clone())),
                    _ => None,
                }
            })
            .flatten();
            if let Some((dir, file)) = out {
                DRAG_OUT.store(true, Ordering::Relaxed);
                crate::explorer::dnd::drag_out(hwnd, &dir, &[file]);
                DRAG_OUT.store(false, Ordering::Relaxed);
                with(|d| d.close_panel());
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            with(|d| {
                let hit = d.panel_hit(x, y).filter(|i| *i != usize::MAX);
                let stack = matches!(d.panel.as_ref().and_then(|p| p.mode.as_ref()), Some(Mode::Stack { .. }));
                d.panel_press = hit.filter(|_| stack).map(|i| (i, x, y));
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            with(|d| {
                d.stop_live();
                let _ = KillTimer(d.hwnd, T_LIVE);
                let Some(p) = d.panel.as_mut() else { return };
                p.hover = None;
                if p.mode.is_some() {
                    d.paint_panel();
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let (x, y) = xy(lp);
            // app dentro de uma pasta de apps
            let member = with(|d| {
                let i = d.panel_hit(x, y)?;
                match d.panel.as_ref()?.mode.as_ref()? {
                    Mode::Apps { key, items, .. } => items.get(i).map(|it| (key.clone(), it.0.clone(), it.1.clone())),
                    _ => None,
                }
            })
            .flatten();
            if let Some((key, name, path)) = member {
                let dock = with(|d| d.hwnd).unwrap_or(hwnd);
                match popup(dock, &[(1, &format!("Abrir {name}"), true), (2, "Tirar da pasta", true)]) {
                    1 => launch(&path),
                    2 => {
                        with(|d| d.folder_remove(&key, &path));
                    }
                    _ => {}
                }
                return LRESULT(0);
            }
            let target = with(|d| {
                let i = d.panel_hit(x, y)?;
                match d.panel.as_ref()?.mode.as_ref()? {
                    Mode::Tray { apps, .. } => apps.get(i).cloned(),
                    _ => None,
                }
            })
            .flatten();
            if target.as_ref().is_some_and(|(_, e)| is_own_exe(e)) {
                with(|d| d.close_panel());
                let main = with(|d| d.main).unwrap_or(hwnd);
                run(Do::IlhotaMenu, main);
                return LRESULT(0);
            }
            if let Some((name, exe)) = target {
                let dock = with(|d| d.hwnd).unwrap_or(hwnd);
                match popup(dock, &[(1, &format!("Abrir {name}"), true), (2, "Forçar encerrar", true)]) {
                    1 => launch(&pin_form(&exe)),
                    2 => {
                        if confirma_forcar(dock, &name) {
                            kill_exe(&exe);
                            with(|d| d.close_panel());
                        }
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            let (x, y) = xy(lp);
            let act = with(|d| {
                d.panel_press = None;
                d.stop_live();
                (d.panel_click(x, y, msg == WM_MBUTTONUP), d.main)
            });
            if let Some((Some(a), main)) = act {
                run(a, main);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub(super) unsafe extern "system" fn genie_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub(super) unsafe extern "system" fn blur_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        // fundo transparente: o desfoque aparece
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let _ = FillRect(dc, &ps.rcPaint, HBRUSH(GetStockObject(BLACK_BRUSH).0));
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
