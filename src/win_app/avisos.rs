//! Avisos e pop-ups: volume/brilho, notificações, pausas, reunião, carregador, OCR e captura, conta-gotas, layouts, selo, cor por app e perfis.

use super::*;

/// Aviso que merece reação do rostinho (e confete, se for alegre).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Festa {
    /// Gol, download pronto, timer acabou, atividade concluída.
    Comemora,
    /// Atividade falhou: rostinho triste, sem confete.
    Triste,
}

/// O confete pode rolar agora? Respeita a opção de animações, jogo/tela cheia e reunião.
pub(super) fn confete_liberado(animacoes: bool, jogo: bool, video: bool, reuniao: bool, oculto: bool) -> bool {
    animacoes && !jogo && !video && !reuniao && !oculto
}

/// Queda mais curta que isso (troca de rede, acordar do sono) não avisa.
const NET_DEBOUNCE: std::time::Duration = std::time::Duration::from_secs(5);

/// Estado do aviso de internet: `ok` None = ainda não vimos nada (início não avisa).
#[derive(Default)]
pub(super) struct NetEst {
    ok: Option<bool>,
    caiu_em: Option<Instant>,
    avisou: bool,
}

#[derive(Debug, PartialEq)]
enum NetPasso {
    Nada,
    /// Acabou de cair: confirmar depois do debounce.
    Agendar,
    /// Voltou depois de uma queda já avisada; duração da queda.
    Voltou(std::time::Duration),
}

fn net_passo(e: &mut NetEst, ok: bool, agora: Instant) -> NetPasso {
    let antes = e.ok.replace(ok);
    match (antes, ok) {
        (Some(true), false) => {
            e.caiu_em = Some(agora);
            e.avisou = false;
            NetPasso::Agendar
        }
        (Some(false), true) => match e.caiu_em.take() {
            Some(t) if e.avisou => NetPasso::Voltou(agora.saturating_duration_since(t)),
            _ => NetPasso::Nada,
        },
        _ => NetPasso::Nada,
    }
}

/// Fim do debounce: true se a queda segue de pé e ainda não foi avisada.
fn net_confirma(e: &mut NetEst, agora: Instant) -> bool {
    let vale = e.ok == Some(false) && !e.avisou && e.caiu_em.is_some_and(|t| agora.saturating_duration_since(t) >= NET_DEBOUNCE);
    e.avisou |= vale;
    vale
}

