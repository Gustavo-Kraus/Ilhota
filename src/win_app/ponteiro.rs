//! Mouse na ilha: passar por cima, sair, arrastar a ilha de lugar, clique e clique direito.

use super::*;

/// Instante Unix de amanhã às 9h (hora local).
fn tomorrow_9(now: i64) -> i64 {
    let t = unsafe { GetLocalTime() };
    let since_midnight = t.wHour as i64 * 3600 + t.wMinute as i64 * 60 + t.wSecond as i64;
    now - since_midnight + 24 * 3600 + 9 * 3600
}

impl App {
    /// O Windows às vezes não avisa que o mouse saiu (depois de clicar e soltar
    /// fora, por exemplo) e a ilha ficava aberta. Com ela aberta, confere a cada
    /// segundo; dois seguidos com o mouse fora = saiu.
    pub(super) fn leave_watchdog(&mut self) {
        let busy = self.open.to < 0.5 || self.mv.is_some() || self.dragging.is_some() || self.shelf_drag.is_some() || self.shelf_hover;
        if busy || self.settings_open() || self.compose.is_some() || self.launcher.is_some() || self.phone_reply.is_some() || self.note_edit.is_some() {
            self.outside_ticks = 0;
            return;
        }
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let s = self.r.scale;
        let shape = ui::island_shape(&self.cfg, s, self.r.width as f32, self.open.value, self.mix.value.max(self.claude_mix.value), self.fit_w.value, self.osd.value, self.osd_kind == OsdKind::Notice, self.lyrics_mix.value, self.set_mix.value, self.size_mix.value);
        let r = shape.rect;
        let m = 8.0 * s;
        let (x, y) = ((p.x - self.win_x) as f32, (p.y - self.win_y) as f32);
        let inside = x >= r.x - m && x <= r.x + r.w + m && y >= r.y - m && y <= r.y + r.h + m;
        if inside {
            self.outside_ticks = 0;
            return;
        }
        self.outside_ticks += 1;
        if self.outside_ticks >= 2 {
            self.outside_ticks = 0;
            log("vigia: mouse fora da ilha sem aviso do sistema, fechando");
            self.mouse_leave();
        }
    }

