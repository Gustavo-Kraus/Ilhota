//! Agenda (eventos e lembretes), teclado dos campos de texto e o formulário de novo evento / Meet.

use super::*;

impl App {
    // ---------- agenda ----------

    /// Próximos eventos para o calendário do relógio da dock.
    pub(super) fn push_agenda(&self) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
        let list = self
            .cal_state
            .events
            .iter()
            .filter(|e| e.end == 0 || e.end > now)
            .take(6)
            .map(|e| dock_win::Agenda { title: e.title.clone(), when: if e.day.is_empty() { format!("hoje {}", e.time) } else { format!("{} {}", e.day, e.time) }, link: e.link.clone() })
            .collect();
        dock_win::set_agenda(list);
    }

    /// Roda do mouse em cima de um app da dock: volume daquele app.
    pub(super) fn dock_wheel(&mut self, delta: i32) {
        let hint = dock_win::WHEEL_APP.lock().unwrap().clone();
        let step = 0.02 * (delta as f32 / 120.0);
        let Some(a) = self.audio.as_ref() else { return };
        if let Some((v, m)) = a.change_app(&hint, step) {
            self.show_osd(OsdKind::AppVolume, v, m);
        }
    }

    pub(super) fn calendar_changed(&mut self) {
        let (snapshot, created, open_link, edited) = {
            let mut g = self.cal.state.lock().unwrap();
            let created = g.created.take();
            let edited = g.edited.take();
            (g.clone(), created, g.open_link, edited)
        };
        self.cal_state = snapshot;
        self.push_agenda();
        match edited {
            Some(Ok((title, id, deleted))) => {
                let mut sub = if deleted { "Evento apagado".to_string() } else { "Evento salvo".to_string() };
                if let Some(c) = self.compose.take() {
                    if deleted {
                        self.event_reminders.remove(&id);
                    } else {
                        self.event_reminders.insert(id.clone(), (c.before, c.every));
                        sub = format!("Evento salvo · {}", compose::reminder_label(c.before, c.every));
                    }
                    save_event_reminders(&self.event_reminders);
                    self.end_keyboard();
                    self.close_settings();
                }
                self.show_notice(if deleted { ui::G_CHECK } else { ui::G_TODAY_PUB }, title, sub, Tab::Today);
            }
            Some(Err(e)) => {
                if let Some(cp) = self.compose.as_mut() {
                    cp.busy = false;
                    cp.confirm_delete = false;
                }
                self.show_notice(ui::G_WARN, "Não deu para mudar o evento".into(), e, Tab::Today);
            }
            None => {}
        }
        match created {
            Some(Ok((title, link, id))) => {
                let mut rem = String::new();
                if let Some(c) = self.compose.take() {
                    rem = compose::reminder_label(c.before, c.every);
                    if !id.is_empty() {
                        self.event_reminders.insert(id, (c.before, c.every));
                        save_event_reminders(&self.event_reminders);
                    }
                    self.end_keyboard();
                    self.close_settings();
                }
                let sub = match &link {
                    Some(l) => {
                        set_clipboard(l);
                        if open_link {
                            open_uri(l);
                        }
                        "Evento criado · link do Meet copiado".to_string()
                    }
                    None if rem.is_empty() => "Evento criado".to_string(),
                    None => format!("Evento criado · {rem}"),
                };
                self.show_notice(ui::G_TODAY_PUB, title, sub, Tab::Today);
            }
            Some(Err(e)) => {
                if let Some(cp) = self.compose.as_mut() {
                    cp.busy = false;
                }
                self.show_notice(ui::G_WARN, "Não deu para criar".into(), e, Tab::Today);
            }
            None => {}
        }
        self.refresh_calendar_label();
        self.check_reminders();
        if !self.animating() {
            self.paint();
        }
    }

    pub(super) fn check_reminders(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, T_REMIND);
        }
        let now = gcal::now_unix();
        // aviso já vencido há mais de 90 s não volta a disparar: a lista não cresce para sempre
        self.reminded.retain(|k| k.rsplit_once('@').and_then(|(_, t)| t.parse::<i64>().ok()).is_some_and(|t| now < t + 90));
        let mut next: Option<i64> = None;
        let events = self.cal_state.events.clone();
        let default = (self.cfg.calendar_reminder_min, self.cfg.calendar_reminder_repeat_min);
        for e in events.iter().filter(|e| e.start > 0) {
            let (before, every) = self.event_reminders.get(&e.id).copied().unwrap_or(default);
            let times = reminder_times(e.start, before, every);
            // só o aviso mais recente que venceu (ao acordar do sono, não dispara todos)
            let due = times.iter().rev().find(|t| now >= **t && now < **t + 90).copied();
            if let Some(t) = due {
                if self.reminded.insert(format!("{}@{t}", e.id)) {
                    let left = ((e.start - now) as f32 / 60.0).round().max(0.0) as i64;
                    let sub = if left <= 0 { format!("Começando agora · {}", e.time) } else { format!("Em {left} min · {}", e.time) };
                    self.show_notice(ui::G_TODAY_PUB, e.title.clone(), sub, Tab::Today);
                }
            }
            if let Some(t) = times.iter().find(|t| **t > now) {
                next = Some(next.map_or(*t, |n: i64| n.min(*t)));
            }
        }
        if let Some(at) = next {
            let ms = ((at - now) * 1000).clamp(1000, 30 * 60 * 1000) as u32;
            unsafe { SetTimer(self.hwnd, T_REMIND, ms, None) };
        }
    }

    // ---------- teclado (campos de texto) ----------

    /// A ilha nunca rouba o foco, exceto enquanto um campo de texto está ativo.
    #[cfg(windows)]
    pub(super) fn begin_keyboard(&self) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_NOACTIVATE.0 as isize));
            let _ = SetForegroundWindow(self.hwnd);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(self.hwnd);
        }
    }

    #[cfg(windows)]
    pub(super) fn end_keyboard(&self) {
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | WS_EX_NOACTIVATE.0 as isize);
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn begin_keyboard(&self) {
        crate::linux::ilha::teclado(true);
    }

    #[cfg(target_os = "linux")]
    pub(super) fn end_keyboard(&self) {
        crate::linux::ilha::teclado(false);
    }

    pub(super) fn typing(&self) -> bool {
        self.set_view.editing.is_some() || self.compose.as_ref().is_some_and(|c| c.editing) || self.launcher.is_some() || self.phone_reply.is_some() || self.note_edit.is_some()
    }

    // ---------- novo evento / Meet ----------

    pub(super) fn compose_action(&mut self, a: Action) {
        match a {
            Action::CalNew => {
                let (off, start_min) = gcal::next_slot();
                let (year, month, day) = gcal::date_after(off as i64);
                let before = self.cfg.calendar_reminder_min;
                let before = compose::BEFORE.iter().copied().min_by_key(|b| (*b as i64 - before as i64).abs()).unwrap_or(10);
                let every = compose::EVERY.iter().copied().min_by_key(|e| (*e as i64 - self.cfg.calendar_reminder_repeat_min as i64).abs()).unwrap_or(0);
                self.compose = Some(ui::Compose { year, month, day, view_year: year, view_month: month, start_min, dur: 30, before, every, meet: true, ..Default::default() });
                self.open_panel();
                self.compose_focus();
            }
            Action::CalJoin(i) => {
                if let Some(e) = self.cal_state.events.get(i as usize).filter(|e| !e.link.is_empty()) {
                    if link_seguro(&e.link) {
                        log(&format!("reunião: entrando em {}", e.title));
                        launcher_sys::open(&e.link);
                        self.animate_to(0.0);
                    } else {
                        self.show_notice(ui::G_WARN, "Link de reunião não abre".into(), "Só https ou apps de reunião conhecidos".into(), Tab::Today);
                    }
                }
            }
            Action::CalEdit(i) => {
                let Some(e) = self.cal_state.events.get(i as usize).cloned().filter(|e| e.start > 0) else { return };
                let (year, month, day, start_min) = gcal::unix_to_local(e.start);
                let mins = ((e.end - e.start).max(0) / 60) as u32;
                let dur = compose::DURS.iter().copied().min_by_key(|d| (*d as i64 - mins as i64).abs()).unwrap_or(30);
                let default = (self.cfg.calendar_reminder_min, self.cfg.calendar_reminder_repeat_min);
                let (before, every) = self.event_reminders.get(&e.id).copied().unwrap_or(default);
                let before = compose::BEFORE.iter().copied().min_by_key(|b| (*b as i64 - before as i64).abs()).unwrap_or(10);
                let every = compose::EVERY.iter().copied().min_by_key(|v| (*v as i64 - every as i64).abs()).unwrap_or(0);
                let caret = e.title.chars().count();
                self.compose = Some(ui::Compose {
                    title: e.title.clone(),
                    caret,
                    year,
                    month,
                    day,
                    view_year: year,
                    view_month: month,
                    start_min,
                    dur,
                    before,
                    every,
                    meet: e.meet,
                    had_meet: e.meet,
                    edit_id: Some(e.id.clone()),
                    ..Default::default()
                });
                self.open_panel();
            }
            Action::ComposeDelete => {
                if let Some(c) = self.compose.as_mut() {
                    if let (Some(id), false) = (c.edit_id.clone(), c.busy) {
                        if c.confirm_delete {
                            c.busy = true;
                            c.editing = false;
                            let title = c.title.clone();
                            self.end_keyboard();
                            self.cal.send(gcal::Cmd::Delete(id, title));
                        } else {
                            c.confirm_delete = true;
                        }
                    }
                }
            }
            Action::CalMeetNow => {
                let now = gcal::now_unix();
                self.cal.send(gcal::Cmd::Create(gcal::NewEvent { title: "Reunião rápida".into(), start: now, end: now + 30 * 60, meet: true, open_link: true, before: 0 }));
                self.show_notice(ui::G_TODAY_PUB, "Criando Meet…".into(), "O link abre e vai para a área de transferência".into(), Tab::Today);
            }
            Action::ComposeTitle => self.compose_focus(),
            Action::ComposeDay(d) => {
                if let Some(c) = self.compose.as_mut() {
                    c.year = c.view_year;
                    c.month = c.view_month;
                    c.day = d as u32;
                }
            }
            Action::ComposeMonth(d) => {
                if let Some(c) = self.compose.as_mut() {
                    let idx = c.view_year * 12 + c.view_month as i64 - 1 + d as i64;
                    let (ty, tm, _) = gcal::today();
                    // não volta para antes do mês atual
                    if idx >= ty * 12 + tm as i64 - 1 {
                        c.view_year = idx.div_euclid(12);
                        c.view_month = (idx.rem_euclid(12) + 1) as u32;
                    }
                }
            }
            Action::ComposeTime(d) => {
                if let Some(c) = self.compose.as_mut() {
                    c.start_min = ((c.start_min as i32 + d as i32).rem_euclid(24 * 60)) as u32;
                }
            }
            Action::ComposeDur(i) => {
                if let Some(c) = self.compose.as_mut() {
                    c.dur = compose::DURS[i as usize % compose::DURS.len()];
                }
            }
            Action::ComposeBefore(i) => {
                if let Some(c) = self.compose.as_mut() {
                    c.before = compose::BEFORE[i as usize % compose::BEFORE.len()];
                    if c.before == 0 {
                        c.every = 0;
                    }
                }
            }
            Action::ComposeEvery(i) => {
                if let Some(c) = self.compose.as_mut() {
                    c.every = compose::EVERY[i as usize % compose::EVERY.len()];
                }
            }
            Action::ComposeMeet => {
                if let Some(c) = self.compose.as_mut() {
                    c.meet = !c.meet;
                }
            }
            Action::ComposeCancel => {
                self.compose = None;
                self.end_keyboard();
                self.close_settings();
            }
            Action::ComposeCreate => self.compose_submit(),
            _ => {}
        }
        self.paint();
    }

    fn compose_focus(&mut self) {
        if let Some(c) = self.compose.as_mut() {
            c.editing = true;
            c.caret = c.title.chars().count();
        }
        self.begin_keyboard();
    }

    pub(super) fn compose_submit(&mut self) {
        let Some(c) = self.compose.as_mut() else { return };
        if c.title.trim().is_empty() || c.busy {
            return;
        }
        c.busy = true;
        c.editing = false;
        c.confirm_delete = false;
        let start = gcal::local_date_to_unix(c.year, c.month, c.day, c.start_min);
        if c.edit_id.is_none() && start < gcal::now_unix() - 60 {
            c.busy = false;
            return self.show_notice(ui::G_WARN, "Esse horário já passou".into(), String::new(), Tab::Today);
        }
        // editando: só pede Meet novo se o evento ainda não tinha
        let meet = c.meet && !(c.edit_id.is_some() && c.had_meet);
        let ev = gcal::NewEvent { title: c.title.trim().to_string(), start, end: start + c.dur as i64 * 60, meet, open_link: false, before: c.before };
        let edit = c.edit_id.clone();
        self.end_keyboard();
        match edit {
            Some(id) => self.cal.send(gcal::Cmd::Update(id, ev)),
            None => self.cal.send(gcal::Cmd::Create(ev)),
        }
    }
}