fn duracao_queda(d: std::time::Duration) -> String {
    let s = d.as_secs();
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

impl App {
    /// Único ponto das comemorações: avisa como `show_notice` e marca a festa.
    pub(super) fn show_festa(&mut self, festa: Festa, glyph: char, title: String, sub: String, tab: Tab) {
        self.festa = Some(festa);
        self.show_notice(glyph, title, sub, tab);
        self.festa = None;
    }

    /// Passou o debounce: se a internet continua fora, avisa a queda.
    pub(super) fn net_tick(&mut self) {
        unsafe { let _ = KillTimer(self.hwnd, T_NET); }
        if net_confirma(&mut self.net_est, Instant::now()) {
            let n = &self.sys_state.net;
            let sub = match (n.connected, n.wlan) {
                (true, true) => "Wi-Fi conectado, sem acesso",
                (true, false) => "Rede conectada, sem acesso",
                _ => "Rede desconectada",
            };
            self.show_notice(ui::G_WIFI, "Sem internet".into(), sub.into(), Tab::Controls);
        }
    }

    pub(super) fn show_osd(&mut self, kind: OsdKind, value: f32, muted: bool) {
        let enabled = match kind {
            OsdKind::Volume | OsdKind::AppVolume => self.cfg.osd_volume,
            OsdKind::Brightness => self.cfg.osd_brightness,
            OsdKind::Notice => true,
            OsdKind::Charge => self.cfg.charge_animation,
        };
        if !enabled || self.hidden {
            return;
        }
        let changed = self.osd_kind != kind || (self.osd_value - value).abs() > 0.001 || self.osd_muted != muted;
        self.osd_kind = kind;
        self.osd_value = value;
        self.osd_muted = muted;
        if self.osd.go(1.0) {
            self.start_anim();
        }
        let ms = match kind {
            OsdKind::Notice => self.cfg.notice_ms,
            OsdKind::Charge => self.cfg.osd_ms.max(2600),
            _ => self.cfg.osd_ms,
        };
        unsafe { SetTimer(self.hwnd, T_OSD, ms.max(200), None) };
        if changed && !self.animating() {
            self.paint();
        }
    }

    /// Foco do Pomodoro e perfil Jogo (ou jogo em tela cheia) deixam o aviso quieto.
    fn silenciado(&self, glyph: char) -> bool {
        let urgent = glyph == ui::G_CALL; // ligação no celular sempre aparece
        // foco do Pomodoro: só o que importa (chamada, lembrete, agenda, timer, o que você pediu)
        let focusing = self.cfg.focus_silence && self.focus_end.is_some() && !self.focus_break;
        (focusing && ![ui::G_CALL, ui::G_TIMER, ui::G_BELL, ui::G_TODAY_PUB, ui::G_COPY, ui::G_CAPTURE, ui::G_CAM].contains(&glyph))
            || (!urgent && (self.cfg.profile == "jogo" || (self.cfg.quiet_in_games && self.game.is_some())))
    }

    pub(super) fn show_notice(&mut self, glyph: char, title: String, mut sub: String, tab: Tab) {
        if glyph == ui::G_COPY && obs::seguro() {
            sub.clear(); // "Copiado" sem mostrar o que foi copiado
        }
        if self.silenciado(glyph) {
            log(&format!("aviso silenciado: {title}"));
            return;
        }
        // no jogo a ilha é só a faixa: o aviso aparece nela por uns segundos
        if let Some(g) = self.game.as_mut() {
            g.msg = Some((if sub.is_empty() { title } else { format!("{title} · {sub}") }, Instant::now() + std::time::Duration::from_secs(6)));
            self.paint();
            return;
        }
        self.claude_notice = false;
        self.swatch = None;
        self.notice_open = None;
        self.notice_app = None;
        self.update_notice = None;
        {
            let low = title.to_lowercase();
            let festa = self.festa.filter(|_| self.call.is_none());
            let mood = if festa == Some(Festa::Triste) {
                face::Mood::Worried
            } else if festa.is_some() || (self.cfg.face_routine && (glyph == ui::G_DOWNLOAD || glyph == ui::G_CHECK || glyph == ui::G_BALL) && !low.contains("falhou")) {
                face::Mood::Party
            } else if glyph == ui::G_CHECK {
                face::Mood::Happy
            } else if ["falhou", "erro", "não deu", "não consegui"].iter().any(|k| low.contains(k)) {
                face::Mood::Stressed
            } else {
                face::Mood::Surprised
            };
            // triste é rápido; o resto dura o aviso e mais um pouco depois que ele recolhe
            let secs = if festa == Some(Festa::Triste) { 2.0 } else { self.cfg.notice_ms as f32 / 1000.0 + 2.5 };
            self.face.react(mood, secs, Instant::now());
            if festa == Some(Festa::Comemora) && confete_liberado(self.cfg.animations, self.game.is_some(), self.video, self.call.is_some(), self.hidden) {
                self.confete = Some(Instant::now());
                self.start_anim();
            }
            unsafe {
                SetTimer(self.hwnd, T_FACE, 50, None);
            }
        }
        self.osd_glyph = glyph;
        self.osd_title = title;
        self.osd_sub = sub;
        self.tab_hint = Some((tab, Instant::now()));
        // força redesenho mesmo se o pop-up já estava aberto com outro texto
        self.osd_kind = OsdKind::Notice;
        self.osd_value = -1.0;
        self.show_osd(OsdKind::Notice, 0.0, false);
    }

    pub(super) fn sys_changed(&mut self) {
        let (snapshot, events) = {
            let mut st = self.sys.state.lock().unwrap();
            let ev: Vec<sys::Event> = st.events.drain(..).collect();
            (st.clone(), ev)
        };
        self.sys_state = snapshot;
        match net_passo(&mut self.net_est, self.sys_state.net.internet, Instant::now()) {
            NetPasso::Agendar => unsafe { SetTimer(self.hwnd, T_NET, NET_DEBOUNCE.as_millis() as u32, None); },
            NetPasso::Voltou(d) => self.show_notice(ui::G_WIFI, "Internet voltou".into(), format!("após {}", duracao_queda(d)), Tab::Controls),
            NetPasso::Nada => (),
        }
        self.push_dock();
        let max_scroll = self.sys_state.notifs.len().saturating_sub(ui::notif_rows(&self.cfg));
        self.notif_scroll = self.notif_scroll.min(max_scroll);
        for e in events {
            match e {
                sys::Event::BtConnected(name) => {
                    // a bateria chega uns segundos depois de conectar
                    self.bat_connect.push((name.clone(), Instant::now()));
                    self.batteries.refresh(4000);
                    self.batteries.refresh(12000);
                    if self.cfg.notice_bluetooth {
                        self.show_notice(ui::G_BT, name, "Conectado".into(), Tab::Controls);
                    }
                }
                sys::Event::BtDisconnected(name) if self.cfg.notice_bluetooth => self.show_notice(ui::G_BT, name, "Desconectado".into(), Tab::Controls),
                sys::Event::Notification(n) if self.cfg.notice_notifications => {
                    let (ntitle, nbody) = obs::aviso(&n.app, n.title.clone(), n.body.clone());
                    let title = if n.app.is_empty() || ntitle == obs::so_app(&n.app) { ntitle } else { format!("{} · {}", n.app, ntitle) };
                    // só aponta o app se o aviso de fato sai na ilha (senão o clique levaria ao app de um aviso quieto)
                    let aparece = !self.silenciado(ui::G_BELL) && self.game.is_none();
                    self.show_notice(ui::G_BELL, title, nbody, Tab::Notifs);
                    if aparece {
                        self.notice_app = Some(n.app.clone()).filter(|a| !a.is_empty());
                    }
                    dock_win::nudge(&n.app);
                }
                _ => {}
            }
        }
        if !self.animating() {
            self.paint();
        }
    }

    pub(super) fn volume_key(&mut self, vk: u16) {
        let Some(a) = self.audio.as_ref() else { return };
        if vk == VK_VOLUME_UP.0 {
            a.change(0.02);
        } else if vk == VK_VOLUME_DOWN.0 {
            a.change(-0.02);
        } else if vk == VK_VOLUME_MUTE.0 {
            a.toggle_mute();
        }
        // mostra já (no 100% o Windows não manda evento, nada mudou)
        if let Some((v, m)) = a.get() {
            self.show_osd(OsdKind::Volume, v, m);
        }
    }

    pub(super) fn wheel(&mut self, delta: i16) {
        if self.settings_open() && self.compose.is_some() {
            return;
        }
        if self.settings_open() {
            let s = self.r.scale;
            let max = settings::max_scroll(&self.cfg, &self.set_view, s);
            self.set_view.scroll = (self.set_view.scroll - delta as f32 / 120.0 * 40.0 * s).clamp(0.0, max);
            self.paint();
            return;
        }
        if self.open.value > 0.5 && self.tab == Tab::Notifs {
            let max = self.sys_state.notifs.len().saturating_sub(ui::notif_rows(&self.cfg));
            self.notif_scroll = if delta < 0 { (self.notif_scroll + 1).min(max) } else { self.notif_scroll.saturating_sub(1) };
            self.paint();
            return;
        }
        if self.open.value > 0.5 && self.tab == Tab::Controls && self.hovered == Some(Action::QuickTimer) {
            if self.timer_end.is_none() && self.timer_paused.is_none() {
                let step = if self.timer_min >= 15 { 5 } else { 1 };
                let up = delta > 0;
                self.timer_min = if up { (self.timer_min + step).min(180) } else { self.timer_min.saturating_sub(step).max(1) };
                if !up && self.timer_min > 15 && self.timer_min % 5 != 0 {
                    self.timer_min -= self.timer_min % 5;
                }
                self.paint();
            }
            return;
        }
        if !self.cfg.wheel_volume {
            return;
        }
        let step = 0.02 * (delta as f32 / 120.0);
        let Some(a) = self.audio.as_ref() else { return };
        if self.cfg.wheel_target == config::WheelTarget::App {
            if let Some(app) = self.now.as_ref().map(|m| m.app.clone()).filter(|s| !s.is_empty()) {
                if let Some((v, m)) = a.change_app(&app, step) {
                    self.show_osd(OsdKind::AppVolume, v, m);
                    return;
                }
            }
        }
        a.change(step);
        if let Some((v, m)) = a.get() {
            self.show_osd(OsdKind::Volume, v, m);
        }
    }

    /// Lê os apps com som (mixer da aba Controles). O sistema vem primeiro.
    pub(super) fn refresh_mixer(&mut self) {
        let Some(au) = self.audio.as_ref() else {
            self.mixer_rows.clear();
            self.mixer_keys.clear();
            return;
        };
        let mut keys = vec![String::new()];
        let (v, m) = au.get().unwrap_or((0.0, false));
        let mut rows = vec![ui::MixerRow { name: "Sistema".into(), volume: v, muted: m }];
        for (k, name, v, m) in au.app_sessions() {
            keys.push(k);
            rows.push(ui::MixerRow { name, volume: v, muted: m });
        }
        self.mixer_keys = keys;
        self.mixer_rows = rows;
    }

    /// Chuva chegando em até 30 min: um aviso por chuva (de novo só depois de 3 h).
    pub(super) fn rain_check(&mut self) {
        if !self.cfg.rain_alert {
            return;
        }
        let Some(mins) = self.weather_now.as_ref().and_then(|w| w.rain_in) else { return };
        if mins > 30 || self.rain_alerted.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3 * 3600)) {
            return;
        }
        self.rain_alerted = Some(Instant::now());
        let title = if mins == 0 { "Começou a chover".to_string() } else { format!("Chuva em ~{mins} min") };
        let place = self.weather_now.as_ref().map(|w| w.place.clone()).unwrap_or_default();
        let sub = if place.is_empty() { "Bom levar um guarda-chuva".to_string() } else { format!("{place} · bom levar um guarda-chuva") };
        self.show_notice(ui::G_RAIN, title, sub, Tab::Today);
    }

    /// De hora em hora a ilha fechada se alarga por 8 s e mostra o clima.
    pub(super) fn weather_peek(&mut self) {
        if !self.cfg.weather_peek || self.weather_peeked.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3600)) {
            return;
        }
        // ninguém olhando ou ilha ocupada: tenta de novo no próximo minuto
        if self.hidden || self.video || self.game.is_some() || self.open.value > 0.0 || self.osd.to > 0.0 || idle_secs() > 300 {
            return;
        }
        let Some(w) = &self.weather_now else { return };
        let glyph = ui::weather_glyph(w);
        if self.silenciado(glyph) {
            return;
        }
        let title = format!("{:.0}° · {}", w.temp, w.describe());
        let mut sub = if w.place.is_empty() { String::new() } else { format!("{} · ", w.place) };
        sub += &format!("{:.0}° / {:.0}°", w.max, w.min);
        if let Some(p) = w.rain_prob {
            sub += &format!(" · chuva {p}%");
        }
        self.weather_peeked = Some(Instant::now());
        self.show_notice(glyph, title, sub, Tab::Today);
        unsafe {
            SetTimer(self.hwnd, T_OSD, 8000, None);
        }
    }

    /// Uso contínuo: parar 5 min zera; passou de `break_minutes`, aviso de pausa.
    pub(super) fn break_check(&mut self) {
        let idle = std::time::Duration::from_secs(idle_secs() as u64);
        let now = Instant::now();
        if idle >= std::time::Duration::from_secs(5 * 60) {
            self.active_since = None;
            self.water_at = None;
            self.eyes_at = None;
            return;
        }
        self.body_check(now);
        if !self.cfg.break_reminder {
            self.active_since = None;
            return;
        }
        let since = *self.active_since.get_or_insert(now);
        let limit = std::time::Duration::from_secs(self.cfg.break_minutes.max(5) as u64 * 60);
        // jogo em tela cheia: espera acabar (o aviso sai na faixa e atrapalha)
        if now.duration_since(since) >= limit && self.game.is_none() {
            self.active_since = Some(now);
            let mins = self.cfg.break_minutes.max(5);
            self.face.react(face::Mood::Sleepy, 12.0, now);
            self.show_notice(ui::G_EYE, "Hora de uma pausa".into(), format!("{mins} min direto · olhe para longe por 20 s"), Tab::Media);
        }
    }

    // ---------- reunião, carregador, captura, cor por app, perfis ----------

    /// Água e 20-20-20: contam o uso contínuo; não aparecem em jogo, vídeo, reunião nem foco.
    fn body_check(&mut self, now: Instant) {
        let quiet = self.game.is_some() || self.video || self.call.is_some() || self.hidden || (self.focus_end.is_some() && !self.focus_break);
        let due = |at: &mut Option<Instant>, mins: u32| -> bool {
            if mins == 0 {
                *at = None;
                return false;
            }
            let t = *at.get_or_insert(now);
            if now.duration_since(t).as_secs() >= mins as u64 * 60 {
                *at = Some(now);
                return !quiet;
            }
            false
        };
        let water = due(&mut self.water_at, self.cfg.water_min);
        // sem o `!water` antes, o 20-20-20 zeraria seu tempo sem mostrar; fica para o próximo tick
        let eyes = !water && due(&mut self.eyes_at, self.cfg.eyes_min);
        if water {
            self.show_notice(ui::G_RAIN, "Hora de beber água".into(), format!("Um copo agora · a cada {} min", self.cfg.water_min), self.tab);
        } else if eyes {
            self.show_notice(ui::G_EYE, "20-20-20".into(), "Olhe para algo a uns 6 metros por 20 segundos".into(), self.tab);
        }
    }

    /// Contagens da config que ainda vão chegar (nome, dias).
    pub(super) fn countdowns(&self) -> Vec<(String, i64)> {
        let t = unsafe { GetLocalTime() };
        countdown::upcoming(&self.cfg.countdowns, (t.wYear as i64, t.wMonth as i64, t.wDay as i64))
    }

    /// A contagem mais perto, se faltar até `countdown_days`.
    pub(super) fn countdown_now(&self) -> Option<String> {
        if self.cfg.countdowns.trim().is_empty() {
            return None;
        }
        self.countdowns().into_iter().find(|(_, d)| *d <= self.cfg.countdown_days as i64).map(|(n, d)| countdown::label(&n, d))
    }

    /// Placar novo: atualiza a ilha e avisa começo, gol e fim.
    pub(super) fn home_changed(&mut self) {
        let (list, rang, err) = {
            let mut st = self.home.state.lock().unwrap();
            (st.entities.clone(), std::mem::take(&mut st.rang), st.error.clone())
        };
        if err.is_some() && list.is_empty() {
            log(&format!("home assistant: {}", err.as_deref().unwrap_or("")));
        }
        self.home_now = list;
        for name in rang {
            log(&format!("campainha: {name}"));
            self.face.react(face::Mood::Surprised, 3.0, Instant::now());
            self.show_notice(ui::G_BELL, "Tocaram a campainha".into(), name, Tab::Controls);
        }
        self.paint();
    }

    pub(super) fn quotes_changed(&mut self) {
        self.quotes_now = self.quotes.state.lock().unwrap().clone();
        let hits: Vec<(quotes::Alert, quotes::Quote)> = std::mem::take(&mut *self.quotes.alerts.lock().unwrap());
        for (r, q) in hits {
            log(&format!("cotação: {} {} {}", q.code, if r.above { ">" } else { "<" }, r.limit));
            let what = if r.above { "subiu" } else { "caiu" };
            let lim = quotes::money(&quotes::Quote { value: r.limit, ..q.clone() });
            self.show_notice(ui::G_CHART, format!("{} {what}: {}", q.code, quotes::money(&q)), format!("Passou de {lim} · {} hoje", quotes::change(&q)), Tab::Today);
        }
    }

    pub(super) fn football_changed(&mut self) {
        self.football_now = self.football.state.lock().unwrap().clone();
        let evs: Vec<(football::Event, football::Match)> = std::mem::take(&mut *self.football.events.lock().unwrap());
        for (e, m) in evs {
            log(&format!("futebol: {e:?} {}", m.score()));
            match e {
                football::Event::Kickoff => self.show_notice(ui::G_BALL, format!("Começou: {} × {}", m.home, m.away), m.league.clone(), Tab::Today),
                football::Event::Goal(true) => {
                    self.show_festa(avisos::Festa::Comemora, ui::G_BALL, format!("GOL do {}!", m.mine()), format!("{} · {}", m.score(), m.clock), Tab::Today);
                }
                football::Event::Goal(false) => {
                    let other = if m.mine_home { &m.away } else { &m.home };
                    self.show_notice(ui::G_INFO, format!("Gol do {other}"), format!("{} · {}", m.score(), m.clock), Tab::Today);
                    self.face.react(face::Mood::Worried, 6.0, Instant::now());
                }
                football::Event::Final => {
                    let (a, b) = m.goals();
                    let how = if a > b { "Vitória" } else if a < b { "Derrota" } else { "Empate" };
                    self.show_notice(ui::G_BALL, format!("Fim de jogo · {how}"), m.score(), Tab::Today);
                    if a < b {
                        self.face.react(face::Mood::Worried, 6.0, Instant::now());
                    }
                }
            }
        }
        if !self.animating() {
            self.paint();
        }
    }

    /// Texto do recorte pronto.
    pub(super) fn ocr_done(&mut self) {
        let Some(r) = self.ocr_result.lock().unwrap().take() else { return };
        match r {
            Ok(t) if !t.trim().is_empty() => {
                if !set_clipboard(&t) {
                    self.show_notice(ui::G_WARN, "Não consegui copiar".into(), "Outro programa está usando a área de transferência".into(), self.tab);
                    return;
                }
                let lines = t.lines().count();
                let first: String = t.lines().next().unwrap_or("").chars().take(50).collect();
                log(&format!("ocr: {lines} linha(s)"));
                let sub = if lines > 1 { format!("{first}… ({lines} linhas)") } else { first };
                self.show_notice(ui::G_COPY, "Texto copiado".into(), sub, self.tab);
            }
            Ok(_) => self.show_notice(ui::G_INFO, "Nenhum texto no recorte".into(), "Tente uma área maior ou com mais contraste".into(), self.tab),
            Err(e) => {
                log(&format!("ocr: falhou: {e}"));
                self.show_notice(ui::G_WARN, "Não consegui ler o texto".into(), crate::platform::por_sistema("Instale um idioma com reconhecimento de texto no Windows", "Instale tesseract e tesseract-data-por").into(), self.tab);
            }
        }
    }

    /// Troca a saída de som: `want` vazio = a próxima.
    pub(super) fn switch_output(&mut self, want: &str) {
        let list = audio::outputs();
        match audio::choose(&list, want, &self.cfg.audio_outputs) {
            Some(i) if audio::set_output(&list[i].id) => {
                log(&format!("som: saída -> {}", list[i].name));
                self.show_notice(ui::G_SPEAKER, "Saída de som".into(), list[i].name.clone(), Tab::Controls);
            }
            Some(_) => self.show_notice(ui::G_WARN, "Não deu para trocar a saída".into(), "O sistema recusou".into(), Tab::Controls),
            None if want.trim().is_empty() => self.show_notice(ui::G_SPEAKER, "Só tem uma saída de som".into(), list.iter().find(|o| o.default).map(|o| o.name.clone()).unwrap_or_default(), Tab::Controls),
            None => self.show_notice(ui::G_SPEAKER, format!("Não achei \"{want}\""), list.iter().map(|o| o.name.clone()).collect::<Vec<_>>().join(" · ").chars().take(70).collect(), Tab::Controls),
        }
    }

    /// Layout de janelas: arruma agora e, se abriu programas, de novo daqui a pouco.
    pub(super) fn load_layout(&mut self, name: &str) {
        match layouts::restore(name, self.cfg.layout_launch) {
            Some((moved, opened)) => {
                log(&format!("layout: {name}: {moved} janelas, abrindo {opened}"));
                let sub = if opened > 0 { format!("{moved} janelas no lugar · abrindo {opened}") } else { format!("{moved} janelas no lugar") };
                self.show_notice(ui::G_WINDOWS, format!("Layout \"{name}\""), sub, self.tab);
                if opened > 0 {
                    self.layout_pass = Some((name.to_string(), 2));
                    unsafe { SetTimer(self.hwnd, T_LAYOUT, 3500, None) };
                }
            }
            None => self.show_notice(ui::G_WINDOWS, format!("Não achei o layout \"{name}\""), "Digite: salvar layout nome".into(), self.tab),
        }
    }

    pub(super) fn layout_tick(&mut self) {
        let Some((name, left)) = self.layout_pass.take() else {
            unsafe {
                let _ = KillTimer(self.hwnd, T_LAYOUT);
            }
            return;
        };
        let _ = layouts::restore(&name, false);
        if left > 1 {
            self.layout_pass = Some((name, left - 1));
            unsafe { SetTimer(self.hwnd, T_LAYOUT, 5000, None) };
        } else {
            unsafe {
                let _ = KillTimer(self.hwnd, T_LAYOUT);
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn start_picker(&mut self) {
        if self.picker.is_none() {
            self.picker = Some(self.hwnd);
            crate::linux::capturas::cor();
        }
    }

    /// No Linux quem escolhe (e cancela) é a lupa do próprio KWin.
    #[cfg(target_os = "linux")]
    pub(super) fn picker_done(&mut self, _: bool) {}

    /// A cor escolhida, ou `None` se desistiu.
    pub(super) fn cor_escolhida(&mut self, cor: Option<(u8, u8, u8)>) {
        self.picker = None;
        if let Some((r, g, b)) = cor {
            let hex = format!("#{r:02X}{g:02X}{b:02X}");
            set_clipboard(&hex);
            log(&format!("conta-gotas: {hex}"));
            self.show_notice(ui::G_COLOR, format!("{hex} copiado"), format!("rgb({r}, {g}, {b})"), self.tab);
            self.swatch = Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]);
        } else {
            self.swatch = None;
            unsafe { SetTimer(self.hwnd, T_OSD, 200, None) };
        }
        self.paint();
    }

    /// Conta-gotas: janela invisível na tela toda que pega o clique.
    #[cfg(windows)]
    pub(super) fn start_picker(&mut self) {
        if self.picker.is_some() {
            return;
        }
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            let cls = w!("IlhotaConta");
            let wc = WNDCLASSW { lpfnWndProc: Some(picker_proc), hInstance: hinst.into(), lpszClassName: cls, hCursor: LoadCursorW(None, IDC_CROSS).unwrap_or_default(), ..Default::default() };
            RegisterClassW(&wc); // já registrada: tudo bem
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let (w, h) = (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN));
            let Ok(hw) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW, cls, w!(""), WS_POPUP, x, y, w, h, None, None, hinst, None) else { return };
            // quase transparente: dá para ver tudo, mas o clique vem para cá
            let _ = SetLayeredWindowAttributes(hw, windows::Win32::Foundation::COLORREF(0), 1, LWA_ALPHA);
            let _ = ShowWindow(hw, SW_SHOW);
            let _ = SetForegroundWindow(hw);
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(hw);
            self.picker = Some(hw);
            SetTimer(self.hwnd, T_PICKER, 30_000, None);
        }
        log("conta-gotas: aberto");
        self.show_notice(ui::G_COLOR, "Conta-gotas".into(), "Clique para copiar · Esc sai".into(), self.tab);
        self.picker_update();
    }

    /// Cor sob o mouse: (r, g, b).
    #[cfg(windows)]
    fn pixel_under_mouse() -> (u8, u8, u8) {
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let dc = windows::Win32::Graphics::Gdi::GetDC(None);
            let c = windows::Win32::Graphics::Gdi::GetPixel(dc, p.x, p.y).0;
            windows::Win32::Graphics::Gdi::ReleaseDC(None, dc);
            ((c & 0xff) as u8, ((c >> 8) & 0xff) as u8, ((c >> 16) & 0xff) as u8)
        }
    }

    #[cfg(windows)]
    fn picker_update(&mut self) {
        if self.picker.is_none() {
            return;
        }
        let (r, g, b) = Self::pixel_under_mouse();
        self.osd_glyph = ui::G_COLOR;
        self.osd_title = format!("#{r:02X}{g:02X}{b:02X}");
        self.osd_sub = format!("rgb({r}, {g}, {b}) · clique copia · Esc sai");
        self.swatch = Some([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]);
        // segura o aviso aberto enquanto escolhe
        unsafe { SetTimer(self.hwnd, T_OSD, 60_000, None) };
        if !self.animating() {
            self.paint();
        }
    }

    #[cfg(windows)]
    pub(super) fn picker_done(&mut self, copy: bool) {
        let Some(hw) = self.picker.take() else { return };
        let (r, g, b) = Self::pixel_under_mouse();
        unsafe {
            let _ = KillTimer(self.hwnd, T_PICKER);
            let _ = DestroyWindow(hw);
        }
        self.cor_escolhida(copy.then_some((r, g, b)));
    }

    /// Selo da ilha fechada: chamada (vermelho) > timer > evento chegando.
    pub(super) fn badge(&self) -> Option<(char, String, bool)> {
        if let Some(t) = obs::faixa() {
            return Some((ui::G_LIVE, t, true));
        }
        if let Some((_, since)) = &self.call {
            let g = if self.mic_muted { ui::G_MIC_OFF } else { ui::G_MIC };
            return Some((g, ui::mmss(since.elapsed().as_secs() as f64), true));
        }
        if let Some(m) = self.football_now.as_ref().filter(|m| m.phase == football::Phase::Live) {
            return Some((ui::G_BALL, format!("{} {}×{} {}", m.home_abbr, m.hs, m.aws, m.away_abbr), false));
        }
        if self.pill_timer().active {
            return None;
        }
        let now = gcal::now_unix();
        let limit = self.cfg.event_countdown_min as i64 * 60;
        let left = self.cal_state.events.iter().filter(|e| e.start > now).map(|e| e.start - now).min();
        if let Some(left) = left.filter(|l| limit > 0 && *l <= limit) {
            return Some((ui::G_TODAY_PUB, format!("{} min", (left + 59) / 60), false));
        }
        // cotação escolhida para o selo
        let code = quotes::codes(&self.cfg.quote_badge).into_iter().next()?;
        let q = self.quotes_now.iter().find(|q| q.code == code)?;
        Some((ui::G_CHART, quotes::money(q).replace("US$ ", "$").replace("€ ", "€"), false))
    }

    /// Lê a placa de vídeo (abre a NVML na primeira vez).
    pub(super) fn sample_temps(&mut self) {
        if self.nvml.is_none() && !self.nvml_tried {
            self.nvml_tried = true;
            self.nvml = gputemp::Gpu::open();
        }
        self.temps = self.nvml.as_ref().map(|n| ui::Temps { gpu_c: n.temp(), gpu_util: n.util(), vram: n.vram() });
    }

    /// Uma vez por minuto: GPU passou do limite? (fora do jogo; no jogo a faixa já fica vermelha)
    pub(super) fn temp_check(&mut self) {
        let limit = self.cfg.temp_alert_c;
        if limit == 0 {
            return;
        }
        self.sample_temps();
        let Some(c) = self.temps.and_then(|t| t.gpu_c) else { return };
        if c < limit || self.temp_alert_at.is_some_and(|t| t.elapsed().as_secs() < 600) {
            return;
        }
        self.temp_alert_at = Some(Instant::now());
        log(&format!("gpu quente: {c} °C"));
        self.show_notice(ui::G_WARN, format!("GPU quente: {c} °C"), format!("Passou de {limit} °C · veja a ventilação"), Tab::Controls);
    }

    /// Primeiro uso do dia (a partir das 5h): agenda, clima e tarefas.
    pub(super) fn morning_check(&mut self) {
        if !self.cfg.morning_summary || self.hidden || self.game.is_some() || self.video {
            return;
        }
        let t = unsafe { GetLocalTime() };
        if t.wHour < 5 {
            return;
        }
        let today = format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay);
        let file = config::dir().join("resumo-do-dia.txt");
        if std::fs::read_to_string(&file).ok().as_deref().map(str::trim) == Some(today.as_str()) {
            return;
        }
        // espera a agenda chegar (até uns minutos depois de abrir) e alguém estar usando o PC
        let idle = idle_secs();
        let waiting_cal = self.cal_state.connected && self.cal_state.events.is_empty() && self.born.elapsed().as_secs() < 180;
        if idle > 120 || waiting_cal {
            return;
        }
        // a marca em memória impede repetir a cada minuto se o arquivo não puder ser gravado
        if !self.reminded.insert(format!("resumo:{today}")) {
            return;
        }
        if let Err(e) = std::fs::write(&file, &today) {
            log(&format!("resumo do dia: não gravou o marcador: {e}"));
        }
        let (title, mut sub) = morning_text(t.wHour as u32, &self.cal_state.events, self.weather_now.as_ref(), self.notes.items.iter().filter(|n| !n.done).count(), gcal::now_unix());
        if let Some(c) = self.countdown_now() {
            sub = format!("{sub} · {c}");
        }
        log(&format!("resumo do dia: {sub}"));
        self.show_notice(ui::G_TODAY_PUB, title, sub, Tab::Today);
    }

    /// Evento com link que já dá para entrar: de 15 min antes até o fim.
    pub(super) fn join_index(&self) -> Option<usize> {
        let now = gcal::now_unix();
        self.cal_state.events.iter().position(|e| !e.link.is_empty() && e.start > 0 && now >= e.start - 15 * 60 && now < e.end.max(e.start + 60))
    }

    /// N min antes de uma reunião com link: aviso que entra com um clique.
    pub(super) fn join_check(&mut self) {
        let before = self.cfg.meeting_join_min as i64 * 60;
        if before == 0 {
            return;
        }
        let now = gcal::now_unix();
        let Some(e) = self.cal_state.events.iter().find(|e| !e.link.is_empty() && e.start > 0 && now >= e.start - before && now < e.start + 5 * 60).cloned() else { return };
        if !self.reminded.insert(format!("join:{}@{}", e.id, e.start)) {
            return;
        }
        let left = ((e.start - now) as f32 / 60.0).round() as i64;
        let when = if left <= 0 { "Começando agora".to_string() } else { format!("Em {left} min") };
        self.show_notice(ui::G_CAM, format!("Entrar: {}", e.title), format!("{when} · clique para entrar"), Tab::Today);
        // o link vem de fora (convite): só web abre no clique, nunca caminho de programa
        if e.link.starts_with("https://") {
            self.notice_open = Some(e.link.clone());
        }
    }

    /// Microfone em uso por um app de chamada = reunião.
    pub(super) fn update_call(&mut self) {
        let app = if self.cfg.meeting_mode { self.in_use.mic.iter().find(|a| is_call_app(a)).cloned() } else { None };
        match (app, self.call.is_some()) {
            (Some(a), false) => {
                log(&format!("chamada: começou ({a})"));
                self.call = Some((call_name(&a), Instant::now()));
                self.mic_muted = audio::mic_mute(false).unwrap_or(false);
                unsafe { SetTimer(self.hwnd, T_CALL, 1000, None) };
            }
            (None, true) => {
                if let Some((a, since)) = self.call.take() {
                    log(&format!("chamada: terminou ({a}, {})", ui::mmss(since.elapsed().as_secs() as f64)));
                }
                unsafe {
                    let _ = KillTimer(self.hwnd, T_CALL);
                }
            }
            _ => {}
        }
    }

    /// Mudou a energia: ligar o carregador anima a carga.
    pub(super) fn power_changed(&mut self) {
        #[cfg(windows)]
        let (bateria, ac) = {
            use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
            let mut st = SYSTEM_POWER_STATUS::default();
            if unsafe { GetSystemPowerStatus(&mut st) }.is_err() {
                return;
            }
            let tem = st.BatteryFlag != 128 && st.BatteryFlag != 255 && st.BatteryLifePercent <= 100;
            (tem.then_some(st.BatteryLifePercent), st.ACLineStatus == 1)
        };
        #[cfg(target_os = "linux")]
        let (bateria, ac) = crate::linux::stats::energia();
        #[cfg(target_os = "linux")]
        dock_win::energia_mudou();
        let was = self.ac_online.replace(ac);
        let Some(pct) = bateria else { return };
        self.sampler.sample();
        if ac && was == Some(false) && !self.hidden && self.game.is_none() {
            self.show_osd(OsdKind::Charge, pct as f32 / 100.0, false);
        } else if !self.animating() {
            self.paint();
        }
    }

    /// Recorte que vira texto: mesma captura, mas a imagem vai para o OCR.
    pub(super) fn start_ocr(&mut self) {
        self.ocr_pending = true;
        self.start_snip();
    }

    /// Recorte do Windows; a imagem vem pela área de transferência.
    pub(super) fn start_capture(&mut self) {
        if !self.cfg.quick_capture {
            return;
        }
        self.ocr_pending = false;
        self.start_snip();
    }

    fn start_snip(&mut self) {
        #[cfg(windows)]
        if !self.cfg.launcher_clipboard {
            unsafe {
                let _ = windows::Win32::System::DataExchange::AddClipboardFormatListener(self.hwnd);
            }
        }
        self.capture_pending = Some(Instant::now());
        self.animate_to(0.0);
        #[cfg(windows)]
        open_uri("ms-screenclip:");
        #[cfg(target_os = "linux")]
        crate::linux::capturas::recortar();
    }

    /// Lê a imagem da captura e guarda na Prateleira. `false` = ainda não chegou.
    pub(super) fn try_capture(&mut self) -> bool {
        if self.capture_pending.is_none() {
            return true;
        }
        if self.ocr_pending {
            let Some(bytes) = capture::clipboard_image() else { return false };
            self.capture_pending = None;
            self.ocr_pending = false;
            unsafe {
                let _ = KillTimer(self.hwnd, T_CAPTURE);
            }
            let (out, hwnd) = (self.ocr_result.clone(), self.hwnd.0 as isize);
            let _ = std::thread::Builder::new().name("ocr".into()).spawn(move || {
                *out.lock().unwrap() = Some(ocr::recognize(&bytes));
                crate::platform::post(hwnd, ocr::WM_OCR, 0, 0);
            });
            return true;
        }
        let st = unsafe { GetLocalTime() };
        let stamp = format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
        let Some(p) = capture::save_clipboard_image(&stamp) else { return false };
        self.capture_pending = None;
        unsafe {
            let _ = KillTimer(self.hwnd, T_CAPTURE);
        }
        log(&format!("captura: {}", p.display()));
        let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        shelf::merge(&mut self.shelf_items, vec![p]);
        shelf::save(&self.shelf_items);
        self.show_notice(ui::G_CAPTURE, "Captura na Prateleira".into(), name, Tab::Shelf);
        true
    }

    /// Cor de destaque do app em foco (ou a do config).
    pub(super) fn update_app_accent(&mut self) {
        let base = Theme::from(&self.cfg).accent;
        let col = if self.cfg.app_accent {
            unsafe {
                let mut pid = 0u32;
                GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
                foreground_exe(pid).and_then(|exe| app_color(&self.cfg.app_colors, &exe))
            }
        } else {
            None
        };
        let new = col.unwrap_or(base);
        if new != self.theme.accent {
            self.theme.accent = new;
            if !self.animating() {
                self.paint();
            }
        }
    }

    pub(super) fn set_profile(&mut self, p: &str) {
        let (title, sub) = match p {
            "trabalho" => ("Perfil Trabalho", "Abas de trabalho"),
            "jogo" => ("Perfil Jogo", "Poucas abas e avisos quietos"),
            _ => ("Perfil Normal", "Todas as abas e avisos"),
        };
        // aviso antes de entrar no Jogo (ele já sairia quieto); ao sair, depois, senão o perfil Jogo ainda silencia
        if p == "jogo" {
            self.show_notice(ui::G_CHECK, title.into(), sub.into(), Tab::Media);
        }
        self.cfg.profile = p.to_string();
        if p != "jogo" {
            self.show_notice(ui::G_CHECK, title.into(), sub.into(), Tab::Media);
        }
        if let Err(e) = settings::save(&self.cfg, &["profile"]) {
            eprintln!("salvar perfil: {e}");
        }
        if self.tab != Tab::Settings && !ui::visible_tabs(&self.cfg, !self.act_list.is_empty()).iter().any(|(t, _)| *t == self.tab) {
            self.tab = Tab::Media;
        }
        self.paint();
    }

    /// Lembretes das notas que venceram.
    pub(super) fn notes_due(&mut self) {
        let due = self.notes.due(notes::now_unix());
        if due.is_empty() {
            return;
        }
        self.notes.save();
        let title = if due.len() == 1 { "Lembrete".to_string() } else { format!("{} lembretes", due.len()) };
        self.show_notice(ui::G_BELL, title, due.join(" · "), Tab::Notes);
    }

    pub(super) fn schedule_minute(&self) {
        let t = unsafe { GetLocalTime() };
        let ms = (60 - t.wSecond as u32) * 1000 - t.wMilliseconds as u32 + 50;
        unsafe { SetTimer(self.hwnd, T_MINUTE, ms, None) };
    }
}

