//! Animações da ilha: o rostinho e o que mexe sozinho, as atividades ao vivo, o Claude trabalhando e o abre/fecha.

use super::*;

impl App {
    // ---------- animações vivas ----------

    /// Precisa de quadros? Só com a ilha fechada à vista e algo se mexendo nela.
    fn live_wanted(&self) -> bool {
        if self.video && self.open.value < 0.05 {
            return self.face_visible() && self.face.animating(Instant::now());
        }
        if !self.cfg.animations || self.hidden || self.game.is_some() || self.open.value > 0.05 || self.set_mix.value > 0.0 || self.osd.value > 0.5 {
            return false;
        }
        let music = self.mix.value > 0.5 && self.now.as_ref().is_some_and(|m| m.playing && ui::has_media(&self.cfg, Some(m)));
        let claude = self.claude_mix.value > 0.01 && !self.claude_sess.is_empty();
        music || claude || !self.transfers.is_empty() || !self.gh_running.is_empty() || !self.act_list.is_empty() || (self.face_visible() && self.face.animating(Instant::now()))
    }

    /// Música tocando e o rostinho dançando no lugar das barrinhas?
    pub(super) fn dancing(&self) -> bool {
        self.cfg.face && self.cfg.face_music && self.now.as_ref().is_some_and(|m| m.playing && ui::has_media(&self.cfg, Some(m)))
    }

    /// O rostinho está à vista? (ilha fechada parada: relógio ou música pausada)
    pub(super) fn face_visible(&self) -> bool {
        if self.video {
            return self.cfg.face && !self.hidden && self.open.value <= 0.05 && self.osd.value <= 0.5 && self.set_mix.value <= 0.0;
        }
        if !self.cfg.face || self.hidden || self.game.is_some() || self.open.value > 0.05 || self.set_mix.value > 0.0 || self.osd.value > 0.5 || self.claude_mix.value > 0.01 || !self.transfers.is_empty() {
            return false;
        }
        let playing = self.now.as_ref().is_some_and(|m| m.playing && ui::has_media(&self.cfg, Some(m)));
        !playing && !self.pill_timer().active
    }