/// Instantes dos avisos de um evento: `before` min antes e, se `every` > 0,
/// de `every` em `every` min até o início (incluindo o início).
pub(super) fn reminder_times(start: i64, before: u32, every: u32) -> Vec<i64> {
    if before == 0 {
        return Vec::new();
    }
    let first = start - before as i64 * 60;
    if every == 0 {
        return vec![first];
    }
    let mut out = Vec::new();
    let mut t = first;
    while t < start && out.len() < 200 {
        out.push(t);
        t += every as i64 * 60;
    }
    out.push(start);
    out
}

fn reminders_path() -> std::path::PathBuf {
    config::dir().join("reminders.json")
}

pub(super) fn load_event_reminders() -> std::collections::HashMap<String, (u32, u32)> {
    std::fs::read(reminders_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_event_reminders(map: &std::collections::HashMap<String, (u32, u32)>) {
    if let Ok(text) = serde_json::to_string(map) {
        // escreve ao lado e troca: queda de energia no meio não trunca os lembretes
        let tmp = reminders_path().with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, reminders_path());
        }
    }
}

/// Link de reunião só abre se for web ou um app de reunião conhecido (não executa protocolo qualquer).
pub(super) fn link_seguro(link: &str) -> bool {
    let l = link.trim().to_ascii_lowercase();
    l.starts_with("https://") || l.starts_with("zoommtg://") || l.starts_with("msteams:")
}

#[cfg(test)]
mod tests {
    use super::link_seguro;

    #[test]
    fn link_de_reuniao_so_web_ou_app_conhecido() {
        assert!(link_seguro("https://meet.google.com/abc-defg-hij"));
        assert!(link_seguro(" zoommtg://zoom.us/join?confno=1 "));
        assert!(!link_seguro("file:///C:/Windows/System32/calc.exe"));
        assert!(!link_seguro("http://exemplo.com"));
        assert!(!link_seguro("ms-msdt:id"));
    }
}