/// Apps que usam o microfone para chamada (navegadores: Meet, Teams web...).
fn is_call_app(name: &str) -> bool {
    let n = name.to_lowercase();
    // chaves curtas (arc, meet, lync) só pelo nome exato: senão "search" ou "meeting" casariam
    ["teams", "zoom", "slack", "skype", "webex", "whatsapp", "telegram", "signal", "chrome", "msedge", "firefox", "brave", "opera", "vivaldi", "arc", "meet", "facetime", "lync"].iter().any(|k| if k.len() <= 4 { n == *k } else { n.contains(k) })
}

/// Nome bonito do app da chamada.
fn call_name(name: &str) -> String {
    let n = name.to_lowercase();
    let known = [("teams", "Teams"), ("zoom", "Zoom"), ("discord", "Discord"), ("slack", "Slack"), ("whatsapp", "WhatsApp"), ("msedge", "Edge"), ("chrome", "Chrome"), ("firefox", "Firefox"), ("brave", "Brave"), ("telegram", "Telegram"), ("webex", "Webex"), ("skype", "Skype")];
    if let Some((_, pretty)) = known.iter().find(|(k, _)| n.contains(k)) {
        return pretty.to_string();
    }
    let mut c = name.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// "spotify=#1DB954, discord=#5865F2" → cor do `exe` (sem .exe, minúsculas).
fn app_color(list: &str, exe: &str) -> Option<render::Color> {
    list.split([',', ';']).find_map(|pair| {
        let (name, col) = pair.split_once('=')?;
        (name.trim().trim_end_matches(".exe").eq_ignore_ascii_case(exe)).then(|| config::parse_color(col.trim()))
    })
}

/// Título e linha do resumo da manhã.
pub(super) fn morning_text(hour: u32, events: &[gcal::Event], wx: Option<&weather::Weather>, todo: usize, now: i64) -> (String, String) {
    let title = if hour < 12 { "Bom dia" } else if hour < 18 { "Boa tarde" } else { "Boa noite" }.to_string();
    let mut parts: Vec<String> = Vec::new();
    let today: Vec<&gcal::Event> = events.iter().filter(|e| e.day.is_empty() && (e.start == 0 || e.end > now)).collect();
    match today.iter().find(|e| e.start > now) {
        Some(e) if today.len() > 1 => parts.push(format!("{} eventos · {} {}", today.len(), e.time, e.title)),
        Some(e) => parts.push(format!("{} {}", e.time, e.title)),
        None if today.is_empty() => parts.push("Agenda livre hoje".into()),
        None => parts.push(format!("{} evento(s) hoje", today.len())),
    }
    if let Some(w) = wx {
        parts.push(format!("{:.0}° {}", w.temp, w.describe().to_lowercase()));
    }
    if todo > 0 {
        parts.push(if todo == 1 { "1 tarefa".into() } else { format!("{todo} tarefas") });
    }
    (title, parts.join(" · "))
}

#[cfg(windows)]
unsafe extern "system" fn picker_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            with_app(|a| a.picker_update());
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            with_app(|a| a.picker_done(true));
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            with_app(|a| a.picker_done(false));
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == 0x1B => {
            with_app(|a| a.picker_done(false));
            LRESULT(0)
        }
        WM_KEYDOWN if wp.0 == 0x0D => {
            with_app(|a| a.picker_done(true));
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Ok(c) = LoadCursorW(None, IDC_CROSS) {
                SetCursor(c);
            }
            LRESULT(1)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod testes_chamada {
    use super::is_call_app;

    #[test]
    fn chaves_curtas_so_pelo_nome_exato() {
        // "search" e "meeting" não são apps de chamada; "Teams" e "Arc" são
        assert!(!is_call_app("search"));
        assert!(!is_call_app("meeting"));
        assert!(is_call_app("Teams"));
        assert!(is_call_app("Arc"));
        assert!(is_call_app("WhatsAppDesktop"));
    }
}

#[cfg(test)]
mod testes_festa {
    use super::confete_liberado;

    #[test]
    fn confete_respeita_modo_jogo_reuniao_e_animacoes() {
        assert!(confete_liberado(true, false, false, false, false));
        assert!(!confete_liberado(true, true, false, false, false), "modo jogo");
        assert!(!confete_liberado(true, false, true, false, false), "tela cheia/vídeo");
        assert!(!confete_liberado(true, false, false, true, false), "reunião");
        assert!(!confete_liberado(false, false, false, false, false), "animações desligadas");
        assert!(!confete_liberado(true, false, false, false, true), "ilha oculta");
    }
}

#[cfg(test)]
mod testes_net {
    use super::*;
    use std::time::Duration;

    #[test]
    fn inicio_sem_internet_nao_avisa_nem_na_volta() {
        let (mut e, t) = (NetEst::default(), Instant::now());
        assert_eq!(net_passo(&mut e, false, t), NetPasso::Nada);
        assert!(!net_confirma(&mut e, t + Duration::from_secs(60)));
        assert_eq!(net_passo(&mut e, true, t + Duration::from_secs(70)), NetPasso::Nada);
    }

    #[test]
    fn queda_curta_e_ignorada() {
        let (mut e, t) = (NetEst::default(), Instant::now());
        net_passo(&mut e, true, t);
        assert_eq!(net_passo(&mut e, false, t), NetPasso::Agendar);
        assert_eq!(net_passo(&mut e, true, t + Duration::from_secs(3)), NetPasso::Nada);
        assert!(!net_confirma(&mut e, t + Duration::from_secs(6)), "já voltou");
    }

    #[test]
    fn queda_longa_avisa_uma_vez_e_volta_com_duracao() {
        let (mut e, t) = (NetEst::default(), Instant::now());
        net_passo(&mut e, true, t);
        net_passo(&mut e, false, t);
        assert!(!net_confirma(&mut e, t + Duration::from_secs(4)), "antes do debounce");
        assert!(net_confirma(&mut e, t + Duration::from_secs(5)));
        assert!(!net_confirma(&mut e, t + Duration::from_secs(9)), "só uma vez");
        assert_eq!(net_passo(&mut e, true, t + Duration::from_secs(180)), NetPasso::Voltou(Duration::from_secs(180)));
        assert_eq!(duracao_queda(Duration::from_secs(180)), "3 min");
        assert_eq!(duracao_queda(Duration::from_secs(12)), "12 s");
        assert_eq!(duracao_queda(Duration::from_secs(3900)), "1 h 5 min");
    }
}
