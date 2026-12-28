//! Música: letras sincronizadas, Spotify, o letreiro do título e a troca de faixa.

use super::*;

impl App {
    // ---------- letras ----------

    fn lyrics_visible(&self) -> bool {
        let playing = self.now.as_ref().is_some_and(|m| m.playing);
        playing && self.lyrics_now.is_some() && ((self.cfg.lyrics_in_island && self.open.value < 0.5) || (self.tab == Tab::Lyrics && self.open.value > 0.5))
    }

    /// Acorda só quando a próxima linha começa (nada de redesenhar à toa).
    pub(super) fn schedule_lyric(&mut self) {
        unsafe {
            let _ = KillTimer(self.hwnd, T_LYRIC);
        }
        if !self.lyrics_visible() {
            return;
        }
        let (Some(l), Some(m)) = (&self.lyrics_now, &self.now) else { return };
        if let Some(secs) = l.until_next(m.position_now()) {
            let ms = (secs * 1000.0).ceil().clamp(30.0, 60_000.0) as u32;
            unsafe { SetTimer(self.hwnd, T_LYRIC, ms, None) };
        }
    }

    pub(super) fn update_lyrics_mix(&mut self) {
        let playing = self.now.as_ref().is_some_and(|m| m.playing);
        let want = if self.cfg.lyrics_in_island && playing && self.lyrics_now.is_some() { 1.0 } else { 0.0 };
        if self.lyrics_mix.go(want) {
            self.start_anim();
        }
        if want > 0.5 {
            self.stop_marquee();
        }
    }

    pub(super) fn lyrics_arrived(&mut self) {
        let l = self.lyr.state.lock().unwrap().clone();
        let current = self.now.as_ref().map(|m| lyrics::key(&m.title, &m.artist));
        self.lyrics_now = l.filter(|l| Some(&l.key) == current.as_ref());
        self.update_lyrics_mix();
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- Spotify ----------

    pub(super) fn spotify_changed(&mut self) {
        let played = self.spotify.state.lock().unwrap().played.take();
        match played {
            Some(spotify::Played::Playing(d)) => self.show_notice(ui::G_MUSIC, "Tocando".into(), d, Tab::Media),
            Some(spotify::Played::Open(uri, d, why)) => {
                launcher_sys::open(&uri);
                self.show_notice(ui::G_MUSIC, d, why, Tab::Media);
            }
            Some(spotify::Played::Failed(why)) => self.show_notice(ui::G_WARN, "Spotify".into(), why, Tab::Media),
            None => {}
        }
        let st = self.spotify.state.lock().unwrap().clone();
        if st.error.is_some() && st.error != self.spot.error {
            self.show_notice(ui::G_WARN, "Spotify".into(), st.error.clone().unwrap_or_default(), Tab::Media);
        }
        self.spot = st;
        self.refresh_spotify_label();
        if !self.animating() {
            self.paint();
        }
    }

    pub(super) fn refresh_spotify_label(&mut self) {
        self.set_view.spotify_label = if self.spot.connected {
            "Desconectar".into()
        } else if self.cfg.spotify_client_id.trim().is_empty() {
            "Falta o Client ID".into()
        } else {
            "Conectar".into()
        };
    }

    /// Começa o letreiro se o título não cabe. Para sozinho depois de N voltas.
    pub(super) fn start_marquee(&mut self) {
        if !self.cfg.marquee || self.open.value > 0.01 || self.lyrics_mix.to > 0.5 {
            return;
        }
        let Some(m) = self.now.as_ref().filter(|m| ui::has_media(&self.cfg, Some(m))) else { return };
        let s = self.r.scale;
        let shape = ui::island_shape(&self.cfg, s, self.r.width as f32, 0.0, 1.0, self.music_w, 0.0, false, 0.0, 0.0, 0.0);
        let boxw = ui::collapsed_title_box(shape.rect, s, self.pill_timer().active || self.badge().is_some()).w;
        let text = label(m);
        let tw = self.r.text_width(&text, ui::COLLAPSED_TITLE_SIZE * s, true);
        if tw <= boxw {
            self.stop_marquee();
            return;
        }
        self.marquee_len = tw + ui::MARQUEE_GAP * s;
        if self.marquee_start.is_none() {
            self.marquee_start = Some(Instant::now());
            unsafe { SetTimer(self.hwnd, T_MARQUEE, 33, None) };
        }
    }

    pub(super) fn stop_marquee(&mut self) {
        if self.marquee_start.take().is_some() {
            unsafe {
                let _ = KillTimer(self.hwnd, T_MARQUEE);
            }
        }
    }

    pub(super) fn marquee_tick(&mut self) {
        let Some(st) = self.marquee_start else { return };
        let speed = self.cfg.marquee_speed.max(1.0) * self.r.scale;
        let total = self.marquee_len * self.cfg.marquee_loops.max(1) as f32 / speed;
        if st.elapsed().as_secs_f32() >= total {
            self.stop_marquee();
        }
        if !self.animating() {
            self.paint();
        }
    }

    pub(super) fn media_changed(&mut self) {
        let n = self.media.state.lock().unwrap().clone();
        let old_label = self.now.as_ref().map(label);
        if n.as_ref().map(|m| m.art_id) != self.now.as_ref().map(|m| m.art_id) && n.as_ref().and_then(|m| m.art.as_ref()).is_none() {
            self.r.clear_image();
        }
        self.now = n;
        match self.now.as_ref() {
            Some(m) => dock_win::set_media(&m.app, &m.title, m.art.clone(), m.art_id, m.playing),
            None => dock_win::set_media("", "", None, 0, false),
        }
        let target = if ui::has_media(&self.cfg, self.now.as_ref()) { 1.0 } else { 0.0 };
        if self.mix.go(target) {
            self.start_anim();
        }
        let song_changed = self.now.as_ref().map(label) != old_label;
        if song_changed && self.spot.connected && self.now.as_ref().is_some_and(|m| m.app.to_lowercase().contains("spotify")) {
            self.spotify.send(spotify::Cmd::Refresh);
        }
        if song_changed {
            self.stop_marquee();
            self.lyrics_now = None;
            self.request_lyrics();
            if target > 0.5 {
                self.start_marquee();
            }
        }
        self.update_lyrics_mix();
        if !self.animating() {
            self.paint();
        }
        if !self.claude_sess.is_empty() {
            self.update_claude(); // música começou/parou: muda o rodízio
        }
    }

    pub(super) fn request_lyrics(&mut self) {
        if !self.cfg.lyrics {
            return;
        }
        if let Some(m) = self.now.as_ref().filter(|m| !m.title.is_empty()) {
            self.lyr.request(lyrics::Query { title: m.title.clone(), artist: m.artist.clone(), album: m.album.clone(), duration: m.duration });
        }
    }
}