    /// Timer do rostinho: pisca/olha na hora certa e marca o próximo.
    pub(super) fn face_tick(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, T_FACE);
        }
        if !self.cfg.face {
            return; // rostinho desligado: apply_config arma o timer de novo ao ligar
        }
        let now = Instant::now();
        let wait = if self.face_visible() {
            if self.face.mood() == face::Mood::Asleep && self.cfg.face_routine && idle_secs() < self.cfg.face_sleep_min.max(1) * 60 {
                // acordou: susto rápido e volta ao normal
                self.face.react(face::Mood::Surprised, 1.4, now);
            }
            if self.face.tick(now) {
                self.update_live();
            } else if !self.animating() && !self.live_on {
                self.paint(); // fim de reação: volta ao humor normal
            }
            let w = self.face.next_wake(now).as_millis() as u32;
            if self.face.mood() == face::Mood::Asleep { w.min(5000) } else { w }
        } else {
            4000
        };
        unsafe {
            SetTimer(self.hwnd, T_FACE, wait.max(16), None);
        }
    }

    pub(super) fn update_live(&mut self) {
        let want = self.live_wanted();
        if want != self.live_on {
            self.live_on = want;
            if !want {
                self.eq = [0.0; 3];
            }
            self.live_last = Instant::now();
        }
        self.frames.run(self.live_on || self.animating() || self.confete.is_some());
    }

    /// Um quadro da tela: avança as transições e as animações vivas.
    pub(super) fn frame(&mut self) {
        self.frames.handled();
        // confete: um quadro por vez até acabar; o último já sai limpo
        let confete_fim = self.confete.is_some_and(|t| t.elapsed().as_secs_f32() >= confete::DURACAO);
        if confete_fim {
            self.confete = None;
        }
        if (confete_fim || self.confete.is_some()) && !self.animating() && !self.live_on {
            self.skip_shadow = true;
            self.paint();
            self.skip_shadow = false;
        }
        if self.animating() {
            self.tick();
        }
        if self.live_on {
            self.face.tick(Instant::now());
            self.live_tick();
        }
        if !self.animating() && !self.live_on && self.confete.is_none() {
            self.frames.run(false);
        }
    }

    fn live_tick(&mut self) {
        // equalizador: nível real do som, cada barra com seu jeito
        let (l, r) = self.audio.as_ref().map(|a| a.peaks()).unwrap_or((0.0, 0.0));
        let t = self.live_start.elapsed().as_secs_f32();
        let base = [l, (l + r) * 0.5, r];
        // o mesmo jeito a 30 ou a 144 quadros por segundo
        let dt = self.live_last.elapsed().as_secs_f32().clamp(0.001, 0.1);
        if self.dancing() {
            self.groove.feed(t, l.max(r).sqrt(), dt);
        } else {
            self.groove.reset();
        }
        self.live_last = Instant::now();
        let attack = 1.0 - 0.4f32.powf(dt * 30.0);
        for i in 0..3 {
            let wob = 0.75 + 0.25 * (t * (7.0 + i as f32 * 2.3) + i as f32).sin();
            let target = (base[i].sqrt() * wob * 1.15).clamp(0.0, 1.0);
            // sobe rápido, desce devagar
            self.eq[i] = if target > self.eq[i] { self.eq[i] + (target - self.eq[i]) * attack } else { (self.eq[i] - 1.8 * dt).max(target) };
        }
        if !self.animating() {
            self.skip_shadow = true;
            self.paint();
            self.skip_shadow = false;
        } else {
            self.update_live();
        }
    }

    // ---------- atividades ao vivo ----------

    pub(super) fn activity_changed(&mut self) {
        let (list, ended) = {
            let mut st = self.acts.lock().unwrap();
            (st.list.clone(), std::mem::take(&mut st.ended))
        };
        for e in ended {
            log(&format!("atividade: {} → {:?} ({})", e.title, e.how, activity::took_text(e.took)));
            let glyph = if e.how == activity::End::Done { ui::G_CHECK } else { ui::G_ERROR };
            let detail = if e.detail.is_empty() && !e.took.is_zero() { activity::took_text(e.took) } else { e.detail.clone() };
            self.show_festa(if e.how == activity::End::Done { avisos::Festa::Comemora } else { avisos::Festa::Triste }, glyph, e.title, detail, Tab::Media);
        }
        let had = !self.act_list.is_empty();
        if list.len() > self.act_list.len() {
            if let Some(n) = list.last() {
                log(&format!("atividade: começou {} ({})", n.id, n.title));
            }
        }
        self.act_list = list;
        self.push_dock();
        unsafe {
            if self.act_list.is_empty() {
                let _ = KillTimer(self.hwnd, T_ACTIVITY);
            } else if !had {
                SetTimer(self.hwnd, T_ACTIVITY, 1000, None);
            }
        }
        if self.act_list.is_empty() && self.tab == Tab::Activity {
            self.tab = Tab::Media;
        }
        self.update_claude();
        self.update_live();
        if !self.animating() {
            self.paint();
        }
    }

    /// A cada segundo enquanto há atividade: tira as abandonadas e atualiza o tempo.
    pub(super) fn activity_tick(&mut self) {
        if self.acts.lock().unwrap().prune() {
            self.activity_changed();
            return;
        }
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- Claude trabalhando ----------

    pub(super) fn claude_event(&mut self, a: claude::Activity) {
        let key = if a.session.is_empty() { a.project.clone() } else { a.session.clone() };
        if a.state == "done" {
            self.claude_sess.retain(|c| c.key != key);
            return;
        }
        let waiting = a.state == "waiting";
        match self.claude_sess.iter_mut().find(|c| c.key == key) {
            Some(c) => {
                c.text = a.text;
                c.waiting = waiting;
                c.updated = Instant::now();
                if !a.project.is_empty() {
                    c.project = a.project;
                }
            }
            None => self.claude_sess.push(ClaudeSess { key, project: a.project, text: a.text, waiting, updated: Instant::now() }),
        }
    }

    /// Conversa mostrada (pedindo permissão primeiro, senão a mais recente) e quantas outras.
    pub(super) fn claude_top(&self) -> Option<(&ClaudeSess, usize)> {
        let best = self.claude_sess.iter().max_by_key(|c| (c.waiting, c.updated))?;
        Some((best, self.claude_sess.len() - 1))
    }

    /// Decide se a ilha fechada mostra o Claude: sempre sem música; com música, em rodízio.
    pub(super) fn update_claude(&mut self) {
        // conversa sem notícia há 20 min: o Claude foi fechado sem avisar
        self.claude_sess.retain(|c| c.updated.elapsed().as_secs() < 20 * 60);
        let active = (self.cfg.claude_activity && !self.claude_sess.is_empty()) || !self.transfers.is_empty() || !self.gh_running.is_empty() || !self.act_list.is_empty();
        let has_music = self.now.as_ref().is_some_and(|m| ui::has_media(&self.cfg, Some(m)));
        let waiting = self.claude_sess.iter().any(|c| c.waiting);
        let target = if !active {
            unsafe {
                let _ = KillTimer(self.hwnd, T_CLAUDE);
            }
            self.claude_timer = false;
            self.claude_turn = false;
            0.0
        } else if !has_music || waiting {
            unsafe {
                let _ = KillTimer(self.hwnd, T_CLAUDE);
            }
            self.claude_timer = false;
            self.claude_turn = false;
            1.0
        } else {
            // começa o rodízio pela música; armado uma vez só (update_claude roda a cada progresso de download)
            if self.claude_mix.to < 0.5 && !self.claude_turn && !self.claude_timer {
                unsafe { SetTimer(self.hwnd, T_CLAUDE, CLAUDE_MUSIC_MS, None) };
                self.claude_timer = true;
            }
            if self.claude_turn { 1.0 } else { 0.0 }
        };
        if self.claude_mix.go(target) {
            self.start_anim();
        } else if !self.animating() {
            self.paint();
        }
    }

    pub(super) fn claude_rotate(&mut self) {
        self.claude_turn = !self.claude_turn;
        unsafe { SetTimer(self.hwnd, T_CLAUDE, if self.claude_turn { CLAUDE_SHOW_MS } else { CLAUDE_MUSIC_MS }, None) };
        self.update_claude();
    }

    pub(super) fn animating(&self) -> bool {
        self.open.active || self.mix.active || self.osd.active || self.lyrics_mix.active || self.claude_mix.active || self.set_mix.active || self.fit_w.active || self.size_mix.active
    }

    pub(super) fn start_anim(&self) {
        self.frames.run(true);
    }

    pub(super) fn animate_to(&mut self, target: f32) {
        if self.open.go(target) {
            self.start_anim();
        }
        if target > 0.5 {
            if let Some((tab, when)) = self.tab_hint.take() {
                if when.elapsed().as_secs_f32() < 8.0 {
                    self.tab = tab;
                }
            }
            self.stop_marquee();
            self.sampler.sample();
            unsafe { SetTimer(self.hwnd, T_TICK, 1000, None) };
        }
    }

    fn tick(&mut self) {
        let dur = self.cfg.animation_ms.max(1) as f32 / 1000.0;
        self.open.step(dur);
        self.mix.step(dur);
        self.osd.step(dur * 0.8);
        self.lyrics_mix.step(dur);
        self.claude_mix.step(dur);
        self.fit_w.step(dur);
        self.set_mix.step(dur);
        self.size_mix.step(dur);
        if !self.animating() {
            unsafe {
                if self.open.to < 0.5 {
                    let _ = KillTimer(self.hwnd, T_TICK);
                    self.net.reset();
                }
            }
            if self.set_big && self.set_mix.value <= 0.0 {
                self.set_big = false; // devolve a memória da janela grande
                self.set_lat = false;
                self.layout();
            }
            if self.open.value < 0.01 && self.hovering {
                self.start_marquee(); // terminou de fechar com o ponteiro em cima
            }
        }
        self.paint();
    }
}
