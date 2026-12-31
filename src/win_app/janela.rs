//! Procedimentos de janela: a ilha (wndproc) e a sombra.

use super::*;

fn xy(l: LPARAM) -> (f32, f32) {
    ((l.0 & 0xffff) as i16 as f32, ((l.0 >> 16) & 0xffff) as i16 as f32)
}

pub(super) unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => {
            let editing = with_app(|a| a.typing()).unwrap_or(false);
            return LRESULT(if editing { MA_ACTIVATE } else { MA_NOACTIVATE } as isize);
        }
        WM_LBUTTONDOWN => {
            let (x, y) = xy(lp);
            with_app(|a| a.mouse_down(x, y));
        }
        WM_CHAR => {
            with_app(|a| a.key_char(wp.0 as u32));
        }
        WM_KEYDOWN => {
            let handled = with_app(|a| a.key_down(wp.0 as u16)).unwrap_or(false);
            if !handled {
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
        }
        WM_KILLFOCUS => {
            with_app(|a| {
                // clicou fora: o lançador fecha (como o do Windows)
                if a.launcher.is_some() {
                    a.close_launcher();
                }
                a.end_edit(true);
                if let Some(c) = a.compose.as_mut() {
                    c.editing = false;
                    a.end_keyboard();
                    a.paint();
                }
            });
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy(lp);
            with_app(|a| a.mouse_move(x, y));
            // no Linux quem começa o arrasto é a janela (linux/ilha.rs)
            #[cfg(windows)]
            if let Some(items) = with_app(|a| a.shelf_drag.take()).flatten() {
                // o Windows roda o laço do arrasto aqui dentro: fora do empréstimo do App
                let folder = items[0].parent().map(|p| p.to_path_buf()).unwrap_or_default();
                shelf::DRAGGING_OUT.store(true, std::sync::atomic::Ordering::Relaxed);
                explorer::dnd::drag_out(hwnd, &folder, &items);
                shelf::DRAGGING_OUT.store(false, std::sync::atomic::Ordering::Relaxed);
                with_app(|a| a.after_shelf_drag());
            }
        }
        privacy::WM_PRIVACY => {
            with_app(|a| a.privacy_changed());
        }
        shelf::WM_SHELF => {
            with_app(|a| a.shelf_msg(wp.0));
        }
        transfer::WM_TRANSFER => {
            with_app(|a| a.poll_transfers());
        }
        battery::WM_BATTERY => {
            with_app(|a| a.battery_changed());
        }
        spotify::WM_SPOTIFY => {
            with_app(|a| a.spotify_changed());
        }
        api::WM_ACTIVITY => {
            with_app(|a| a.activity_changed());
        }
        github::WM_GITHUB => {
            with_app(|a| a.github_changed());
        }
        WM_MOUSELEAVE => {
            with_app(|a| a.mouse_leave());
        }
        WM_CAPTURECHANGED => {
            // perdeu o mouse no meio do arrasto (Alt+Tab etc.): fica onde está
            with_app(|a| {
                if let Some(m) = a.mv.take() {
                    if m.active {
                        a.finish_move();
                    }
                }
            });
        }
        install::WM_QUIT_APP => {
            queda::saindo(); // instalador/atualização fechando: queda agora não reabre
            let _ = DestroyWindow(hwnd);
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_LAUNCHER => {
            with_app(|a| a.toggle_launcher());
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_OCR => {
            with_app(|a| a.start_ocr());
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_COLOR => {
            with_app(|a| if a.picker.is_some() { a.picker_done(true) } else { a.start_picker() });
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_AUDIO => {
            with_app(|a| a.switch_output(""));
        }
        football::WM_FOOTBALL => {
            with_app(|a| a.football_changed());
        }
        home::WM_HOME => {
            with_app(|a| a.home_changed());
        }
        WM_WIN_E => {
            // Win+E: o nosso explorador, na pasta de sempre
            with_app(|a| explorer::toggle(a.theme.accent));
        }
        // botão do gerenciador de tarefas: fora do with_app, criar a janela manda mensagens para a ilha
        dock_win::WM_DOCK if wp.0 == 10 => {
            let accent = with_app(|a| a.theme.accent).unwrap_or(ui::COR_DESTAQUE_PADRAO);
            crate::tarefas::janela::abrir(accent);
        }
        // botão das Páginas: idem (CreateWindow e SetForegroundWindow mandam mensagens de volta)
        dock_win::WM_DOCK if wp.0 == 11 => {
            let pal = with_app(|a| crate::paginas::cores::Pal::do_config(&a.cfg)).unwrap_or_else(|| crate::paginas::cores::Pal::do_config(&config::load().0));
            crate::paginas::janela::abrir(pal);
        }
        // botão dos Papéis de parede e comando do lançador: idem
        #[cfg(windows)]
        dock_win::WM_DOCK if wp.0 == 12 => {
            let accent = with_app(|a| a.theme.accent).unwrap_or(ui::COR_DESTAQUE_PADRAO);
            crate::papel::janela::abrir(accent);
        }
        dock_win::WM_DOCK => {
            with_app(|a| match wp.0 {
                1 => a.open_launcher(),
                // a dock salvou os fixados: não perder na próxima vez que a ilha salvar
                3 => {
                    let c = config::load().0;
                    a.cfg.dock_apps = c.dock_apps;
                    a.cfg.dock_groups = c.dock_groups;
                }
                // mini player / menu da dock
                4 => a.media.send(media::Cmd::TogglePlay),
                5 => a.media.send(media::Cmd::Next),
                6 => a.media.send(media::Cmd::Prev),
                // roda do mouse em cima de um app: volume dele
                7 => a.dock_wheel(lp.0 as i32),
                // menu do relógio: começa/pausa o foco
                9 => a.toggle_focus(),
                // roda na setinha da bandeja: volume geral
                8 => {
                    if let Some(au) = a.audio.as_ref() {
                        au.change(0.02 * (lp.0 as i32 as f32 / 120.0));
                        if let Some((v, m)) = au.get() {
                            a.show_osd(OsdKind::Volume, v, m);
                        }
                    }
                }
                n if n > 100 => dock_win::open_nth(n - 100),
                _ => {
                    a.open_settings();
                    a.set_view.cat = settings::DOCK_CAT;
                    a.set_view.scroll = 0.0;
                    a.paint();
                }
            });
        }
        quotes::WM_QUOTES => {
            with_app(|a| a.quotes_changed());
        }
        discord::WM_DISCORD => {
            with_app(|a| a.discord_changed());
        }
        ocr::WM_OCR => {
            with_app(|a| a.ocr_done());
        }
        ask::WM_ASK => {
            with_app(|a| a.ask_done());
        }
        WM_LAUNCH_INDEX => {
            with_app(|a| a.launcher_search());
        }
        WM_LAUNCH_PREVIA => {
            with_app(|a| a.previa_chegou());
        }
        obs::WM_OBS => {
            with_app(|a| a.obs_changed());
        }
        WM_PHONE => {
            with_app(|a| a.phone_changed());
        }
        WM_UPDATE => {
            with_app(|a| a.update_changed());
        }
        0x0218 /* WM_POWERBROADCAST */ if wp.0 == 0x000A /* PBT_APMPOWERSTATUSCHANGE */ => {
            with_app(|a| a.power_changed());
        }
        WM_CLIPBOARDUPDATE => {
            with_app(|a| a.clipboard_changed());
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_EXPLORER => {
            let accent = with_app(|a| a.theme.accent).unwrap_or(ui::COR_DESTAQUE_PADRAO);
            explorer::toggle(accent);
        }
        frames::WM_FRAME => {
            with_app(|a| a.frame());
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) & 0xffff) as u16 as i16;
            with_app(|a| a.wheel(delta));
        }
        WM_VOLKEY => {
            with_app(|a| a.volume_key(wp.0 as u16));
        }
        audio::WM_VOLUME => {
            let v = wp.0 as f32 / 1000.0;
            let m = lp.0 != 0;
            with_app(|a| a.show_osd(OsdKind::Volume, v, m));
        }
        audio::WM_AUDIO_DEVICE => {
            with_app(|a| {
                if let Some(au) = a.audio.as_mut() {
                    au.rebind();
                }
            });
        }
        audio::WM_BRIGHTNESS => {
            let b = wp.0 as f32 / 100.0;
            with_app(|a| a.show_osd(OsdKind::Brightness, b, false));
        }
        WM_LBUTTONUP => {
            let (x, y) = xy(lp);
            with_app(|a| a.click(x, y));
        }
        WM_RBUTTONUP => {
            let (x, y) = xy(lp);
            with_app(|a| a.right_click(x, y));
        }
        sys::WM_SYS => {
            with_app(|a| a.sys_changed());
        }
        WM_TIMER => {
            let id = wp.0;
            with_app(|a| match id {
                T_HOVER => {
                    let _ = KillTimer(hwnd, T_HOVER);
                    a.animate_to(1.0);
                }
                T_LEAVE => {
                    let _ = KillTimer(hwnd, T_LEAVE);
                    a.animate_to(0.0);
                    if a.cfg.auto_hide {
                        a.paint();
                    }
                }
                T_TICK => {
                    if a.cfg.modules.system || a.cfg.modules.battery {
                        a.sampler.sample();
                    }
                    if a.tab == Tab::Controls && a.open.value > 0.5 {
                        // enumerar as sessões de áudio custa: a cada 3 s basta (o mixer também atualiza em eventos)
                        a.mixer_ticks = a.mixer_ticks.wrapping_add(1);
                        if a.mixer_ticks % 3 == 0 {
                            a.refresh_mixer();
                        }
                        if a.cfg.temps {
                            a.sample_temps();
                        }
                    }
                    #[cfg(target_os = "linux")]
                    if a.tab == Tab::Battery && a.open.value > 0.5 && crate::linux::energia::velho() {
                        crate::linux::energia::atualizar(crate::linux::energia::repintar_ilha);
                    }
                    if a.cfg.net_speed && a.open.value > 0.5 {
                        a.net.sample();
                    }
                    a.leave_watchdog();
                    if !a.animating() {
                        a.paint();
                    }
                }
                T_CONFIG => {
                    let _ = KillTimer(hwnd, T_CONFIG);
                    // a pasta tem log, token e notas: só recarrega quando o próprio config.toml mudou
                    let mtime = std::fs::metadata(config::path()).and_then(|m| m.modified()).ok();
                    if mtime != a.cfg_mtime {
                        a.cfg_mtime = mtime;
                        a.reload_config();
                    }
                }
                T_CLAUDE => a.claude_rotate(),
                T_LAYOUT => a.layout_tick(),
                T_PICKER => a.picker_done(false),
                T_NET => a.net_tick(),
                T_TRANSFER => a.poll_transfers(),
                T_QUICK => a.quick_tick(),
                T_ACTIVITY => a.activity_tick(),
                T_FACE => a.face_tick(),
                T_CAPTURE => {
                    a.capture_tries += 1;
                    if a.capture_pending.is_none() || a.try_capture() || a.capture_tries >= 20 {
                        if a.capture_pending.is_some() && a.capture_tries >= 20 {
                            log("captura: a imagem não chegou na área de transferência");
                        }
                        let _ = KillTimer(hwnd, T_CAPTURE);
                    }
                }
                T_OBS => {
                    if obs::faixa().is_none() {
                        let _ = KillTimer(hwnd, T_OBS);
                    } else if !a.animating() {
                        a.paint();
                    }
                }
                T_CALL => {
                    if a.call.is_none() {
                        let _ = KillTimer(hwnd, T_CALL);
                    } else {
                        if a.open.value > 0.5 {
                            a.mic_muted = audio::mic_mute(false).unwrap_or(a.mic_muted);
                        }
                        if !a.animating() {
                            a.paint();
                        }
                    }
                }
                T_MINUTE => {
                    a.schedule_minute();
                    a.break_check();
                    a.notes_due();
                    a.join_check();
                    a.morning_check();
                    a.temp_check();
                    a.weather_peek();
                    a.bat_minutes += 1;
                    if a.bat_minutes % 5 == 0 {
                        a.batteries.refresh(0);
                    }
                    if !a.claude_sess.is_empty() {
                        a.update_claude(); // limpa conversas esquecidas
                    }
                    if !a.animating() {
                        a.paint();
                    }
                }
                T_FG_RECHECK => {
                    let _ = KillTimer(hwnd, T_FG_RECHECK);
                    a.check_fullscreen();
                }
                T_MARQUEE => a.marquee_tick(),
                T_LYRIC => {
                    if !a.animating() {
                        a.paint(); // paint reagenda para a próxima linha
                    } else {
                        a.schedule_lyric();
                    }
                }
                T_FOCUS => a.focus_tick(),
                T_REMIND => a.check_reminders(),
                T_GAME => a.game_tick(),
                T_SAVE => {
                    let _ = KillTimer(hwnd, T_SAVE);
                    if a.dragging.is_none() {
                        a.save_settings();
                    } else {
                        SetTimer(hwnd, T_SAVE, 600, None);
                    }
                }
                T_OSD => {
                    let _ = KillTimer(hwnd, T_OSD);
                    if a.osd.go(0.0) {
                        a.start_anim();
                    }
                }
                _ => {}
            });
        }
        media::WM_MEDIA => {
            with_app(|a| a.media_changed());
        }
        weather::WM_WEATHER => {
            with_app(|a| {
                a.weather_now = a.weather.state.lock().unwrap().clone();
                a.rain_check();
                if !a.animating() {
                    a.paint();
                }
            });
        }
        lyrics::WM_LYRICS => {
            with_app(|a| a.lyrics_arrived());
        }
        gcal::WM_CAL => {
            with_app(|a| a.calendar_changed());
        }
        #[cfg(windows)]
        crate::remoto::anfitriao::ilha::WM_REMOTO if wp.0 == 1 => crate::remoto::anfitriao::ilha::menu(hwnd),
        #[cfg(windows)]
        crate::remoto::anfitriao::ilha::WM_REMOTO => {
            while let Some((titulo, sub)) = crate::remoto::anfitriao::ilha::aviso() {
                with_app(|a| {
                    let tab = a.tab;
                    a.show_notice(ui::G_INFO, titulo, sub, tab);
                });
            }
        }
        #[cfg(windows)]
        crate::papel::motor::WM_PAPEL => {
            if let Some((titulo, sub)) = crate::papel::guarda::aviso(wp.0, lp.0 as usize) {
                with_app(|a| {
                    let tab = a.tab;
                    a.show_notice(ui::G_BELL, titulo, sub, tab);
                });
            }
        }
        api::WM_API => {
            with_app(|a| a.api_notices());
        }
        WM_FOREGROUND => {
            with_app(|a| {
                a.check_fullscreen();
                a.update_app_accent();
                // jogos costumam virar tela cheia logo depois de ganhar o foco
                SetTimer(hwnd, T_FG_RECHECK, 1500, None);
            });
        }
        WM_CONFIG_CHANGED => {
            SetTimer(hwnd, T_CONFIG, 200, None);
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
            with_app(|a| {
                a.layout();
                a.paint();
            });
        }
        tray::WM_TRAY => {
            let ev = (lp.0 & 0xffff) as u32;
            if ev == WM_RBUTTONUP || ev == WM_LBUTTONUP || ev == WM_CONTEXTMENU {
                let connected = with_app(|a| a.cal_state.connected).unwrap_or(false);
                let upd: Option<Option<String>> = with_app(|a| a.updater.as_ref().map(|u| u.ready.lock().unwrap().as_ref().map(|(v, _)| v.clone()))).flatten();
                let profile = with_app(|a| a.cfg.profile.clone()).unwrap_or_default();
                match tray::menu(hwnd, connected, upd.as_ref().map(|o| o.as_deref()), &profile) {
                    tray::CMD_PROFILE_NORMAL => {
                        with_app(|a| a.set_profile("normal"));
                    }
                    tray::CMD_PROFILE_WORK => {
                        with_app(|a| a.set_profile("trabalho"));
                    }
                    tray::CMD_PROFILE_GAME => {
                        with_app(|a| a.set_profile("jogo"));
                    }
                    tray::CMD_CAPTURE => {
                        with_app(|a| a.start_capture());
                    }
                    tray::CMD_UPDATE => {
                        let p = with_app(|a| a.updater.as_ref().and_then(|u| u.ready.lock().unwrap().as_ref().map(|(_, p)| p.clone()))).flatten();
                        if let Some(p) = p {
                            update::apply(&p);
                        }
                    }
                    tray::CMD_CHECK_UPDATE => {
                        with_app(|a| {
                            if let Some(u) = &a.updater {
                                u.check_now();
                            }
                        });
                    }
                    tray::CMD_CAL_CONNECT => {
                        with_app(|a| {
                            if a.cfg.google_client_id.is_empty() {
                                open(&config::path());
                            } else {
                                a.cal.send(gcal::Cmd::Connect);
                            }
                        });
                    }
                    tray::CMD_CAL_DISCONNECT => {
                        with_app(|a| a.cal.send(gcal::Cmd::Disconnect));
                    }
                    tray::CMD_EXPLORER => {
                        let accent = with_app(|a| a.theme.accent).unwrap_or(ui::COR_DESTAQUE_PADRAO);
                        explorer::toggle(accent);
                    }
                    tray::CMD_CONNECTIONS => {
                        let accent = with_app(|a| a.theme.accent).unwrap_or(ui::COR_DESTAQUE_PADRAO);
                        crate::conexoes::janela::abrir(accent);
                    }
                    #[cfg(windows)]
                    tray::CMD_PAPEIS => {
                        let accent = with_app(|a| a.theme.accent).unwrap_or(ui::COR_DESTAQUE_PADRAO);
                        crate::papel::janela::abrir(accent);
                    }
                    tray::CMD_SETTINGS => {
                        with_app(|a| a.open_settings());
                    }
                    tray::CMD_EDIT => open(&config::path()),
                    tray::CMD_FOLDER => open(&config::dir()),
                    tray::CMD_RELOAD => {
                        with_app(|a| a.reload_config());
                    }
                    tray::CMD_QUIT => {
                        queda::saindo();
                        let _ = DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
        }
        WM_ENDSESSION => {
            // fim da sessão do Windows (sair/desligar): não reabre
            if wp.0 != 0 {
                // o processo pode morrer antes do WM_DESTROY: salva o que está pendente (save adiado de 600 ms)
                with_app(|a| a.save_settings());
                crate::paginas::janela::salvar_tudo();
                queda::saindo();
                #[cfg(windows)]
                crate::papel::guarda::encerrar();
                #[cfg(windows)]
                crate::remoto::anfitriao::ilha::encerrar();
            }
        }
        WM_DESTROY => {
            // mudanças dos últimos 600 ms ainda não gravadas (o timer de salvar morre com a janela)
            with_app(|a| a.save_settings());
            crate::paginas::janela::salvar_tudo();
            queda::saindo();
            #[cfg(windows)]
            crate::papel::guarda::encerrar();
            #[cfg(windows)]
            crate::remoto::anfitriao::ilha::encerrar();
            dock_win::shutdown();
            HOOK_ON.store(false, Ordering::Relaxed);
            #[cfg(windows)]
            with_app(|a| {
                if !a.kb_hook.is_invalid() {
                    let _ = UnhookWindowsHookEx(a.kb_hook);
                }
            });
            tray::remove(hwnd);
            PostQuitMessage(0);
        }
        _ => {
            let tc = with_app(|a| a.taskbar_created).unwrap_or(0);
            if tc != 0 && msg == tc {
                tray::add(hwnd); // o Explorer reiniciou
            }
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
    }
    LRESULT(0)
}

#[cfg(windows)]
pub(super) unsafe extern "system" fn shadow_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}