    pub(super) fn mouse_move(&mut self, x: f32, y: f32) {
        if self.face_visible() {
            // os olhinhos seguem o mouse (relativo ao meio da ilha)
            let rel = (x - self.r.width as f32 / 2.0) / (70.0 * self.scale());
            if self.face.follow(Some(rel), Instant::now()) {
                self.update_live();
                if !self.live_on && !self.animating() {
                    self.paint();
                }
            }
        }
        let _ = y;
        if self.drag(x) || self.move_drag() {
            return;
        }
        if let Some((act, start)) = self.shelf_press {
            let mut p = POINT::default();
            let down = unsafe {
                let _ = GetCursorPos(&mut p);
                windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON.0 as i32) < 0
            };
            if !down {
                self.shelf_press = None;
            } else if (((p.x - start.x).pow(2) + (p.y - start.y).pow(2)) as f32).sqrt() > 6.0 * self.scale() {
                self.shelf_press = None;
                let items = self.shelf_paths(act);
                if !items.is_empty() {
                    self.shelf_drag = Some(items);
                }
                return;
            }
        }
        if !self.tracking {
            #[cfg(windows)]
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            #[cfg(windows)]
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking = true;
        }
        if !self.hovering {
            self.hovering = true;
            unsafe {
                let _ = KillTimer(self.hwnd, T_LEAVE);
                if !self.video {
                    SetTimer(self.hwnd, T_HOVER, self.cfg.hover_delay_ms.max(1), None);
                }
            }
            self.start_marquee();
            if self.cfg.auto_hide && self.open.value < 0.01 {
                self.paint(); // sai do modo invisível e mostra a pílula
            }
        } else {
            unsafe {
                let _ = KillTimer(self.hwnd, T_LEAVE);
            }
        }
        let h = self.hits.iter().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a);
        if h != self.hovered {
            self.hovered = h;
            if !self.animating() {
                self.paint();
            }
        }
    }

    pub(super) fn mouse_leave(&mut self) {
        self.face.follow(None, Instant::now());
        self.tracking = false;
        self.hovering = false;
        self.hovered = None;
        unsafe {
            let _ = KillTimer(self.hwnd, T_HOVER);
        }
        if self.settings_open() || self.compose.is_some() || self.launcher.is_some() || self.phone_reply.is_some() || self.note_edit.is_some() {
            self.paint(); // painel/formulário fica aberto até fechar
            return;
        }
        unsafe {
            SetTimer(self.hwnd, T_LEAVE, self.cfg.leave_delay_ms.max(1), None);
        }
    }

    pub(super) fn mouse_down(&mut self, x: f32, y: f32) {
        if let Some((_, act @ (Action::ShelfOpen(_) | Action::ShelfAll))) = self.hits.iter().find(|(r, _)| r.contains(x, y)).copied() {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
            }
            self.shelf_press = Some((act, p));
            return;
        }
        if let Some((rect, Action::SettingsSlider(i))) = self.hits.iter().find(|(r, _)| r.contains(x, y)).copied() {
            self.dragging = Some(i);
            unsafe {
                SetCapture(self.hwnd);
            }
            self.slider_to(i, rect, x);
            return;
        }
        if !self.cfg.lock_position && !self.typing() && self.game.is_none() {
            let mut p = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut p);
                SetCapture(self.hwnd);
            }
            self.mv = Some(MoveDrag { start: p, win: (self.win_x, self.win_y), active: false });
        }
    }

    /// Sempre o monitor principal: a ilha não migra para outro monitor (isso seria recurso novo).
    #[cfg(target_os = "linux")]
    pub(super) fn primary_rect() -> RECT {
        crate::linux::ilha::tela()
    }

    #[cfg(windows)]
    pub(super) fn primary_rect() -> RECT {
        unsafe {
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            mi.rcMonitor
        }
    }

    /// Arrastando a ilha: segue o mouse (gruda no meio da tela).
    fn move_drag(&mut self) -> bool {
        let Some(mut m) = self.mv else { return false };
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let s = self.scale();
        let (dx, dy) = (p.x - m.start.x, p.y - m.start.y);
        if !m.active {
            if ((dx * dx + dy * dy) as f32).sqrt() < 6.0 * s {
                return false;
            }
            m.active = true;
            self.mv = Some(m);
            unsafe {
                let _ = KillTimer(self.hwnd, T_HOVER);
            }
        }
        let mon = Self::primary_rect();
        let w = self.r.width;
        let mut x = (m.win.0 + dx).clamp(mon.left, (mon.right - w).max(mon.left));
        let mid = (mon.left + mon.right) / 2;
        if ((x + w / 2) - mid).abs() < (16.0 * s) as i32 {
            x = mid - w / 2;
        }
        let y = if self.cfg.mode == config::Mode::Island {
            let up = (self.cfg.offset_y * s) as i32;
            let down = ((80.0 - self.cfg.offset_y).max(0.0) * s) as i32;
            mon.top + dy.clamp(-up, down)
        } else {
            m.win.1
        };
        if (x, y) != (self.win_x, self.win_y) {
            self.win_x = x;
            self.win_y = y;
            self.paint();
        }
        true
    }

    /// Soltou: guarda a posição nova no config.
    pub(super) fn finish_move(&mut self) {
        let s = self.scale();
        let mon = Self::primary_rect();
        let w = self.r.width;
        let pos = ((self.win_x + w / 2 - mon.left) as f32 / (mon.right - mon.left).max(1) as f32).clamp(0.0, 1.0);
        let pos = (pos * 1000.0).round() / 1000.0;
        let dy = self.win_y - mon.top;
        if self.cfg.mode == config::Mode::Island && dy != 0 {
            let off = (self.cfg.offset_y + dy as f32 / s).clamp(0.0, 80.0).round();
            self.apply_setting("offset_y", serde_json::Value::from(off));
        }
        self.apply_setting("position_x", serde_json::Value::from(pos));
    }

    fn drag(&mut self, x: f32) -> bool {
        let Some(i) = self.dragging else { return false };
        // cada aplicação refaz a janela: no arraste, no máximo uma a cada 50 ms; o resto vai no solte
        if self.drag_at.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(50)) {
            self.drag_x = Some(x);
            return true;
        }
        self.drag_x = None;
        self.drag_at = Some(Instant::now());
        if let Some((rect, _)) = self.hits.iter().find(|(_, a)| *a == Action::SettingsSlider(i)).copied() {
            self.slider_to(i, rect, x);
        }
        true
    }

    pub(super) fn click(&mut self, x: f32, y: f32) {
        self.shelf_press = None;
        if let Some(m) = self.mv.take() {
            unsafe {
                let _ = ReleaseCapture();
            }
            if m.active {
                self.finish_move();
                return;
            }
        }
        if let Some(i) = self.dragging.take() {
            unsafe {
                let _ = ReleaseCapture();
            }
            // aplica o último valor que o limite de frequência segurou
            if let (Some(x), Some((rect, _))) = (self.drag_x.take(), self.hits.iter().find(|(_, a)| *a == Action::SettingsSlider(i)).copied()) {
                self.slider_to(i, rect, x);
            }
            self.drag_at = None;
            self.save_settings();
            return;
        }
        let hit = self.hits.iter().find(|(r, _)| r.contains(x, y)).copied();
        if self.set_view.editing.is_some() && !matches!(hit, Some((_, Action::SettingsText(_)))) {
            self.end_edit(true);
        }
        if self.compose.as_ref().is_some_and(|c| c.editing) && !matches!(hit, Some((_, Action::ComposeTitle))) {
            if let Some(c) = self.compose.as_mut() {
                c.editing = false;
            }
            self.end_keyboard();
        }
        if self.note_edit.is_some() && !matches!(hit, Some((_, Action::NoteNew))) {
            self.note_edit = None;
            self.end_keyboard();
        }
        let Some((rect, a)) = hit else {
            // aviso de atualização: instala só pelo texto "clique para atualizar", não pelo fundo da ilha
            if self.update_notice.is_some() && self.osd.value > 0.3 && self.osd_kind == OsdKind::Notice {
                let s = self.r.scale;
                let isl = ui::island_shape(&self.cfg, s, self.r.width as f32, self.open.value, self.mix.value.max(self.claude_mix.value), self.fit_w.value, self.osd.value, true, self.lyrics_mix.value, self.set_mix.value, self.size_mix.value).rect;
                if ui::aviso_sub_rect(isl, s).contains(x, y) {
                    if let Some(p) = self.update_notice.take() {
                        update::apply(&p);
                    }
                }
                return;
            }
            // aviso com destino (reunião, download): abre
            if self.notice_open.is_some() && self.osd.value > 0.3 && self.osd_kind == OsdKind::Notice {
                if let Some(t) = self.notice_open.take() {
                    launcher_sys::open(&t);
                }
                if self.osd.go(0.0) {
                    self.start_anim();
                }
                return;
            }
            // aviso de notificação: traz o app dela para frente
            if self.notice_app.is_some() && self.osd.value > 0.3 && self.osd_kind == OsdKind::Notice {
                if let Some(app) = self.notice_app.take() {
                    if dock_win::bring(&app) {
                        if self.osd.go(0.0) {
                            self.start_anim();
                        }
                        return;
                    }
                }
            }
            // clique no aviso do Claude: abre a janela dele
            if self.claude_notice && self.osd.value > 0.3 && self.osd_kind == OsdKind::Notice {
                self.claude_notice = false;
                claude::focus_window();
                if self.osd.go(0.0) {
                    self.start_anim();
                }
                return;
            }
            if self.open.value < 0.5 {
                // a ilha fechada mostrava uma atividade: abre direto nela
                if !self.act_list.is_empty() && self.transfers.is_empty() && self.claude_mix.value > 0.5 && self.claude_top().is_none() {
                    self.tab = Tab::Activity;
                }
                self.animate_to(1.0);
            }
            return;
        };
        if matches!(
            a,
            Action::SettingsClose | Action::SettingsCat(_) | Action::SettingsItem(_) | Action::SettingsSlider(_) | Action::SettingsChoice(..) | Action::SettingsText(_) | Action::SettingsPreset(..) | Action::SettingsExt(_)
        ) {
            self.settings_click(a, rect, x);
            return;
        }
        if matches!(
            a,
            Action::CalNew
                | Action::CalEdit(_)
                | Action::CalJoin(_)
                | Action::ComposeDelete
                | Action::CalMeetNow
                | Action::ComposeTitle
                | Action::ComposeDay(_)
                | Action::ComposeMonth(_)
                | Action::ComposeTime(_)
                | Action::ComposeDur(_)
                | Action::ComposeBefore(_)
                | Action::ComposeEvery(_)
                | Action::ComposeMeet
                | Action::ComposeCancel
                | Action::ComposeCreate
        ) {
            self.compose_action(a);
            return;
        }
        match a {
            Action::TourNext | Action::TourTry | Action::TourSkip => self.tour_action(a),
            Action::MixerSet(i) => {
                let inner = rect.inflate(-4.0 * self.r.scale);
                let v = ((x - inner.x) / inner.w.max(1.0)).clamp(0.0, 1.0);
                let v = (v * 50.0).round() / 50.0;
                if let (Some(au), Some(key)) = (self.audio.as_ref(), self.mixer_keys.get(i as usize)) {
                    if key.is_empty() {
                        au.set(v);
                    } else {
                        au.set_app(key, Some(v), false);
                    }
                }
                self.refresh_mixer();
                self.paint();
            }
            Action::MixerMute(i) => {
                if let (Some(au), Some(key)) = (self.audio.as_ref(), self.mixer_keys.get(i as usize)) {
                    if key.is_empty() {
                        au.toggle_mute();
                    } else {
                        au.set_app(key, None, true);
                    }
                }
                self.refresh_mixer();
                self.paint();
            }
            Action::NoteNew => {
                if self.note_edit.is_none() {
                    self.note_edit = Some((String::new(), 0));
                    self.begin_keyboard();
                }
                self.paint();
            }
            Action::NoteToggle(i) => {
                self.notes.toggle(i as usize);
                self.notes.save();
                self.paint();
            }
            Action::NoteRemind(i) => {
                let now = notes::now_unix();
                self.notes.cycle_reminder(i as usize, now, tomorrow_9(now));
                self.notes.save();
                self.paint();
            }
            Action::NoteRemove(i) => {
                self.notes.remove(i as usize);
                self.notes.save();
                self.paint();
            }
            Action::MicMute => {
                if let Some(m) = audio::mic_mute(true) {
                    self.mic_muted = m;
                }
                self.paint();
            }
            Action::Capture => self.start_capture(),
            Action::NoteClearDone => {
                self.notes.items.retain(|n| !n.done);
                self.notes.save();
                self.paint();
            }
            Action::Prev => self.media.send(Cmd::Prev),
            Action::TogglePlay => self.media.send(Cmd::TogglePlay),
            Action::Next => self.media.send(Cmd::Next),
            Action::Seek => {
                if let Some(m) = &self.now {
                    let inner = rect.inflate(-3.0 * self.r.scale);
                    let frac = ((x - inner.x) / inner.w.max(1.0)).clamp(0.0, 1.0) as f64;
                    self.media.send(Cmd::Seek(frac * m.duration));
                }
            }
            Action::Tab(Tab::Settings) => self.open_settings(),
            Action::Tab(tab) => {
                self.tab = tab;
                self.hovered = None;
                if tab == Tab::Controls {
                    self.refresh_mixer();
                }
                #[cfg(target_os = "linux")]
                if tab == Tab::Battery {
                    crate::linux::energia::atualizar(crate::linux::energia::repintar_ilha);
                }
                if tab == Tab::Ssh {
                    self.ssh_recarregar();
                }
                if tab == Tab::Today && self.cal_state.connected && self.cal_state.error.is_some() {
                    self.cal.send(gcal::Cmd::Refresh); // tenta de novo na hora
                }
                self.paint();
            }
            Action::Battery(alvo) => {
                if crate::bateria::clicar(alvo) {
                    self.paint();
                }
            }
            Action::ToggleBt => self.sys.send(sys::Cmd::ToggleBt),
            Action::ToggleWifi => self.sys.send(sys::Cmd::ToggleWifi),
            Action::OpenTaskMgr => launcher_sys::open("taskmgr.exe"),
            Action::OpenNet | Action::OpenNotifSettings => {
                if let Some(page) = a.settings_page() {
                    open_uri(page);
                }
            }
            Action::NotifRemove(id) => self.sys.send(sys::Cmd::RemoveNotif(id)),
            Action::ShelfOpen(i) => {
                if let Some(p) = self.shelf_items.get(i as usize) {
                    explorer::shell::open(p);
                }
            }
            Action::ShelfRemove(i) => {
                if (i as usize) < self.shelf_items.len() {
                    self.shelf_items.remove(i as usize);
                    shelf::save(&self.shelf_items);
                }
            }
            Action::ShelfClear => {
                self.shelf_items.clear();
                shelf::save(&self.shelf_items);
            }
            Action::ShelfAll => {}
            Action::SshOpen(i) => self.ssh_abrir(i as usize),
            Action::SshManage => crate::conexoes::janela::abrir(self.theme.accent),
            Action::QuickTimer => self.toggle_timer(),
            Action::HomeToggle(i) => {
                if let Some(e) = self.home_now.get(i as usize) {
                    self.home.toggle(&e.id);
                }
            }
            Action::DiscordConnect => self.discord.send(discord::Cmd::Connect),
            Action::DiscordMute => self.discord.send(discord::Cmd::ToggleMute),
            Action::DiscordDeaf => self.discord.send(discord::Cmd::ToggleDeaf),
            Action::DiscordForget => self.discord.send(discord::Cmd::Forget),
            Action::DiscordPortal => open_uri(discord::PORTAL),
            Action::PhoneFind => {
                if let Some(p) = &self.phone {
                    p.send(phone::Cmd::Announce);
                }
            }
            Action::PhonePair | Action::PhoneAccept | Action::PhoneReject | Action::PhoneUnpair | Action::PhoneMute => {
                let Some(d) = self.phone_current() else { return };
                let id = d.id.clone();
                if let Some(p) = &self.phone {
                    p.send(match a {
                        Action::PhonePair => phone::Cmd::Pair(id),
                        Action::PhoneAccept => phone::Cmd::Accept(id),
                        Action::PhoneReject => phone::Cmd::Reject(id),
                        Action::PhoneUnpair => phone::Cmd::Unpair(id),
                        _ => phone::Cmd::Mute(id),
                    });
                }
            }
            Action::PhoneDismiss(i) => {
                if let Some(d) = self.phone_current() {
                    if let Some(n) = d.notifs.get(i as usize) {
                        let (dev, id) = (d.id.clone(), n.id.clone());
                        if let Some(p) = &self.phone {
                            p.send(phone::Cmd::Dismiss { device: dev, id });
                        }
                    }
                }
            }
            Action::PhoneReply(i) => {
                if let Some(d) = self.phone_current() {
                    if let Some(rid) = d.notifs.get(i as usize).and_then(|n| n.reply_id.clone()) {
                        self.phone_reply = Some((d.id.clone(), rid, i as usize, String::new(), 0));
                        self.begin_keyboard();
                    }
                }
            }
            Action::PhoneSend => self.phone_send(),
            Action::LaunchItem(i) => {
                if let Some(l) = self.launcher.as_mut() {
                    l.escolher(i as usize);
                }
                self.launcher_run(false);
            }
            Action::LaunchApp(i) => {
                if let Some(l) = self.launcher.as_mut() {
                    l.painel.foco = Some(i as usize);
                }
                self.launcher_run(false);
            }
            Action::LaunchDo(2) => self.launcher_extra(lancador::LaunchExtra::Pin),
            Action::LaunchDo(n) => self.launcher_run(n == 1),
            Action::ActButton(i, b) => {
                if let Some(act) = self.act_list.get(i as usize) {
                    if let Some(btn) = act.buttons.get(b as usize) {
                        if !btn.open.is_empty() {
                            open_uri(&btn.open);
                        }
                        log(&format!("atividade: {} · clicou {}", act.id, btn.id));
                        self.acts.lock().unwrap().click(&act.id, &btn.id);
                    }
                }
            }
            Action::ActDismiss(i) => {
                if let Some(act) = self.act_list.get(i as usize) {
                    let id = act.id.clone();
                    self.acts.lock().unwrap().dismiss(&id);
                    self.activity_changed();
                }
            }
            Action::Stopwatch => self.toggle_stopwatch(),
            Action::SpotLike => self.spotify.send(spotify::Cmd::ToggleLike),
            Action::NotifClear => {
                self.notif_scroll = 0;
                self.sys.send(sys::Cmd::ClearNotifs);
            }
            Action::ToggleFocus => self.toggle_focus(),
            Action::ConnectCalendar => self.cal.send(gcal::Cmd::Connect),
            Action::OpenConfig => open(&config::path()),
            Action::LyricSeek(i) => {
                if let Some(t) = self.lyrics_now.as_ref().and_then(|l| l.lines.get(i as usize)).map(|(t, _)| *t) {
                    self.media.send(Cmd::Seek(t.max(0.0)));
                }
            }
            _ => {}
        }
    }

    /// Botão direito: abre a página do Windows correspondente.
    pub(super) fn right_click(&mut self, x: f32, y: f32) {
        match self.hits.iter().find(|(r, _)| r.contains(x, y)).copied() {
            Some((_, Action::ToggleFocus)) => self.reset_focus(),
            Some((_, Action::QuickTimer)) => self.reset_timer(),
            Some((_, Action::Stopwatch)) => self.reset_stopwatch(),
            Some((_, a)) => {
                if let Some(page) = a.settings_page() {
                    open_uri(page);
                }
            }
            None if !self.settings_open() => self.open_settings(),
            None => {}
        }
    }
}
