//! Pomodoro (foco e pausa), timer rápido e cronômetro.

use super::*;

impl App {
    // ---------- foco ----------

    fn focus_left(&self) -> Option<u32> {
        match (self.focus_end, self.focus_paused) {
            (Some(end), _) => Some(end.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32),
            (None, Some(left)) => Some(left),
            _ => None,
        }
    }

    pub(super) fn focus_view(&self) -> ui::Focus {
        match self.focus_left() {
            Some(left) => ui::Focus { left, running: self.focus_end.is_some(), active: true, brk: self.focus_break, done: self.focus_done },
            // pomodoro terminou o foco: a próxima ação inicia a pausa, então mostra a pausa
            None if self.focus_break => ui::Focus { left: self.break_len(), running: false, active: false, brk: true, done: self.focus_done },
            None => ui::Focus { left: self.cfg.focus_minutes * 60, running: false, active: false, brk: false, done: self.focus_done },
        }
    }

    pub(super) fn toggle_focus(&mut self) {
        let now = Instant::now();
        if let Some(end) = self.focus_end.take() {
            self.focus_paused = Some(end.saturating_duration_since(now).as_secs_f32().ceil() as u32);
            unsafe {
                let _ = KillTimer(self.hwnd, T_FOCUS);
            }
        } else {
            let full = if self.focus_break { self.break_len() } else { self.cfg.focus_minutes.max(1) * 60 };
            let left = self.focus_paused.take().unwrap_or(full);
            self.focus_total = self.focus_total.max(left);
            self.focus_end = Some(now + std::time::Duration::from_secs(left as u64));
            unsafe { SetTimer(self.hwnd, T_FOCUS, 1000, None) };
        }
        self.paint();
    }

    /// Pausa do Pomodoro em segundos: longa a cada N ciclos.
    pub(super) fn break_len(&self) -> u32 {
        let cycles = self.cfg.pomodoro_cycles.max(1);
        let long = self.focus_done > 0 && self.focus_done % cycles == 0;
        (if long { self.cfg.long_break_min } else { self.cfg.short_break_min }).max(1) * 60
    }

    pub(super) fn reset_focus(&mut self) {
        self.focus_end = None;
        self.focus_paused = None;
        self.focus_break = false;
        self.focus_done = 0;
        unsafe {
            let _ = KillTimer(self.hwnd, T_FOCUS);
        }
        self.paint();
    }

    pub(super) fn focus_tick(&mut self) {
        if self.focus_left() == Some(0) {
            self.focus_end = None;
            self.focus_paused = None;
            unsafe {
                let _ = KillTimer(self.hwnd, T_FOCUS);
                let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
            }
            if self.focus_break {
                self.focus_break = false;
                self.show_festa(avisos::Festa::Comemora, ui::G_TIMER, "Pausa acabou".into(), "Clique em Foco para o próximo ciclo".into(), Tab::Controls);
                return;
            }
            self.focus_done += 1;
            let mins = self.cfg.focus_minutes;
            if !self.cfg.pomodoro {
                self.show_festa(avisos::Festa::Comemora, ui::G_TIMER, "Foco concluído".into(), format!("{mins} minutos. Hora de uma pausa."), Tab::Controls);
                return;
            }
            self.focus_break = true;
            let b = self.break_len() / 60;
            let cycles = self.cfg.pomodoro_cycles.max(1);
            let n = (self.focus_done - 1) % cycles + 1;
            let kind = if b >= self.cfg.long_break_min.max(1) && self.cfg.long_break_min != self.cfg.short_break_min { "longa" } else { "curta" };
            self.show_festa(avisos::Festa::Comemora, ui::G_TIMER, "Foco concluído".into(), format!("Ciclo {n} de {cycles} · pausa {kind} de {b} min"), Tab::Controls);
            if self.cfg.break_auto_start {
                self.toggle_focus();
            }
            return;
        }
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- timer rápido e cronômetro ----------

    pub(super) fn timer_left(&self) -> Option<u32> {
        match (self.timer_end, self.timer_paused) {
            (Some(end), _) => Some(end.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32),
            (None, Some(left)) => Some(left),
            _ => None,
        }
    }

    pub(super) fn sw_secs(&self) -> Option<u32> {
        let run = self.sw_start.map(|t| t.elapsed()).unwrap_or_default();
        let total = self.sw_acc + run;
        (self.sw_start.is_some() || !total.is_zero()).then(|| total.as_secs() as u32)
    }

    pub(super) fn quick_view(&self) -> ui::Quick {
        ui::Quick { timer: self.timer_left().map(|l| (self.timer_end.is_some(), l)), timer_min: self.timer_min, sw: self.sw_secs().map(|v| (self.sw_start.is_some(), v)) }
    }

    /// O relógio da ilha fechada: foco primeiro, depois timer, depois cronômetro.
    pub(super) fn pill_timer(&self) -> ui::Focus {
        let f = self.focus_view();
        if f.active {
            return f;
        }
        if let Some(left) = self.timer_left() {
            return ui::Focus { left, running: self.timer_end.is_some(), active: true, ..Default::default() };
        }
        if let Some(v) = self.sw_secs() {
            return ui::Focus { left: v, running: self.sw_start.is_some(), active: true, ..Default::default() };
        }
        f
    }

    fn sync_quick_timer(&self) {
        unsafe {
            if self.timer_end.is_some() || self.sw_start.is_some() {
                SetTimer(self.hwnd, T_QUICK, 1000, None);
            } else {
                let _ = KillTimer(self.hwnd, T_QUICK);
            }
        }
    }

    pub(super) fn toggle_timer(&mut self) {
        let now = Instant::now();
        if let Some(end) = self.timer_end.take() {
            self.timer_paused = Some(end.saturating_duration_since(now).as_secs_f32().ceil() as u32);
        } else {
            let left = self.timer_paused.take().unwrap_or(self.timer_min.max(1) * 60);
            self.timer_end = Some(now + std::time::Duration::from_secs(left as u64));
        }
        self.sync_quick_timer();
        self.paint();
    }

    pub(super) fn reset_timer(&mut self) {
        self.timer_end = None;
        self.timer_paused = None;
        self.sync_quick_timer();
        self.paint();
    }

    pub(super) fn toggle_stopwatch(&mut self) {
        match self.sw_start.take() {
            Some(t) => self.sw_acc += t.elapsed(),
            None => self.sw_start = Some(Instant::now()),
        }
        self.sync_quick_timer();
        self.paint();
    }

    pub(super) fn reset_stopwatch(&mut self) {
        self.sw_start = None;
        self.sw_acc = std::time::Duration::ZERO;
        self.sync_quick_timer();
        self.paint();
    }

    pub(super) fn quick_tick(&mut self) {
        if self.timer_end.is_some() && self.timer_left() == Some(0) {
            self.timer_end = None;
            self.timer_paused = None;
            unsafe {
                let _ = windows::Win32::System::Diagnostics::Debug::MessageBeep(MB_ICONASTERISK);
            }
            let mins = self.timer_min;
            self.show_notice(ui::G_HOURGLASS, "Timer acabou".into(), format!("{mins} min"), Tab::Controls);
        }
        self.sync_quick_timer();
        if !self.animating() {
            self.paint();
        }
    }
}
