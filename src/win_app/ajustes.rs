//! Configurações na ilha (painel, campos e controles) e o que aplica a config: recarregar, atalhos globais e gancho de teclado.

use super::*;

impl App {
    // ---------- configurações na ilha ----------

    /// A ilha cresce para o tamanho de painel (configurações ou novo evento).
    pub(super) fn open_panel(&mut self) {
        if !self.set_big {
            self.set_big = true;
            self.layout();
        }
        self.tab = Tab::Today;
        if self.set_mix.go(1.0) {
            self.start_anim();
        }
        self.animate_to(1.0);
    }

    pub(super) fn open_settings(&mut self) {
        if self.compose.take().is_some() {
            self.end_keyboard();
        }
        self.tour_encerrar();
        if !self.set_big {
            self.set_big = true;
            self.layout();
        }
        self.tab = Tab::Settings;
        self.refresh_calendar_label();
        if self.set_view.cat == settings::EXT_CAT {
            self.extensoes_atualizar(crate::extensoes::listar());
        }
        if self.set_mix.go(1.0) {
            self.start_anim();
        }
        self.animate_to(1.0);
    }

    // ---------- tour de boas-vindas ----------

    /// Abre o painel no primeiro cartão (primeira execução ou comando `tour`).
    pub(super) fn open_tour(&mut self) {
        if self.hidden || self.game.is_some() {
            return;
        }
        if self.launcher.is_some() {
            self.close_launcher();
        }
        self.tour = Some(0);
        if !self.set_big {
            self.set_big = true;
            self.layout();
        }
        if self.set_mix.go(1.0) {
            self.start_anim();
        }
        self.animate_to(1.0);
    }

    /// Tira o tour da tela (sem fechar o painel) e grava que já foi feito.
    pub(super) fn tour_encerrar(&mut self) {
        if self.tour.take().is_none() {
            return;
        }
        self.cfg.tour_feito = true;
        if let Err(e) = settings::save(&self.cfg, &["tour_feito"]) {
            eprintln!("salvar config: {e}");
        }
    }

    fn tour_fechar(&mut self) {
        self.tour_encerrar();
        if self.set_mix.go(0.0) {
            self.start_anim();
        }
        self.animate_to(0.0);
    }

    pub(super) fn tour_action(&mut self, a: Action) {
        let Some(i) = self.tour else { return };
        let lista = tour::passos(&self.cfg);
        match a {
            Action::TourNext => match tour::seguinte(i, lista.len()) {
                Some(n) => {
                    self.tour = Some(n);
                    self.paint();
                }
                None => self.tour_fechar(),
            },
            // "Experimentar" dispara a ação de verdade e encerra o tour
            Action::TourTry => match lista.get(i).map(|p| p.titulo) {
                Some("Lançador") => self.open_launcher(),
                Some("Explorador") => {
                    self.tour_fechar();
                    explorer::toggle(self.theme.accent);
                }
                _ => self.open_settings(),
            },
            _ => self.tour_fechar(),
        }
    }

    pub(super) fn close_settings(&mut self) {
        self.end_edit(true);
        self.set_view.defaults_armed = false;
        self.dragging = None;
        unsafe {
            let _ = ReleaseCapture();
        }
        if self.tab == Tab::Settings {
            self.tab = Tab::Media;
        }
        if self.set_mix.go(0.0) {
            self.start_anim();
        }
        if !self.hovering {
            self.animate_to(0.0);
        }
    }

    pub(super) fn settings_open(&self) -> bool {
        self.set_mix.to > 0.5
    }

    pub(super) fn refresh_calendar_label(&mut self) {
        let c = &self.cal_state;
        self.set_view.calendar_label = if !c.configured {
            "Preencha o ID acima".into()
        } else if c.connecting {
            "Aguardando…".into()
        } else if c.connected {
            "Desconectar".into()
        } else {
            "Conectar".into()
        };
    }

    // ---------- extensões por pasta ----------

    /// Desliga as que mudaram desde que foram ligadas (e avisa); devolve a lista atual da pasta.
    /// Recebe a lista já lida da pasta (uma leitura por clique, não duas).
    pub(super) fn extensoes_conferir(&mut self, exts: Vec<crate::extensoes::Ext>) -> Vec<crate::extensoes::Ext> {
        let (novas, mudou) = crate::extensoes::verificar(&crate::extensoes::pasta(), &self.cfg.extensoes_ligadas, &exts);
        if novas != self.cfg.extensoes_ligadas {
            self.apply_setting("extensoes_ligadas", serde_json::json!(novas));
        }
        for n in mudou {
            self.show_notice(ui::G_INFO, format!("{n} foi desligada"), "O arquivo mudou: confira e ligue de novo em Configurações".into(), self.tab);
        }
        exts
    }

    /// Refaz a lista que o painel e o lançador mostram.
    pub(super) fn extensoes_atualizar(&mut self, exts: Vec<crate::extensoes::Ext>) {
        let exts = self.extensoes_conferir(exts);
        self.set_view.extensoes = crate::extensoes::infos(&exts, &self.cfg.extensoes_ligadas);
        self.learn.extensoes = self.set_view.extensoes.clone();
    }

    fn extensao_alternar(&mut self, i: usize) {
        let Some(info) = self.set_view.extensoes.get(i).cloned() else { return };
        let exts = crate::extensoes::listar();
        if let Some(e) = exts.iter().find(|e| e.id == info.id) {
            let novas = crate::extensoes::alternar(&self.cfg.extensoes_ligadas, e, !info.ligada);
            self.apply_setting("extensoes_ligadas", serde_json::json!(novas));
        }
        self.extensoes_atualizar(exts);
        self.paint();
    }

    /// Troca uma chave: aplica já e agenda salvar no arquivo.
    pub(super) fn apply_setting(&mut self, key: &'static str, val: serde_json::Value) {
        let Some(new) = settings::set(&self.cfg, key, val) else { return };
        if !self.pending_save.contains(&key) {
            self.pending_save.push(key);
        }
        self.apply_config(new);
        unsafe { SetTimer(self.hwnd, T_SAVE, 600, None) };
    }

    /// Tema de fábrica, "copiar" ou código colado: aplica na hora e agenda salvar.
    pub(super) fn tema(&mut self, arg: &str) {
        if arg == "copiar" {
            set_clipboard(&tema::codigo(&self.cfg));
            return self.show_notice(ui::G_COPY, "Tema copiado".into(), "Cole em outra Ilhota: tema <código>".into(), self.tab);
        }
        let pares = tema::resolver(arg);
        let erro = pares.as_ref().err().cloned().unwrap_or_else(|| "Valor não aceito".into());
        let novo = pares.as_ref().ok().and_then(|p| p.iter().try_fold(self.cfg.clone(), |c, (k, v)| settings::set(&c, k, v.clone())));
        let (Ok(pares), Some(novo)) = (pares, novo) else {
            return self.show_notice(ui::G_INFO, "Tema recusado".into(), erro, self.tab);
        };
        for (k, _) in pares {
            if !self.pending_save.contains(&k) {
                self.pending_save.push(k);
            }
        }
        self.apply_config(novo);
        unsafe { SetTimer(self.hwnd, T_SAVE, 600, None) };
        self.show_notice(ui::G_CHECK, "Tema aplicado".into(), tema::atual(&self.cfg).into(), self.tab);
    }

    pub(super) fn save_settings(&mut self) {
        if self.pending_save.is_empty() {
            return;
        }
        let keys = std::mem::take(&mut self.pending_save);
        if let Err(e) = settings::save(&self.cfg, &keys) {
            eprintln!("salvar config: {e}");
        }
    }

    pub(super) fn settings_click(&mut self, a: Action, rect: render::Rect, x: f32) {
        match a {
            Action::SettingsClose => self.close_settings(),
            Action::SettingsCat(c) => {
                self.end_edit(true);
                self.set_view.search.clear();
                self.set_view.defaults_armed = false;
                self.set_view.cat = c as usize;
                self.set_view.scroll = 0.0;
                if c as usize == settings::EXT_CAT {
                    self.extensoes_atualizar(crate::extensoes::listar());
                }
                self.paint();
            }
            Action::SettingsItem(i) => {
                let it = &settings::ITEMS[i as usize];
                match it.kind {
                    settings::Kind::Toggle => {
                        let cur = settings::get(&self.cfg, it.key).as_bool().unwrap_or(false);
                        self.apply_setting(it.key, serde_json::Value::from(!cur));
                    }
                    settings::Kind::Button(settings::Btn::OpenFile) => {
                        self.save_settings();
                        open(&config::path());
                    }
                    settings::Kind::Button(settings::Btn::Defaults) if !self.set_view.defaults_armed => {
                        self.set_view.defaults_armed = true;
                        self.paint();
                    }
                    settings::Kind::Button(settings::Btn::Defaults) => {
                        self.set_view.defaults_armed = false;
                        let p = config::path();
                        let backup = std::fs::copy(&p, p.with_extension("toml.bak")).is_ok();
                        if let Err(e) = settings::write_atomic(&p, config::DEFAULT_FILE) {
                            return self.show_notice(ui::G_ERROR, "Não deu para restaurar".into(), e, self.tab);
                        }
                        self.pending_save.clear();
                        self.reload_config();
                        let sub = if backup { "A anterior ficou em config.toml.bak" } else { "Tudo voltou ao original" };
                        self.show_notice(ui::G_CHECK, "Configuração restaurada".into(), sub.into(), self.tab);
                    }
                    settings::Kind::Button(settings::Btn::Tema) => self.tema(tema::proximo(&self.cfg)),
                    settings::Kind::Button(settings::Btn::Spotify) => {
                        if self.spot.connected {
                            self.spotify.send(spotify::Cmd::Disconnect);
                        } else if self.cfg.spotify_client_id.trim().is_empty() {
                            self.show_notice(ui::G_INFO, "Spotify".into(), "Cole o Client ID do seu app do Spotify no campo acima".into(), self.tab);
                        } else {
                            self.save_settings();
                            self.spotify.send(spotify::Cmd::SetClient(self.cfg.spotify_client_id.clone()));
                            self.spotify.send(spotify::Cmd::Connect);
                            self.show_notice(ui::G_INFO, "Spotify".into(), "Termine o login no navegador".into(), self.tab);
                        }
                    }
                    settings::Kind::Button(settings::Btn::FpsPermission) => {
                        fps::request_permission();
                        self.show_notice(ui::G_INFO, "Permissão de FPS".into(), "Aceite no Windows e depois saia e entre na conta".into(), self.tab);
                    }
                    #[cfg(windows)]
                    settings::Kind::Button(settings::Btn::RemotoParear) => {
                        if !crate::remoto::anfitriao::ilha::parear() {
                            self.show_notice(ui::G_INFO, "Acesso remoto".into(), "Ainda não está ligado".into(), self.tab);
                        }
                    }
                    #[cfg(windows)]
                    settings::Kind::Button(settings::Btn::RemotoAparelhos) => crate::remoto::anfitriao::ilha::pedir_menu(self.hwnd.0 as isize),
                    settings::Kind::Button(settings::Btn::Calendar) => {
                        if self.cal_state.connected {
                            self.cal.send(gcal::Cmd::Disconnect);
                        } else if self.cal_state.configured {
                            self.save_settings();
                            self.cal.send(gcal::Cmd::Connect);
                        }
                    }
                    _ => {}
                }
            }
            Action::SettingsChoice(i, j) => {
                let it = &settings::ITEMS[i as usize];
                if let settings::Kind::Choice(opts) = it.kind {
                    if let Some((v, _)) = opts.get(j as usize) {
                        self.apply_setting(it.key, serde_json::Value::from(*v));
                    }
                }
            }
            Action::SettingsPreset(i, j) => {
                let key = settings::ITEMS[i as usize].key;
                if let Some(p) = settings::PRESETS.get(j as usize) {
                    self.apply_setting(key, serde_json::Value::from(*p));
                }
            }
            Action::SettingsSlider(i) => self.slider_to(i, rect, x),
            Action::SettingsText(i) => self.begin_edit(i as usize),
            Action::SettingsExt(i) => self.extensao_alternar(i as usize),
            _ => {}
        }
    }

    pub(super) fn slider_to(&mut self, i: u16, rect: render::Rect, x: f32) {
        let it = &settings::ITEMS[i as usize];
        if let settings::Kind::Slider { min, max, step } = it.kind {
            let inner = rect.inflate(-4.0 * self.r.scale);
            let frac = ((x - inner.x) / inner.w.max(1.0)).clamp(0.0, 1.0);
            let v = settings::slider_value(it.key, min + frac * (max - min), min, max, step);
            if settings::get(&self.cfg, it.key) != v {
                self.apply_setting(it.key, v);
            }
        }
    }

    // ---- campo de texto: precisa do teclado, então a ilha vira janela ativa ----

    fn begin_edit(&mut self, idx: usize) {
        if self.set_view.editing.as_ref().is_some_and(|(i, _, _)| *i == idx) {
            return;
        }
        self.end_edit(true);
        let text = if idx == settings::SEARCH { self.set_view.search.clone() } else { settings::display(&settings::get(&self.cfg, settings::ITEMS[idx].key)) };
        let caret = text.chars().count();
        self.set_view.editing = Some((idx, text, caret));
        self.begin_keyboard();
        self.paint();
    }

    pub(super) fn end_edit(&mut self, commit: bool) {
        let Some((idx, text, _)) = self.set_view.editing.take() else { return };
        self.end_keyboard();
        if idx == settings::SEARCH {
            // Enter guarda a busca; Esc limpa
            self.set_view.search = if commit { text } else { String::new() };
            self.set_view.scroll = 0.0;
        } else if commit {
            let it = &settings::ITEMS[idx];
            match settings::text_value(it, &text).filter(|v| settings::set(&self.cfg, it.key, v.clone()).is_some()) {
                Some(v) if settings::get(&self.cfg, it.key) != v => {
                    self.apply_setting(it.key, v);
                    self.save_settings();
                }
                Some(_) => {}
                None => self.show_notice(ui::G_WARN, "Valor inválido".into(), format!("{} continua como estava", it.label), self.tab),
            }
        }
        self.paint();
    }

    pub(super) fn key_char(&mut self, ch: u32) {
        if let Some((text, caret)) = self.note_edit.as_mut() {
            match ch {
                0x1B => {
                    self.note_edit = None;
                    self.end_keyboard();
                }
                0x0D => {
                    let t = std::mem::take(text);
                    *caret = 0;
                    if self.notes.add(&t) {
                        self.notes.save();
                    } else if !t.trim().is_empty() {
                        self.show_notice(ui::G_WARN, "Lista de notas cheia".into(), "Marque alguma como feita para abrir espaço".into(), Tab::Notes);
                    }
                }
                0x16 => {
                    if let Some(p) = clipboard_text() {
                        for c in p.chars().filter(|c| !c.is_control()) {
                            edit_char(text, caret, c as u32);
                        }
                    }
                }
                _ => edit_char(text, caret, ch),
            }
            self.paint();
            return;
        }
        if let Some(r) = self.phone_reply.as_mut() {
            match ch {
                0x1B => {
                    self.phone_reply = None;
                    self.end_keyboard();
                }
                0x0D => self.phone_send(),
                _ => edit_char(&mut r.3, &mut r.4, ch),
            }
            self.paint();
            return;
        }
        if self.launcher.is_some() {
            self.launcher_char(ch);
            return;
        }
        if let Some(c) = self.compose.as_mut().filter(|c| c.editing) {
            match ch {
                0x0D => self.compose_submit(),
                0x1B => {
                    c.editing = false;
                    self.end_keyboard();
                }
                _ => edit_char(&mut c.title, &mut c.caret, ch),
            }
            self.paint();
            return;
        }
        let Some((_, text, caret)) = self.set_view.editing.as_mut() else { return };
        match ch {
            0x08 => {
                // backspace
                if *caret > 0 {
                    let mut v: Vec<char> = text.chars().collect();
                    v.remove(*caret - 1);
                    *text = v.into_iter().collect();
                    *caret -= 1;
                }
            }
            0x16 => {
                // Ctrl+V
                if let Some(p) = clipboard_text() {
                    // mesmo limite da digitação (300 caracteres)
                    let room = 300usize.saturating_sub(text.chars().count());
                    let p: String = p.chars().filter(|c| !c.is_control()).take(room).collect();
                    let mut v: Vec<char> = text.chars().collect();
                    let n = p.chars().count();
                    for (k, c) in p.chars().enumerate() {
                        v.insert(*caret + k, c);
                    }
                    *text = v.into_iter().collect();
                    *caret += n;
                }
            }
            0x0D => {
                self.end_edit(true);
                return;
            }
            0x1B => {
                self.end_edit(false);
                return;
            }
            c if c >= 0x20 => {
                if let Some(c) = char::from_u32(c) {
                    let mut v: Vec<char> = text.chars().collect();
                    if v.len() < 300 {
                        v.insert(*caret, c);
                        *text = v.into_iter().collect();
                        *caret += 1;
                    }
                }
            }
            _ => return,
        }
        if self.set_view.editing.as_ref().is_some_and(|(i, _, _)| *i == settings::SEARCH) {
            self.set_view.scroll = 0.0;
        }
        self.paint();
    }

    pub(super) fn key_down(&mut self, vk: u16) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_END, VK_HOME, VK_LEFT, VK_RIGHT};
        if self.launcher.is_some() {
            return self.launcher_key(vk);
        }
        if let Some((text, caret)) = self.note_edit.as_mut() {
            let n = text.chars().count();
            match vk {
                v if v == VK_LEFT.0 => *caret = caret.saturating_sub(1),
                v if v == VK_RIGHT.0 => *caret = (*caret + 1).min(n),
                v if v == VK_HOME.0 => *caret = 0,
                v if v == VK_END.0 => *caret = n,
                v if v == VK_DELETE.0 && *caret < n => {
                    let mut v: Vec<char> = text.chars().collect();
                    v.remove(*caret);
                    *text = v.into_iter().collect();
                }
                _ => return false,
            }
            self.paint();
            return true;
        }
        if let Some(r) = self.phone_reply.as_mut() {
            let n = r.3.chars().count();
            match vk {
                v if v == VK_LEFT.0 => r.4 = r.4.saturating_sub(1),
                v if v == VK_RIGHT.0 => r.4 = (r.4 + 1).min(n),
                v if v == VK_HOME.0 => r.4 = 0,
                v if v == VK_END.0 => r.4 = n,
                v if v == VK_DELETE.0 && r.4 < n => {
                    let mut v: Vec<char> = r.3.chars().collect();
                    v.remove(r.4);
                    r.3 = v.into_iter().collect();
                }
                _ => return false,
            }
            self.paint();
            return true;
        }
        let target = match self.compose.as_mut().filter(|c| c.editing) {
            Some(c) => Some((&mut c.title, &mut c.caret)),
            None => self.set_view.editing.as_mut().map(|(_, t, c)| (t, c)),
        };
        let Some((text, caret)) = target else { return false };
        let n = text.chars().count();
        match vk {
            v if v == VK_LEFT.0 => *caret = caret.saturating_sub(1),
            v if v == VK_RIGHT.0 => *caret = (*caret + 1).min(n),
            v if v == VK_HOME.0 => *caret = 0,
            v if v == VK_END.0 => *caret = n,
            v if v == VK_DELETE.0 => {
                if *caret < n {
                    let mut c: Vec<char> = text.chars().collect();
                    c.remove(*caret);
                    *text = c.into_iter().collect();
                }
            }
            _ => return false,
        }
        self.paint();
        true
    }

    pub(super) fn reload_config(&mut self) {
        // mudanças do painel ainda não salvas vão primeiro para o arquivo; senão o
        // recarregamento desfaria o que acabou de ser ligado
        self.save_settings();
        let (cfg, err) = config::load();
        if let Some(e) = err {
            // erro de sintaxe: mantém a config em memória, senão o padrão trocaria autostart, dock e tokens
            eprintln!("config: {e}");
            self.show_notice(ui::G_WARN, "config.toml com erro".into(), e, self.tab);
            return;
        }
        // a pasta também tem outros arquivos (log, token): nada mudou, nada faz
        if serde_json::to_value(&cfg).ok() == serde_json::to_value(&self.cfg).ok() {
            return;
        }
        self.apply_config(cfg);
    }

    fn apply_config(&mut self, cfg: Config) {
        dock_win::configure(self.hwnd, &cfg);
        self.push_agenda();
        if let Some(m) = self.now.as_ref() {
            dock_win::set_media(&m.app, &m.title, m.art.clone(), m.art_id, m.playing);
        }
        if cfg.spotify_client_id != self.cfg.spotify_client_id {
            self.spotify.send(spotify::Cmd::SetClient(cfg.spotify_client_id.clone()));
        }
        if cfg.github_repos != self.cfg.github_repos || cfg.github_token != self.cfg.github_token || cfg.github_status != self.cfg.github_status {
            self.github.send(github::Cmd::Config { repos: github::parse_repos(&cfg.github_repos), token: cfg.github_token.clone(), on: cfg.github_status });
        }
        if cfg.timer_minutes != self.cfg.timer_minutes {
            self.timer_min = cfg.timer_minutes.max(1);
        }
        shelf::ENABLED.store(cfg.shelf, std::sync::atomic::Ordering::Relaxed);
        games::ENABLED.store(cfg.game_downloads, std::sync::atomic::Ordering::Relaxed);
        self.frames.set_fps(cfg.fps);
        if cfg.osd_brightness && !self.cfg.osd_brightness {
            audio::watch_brightness(self.hwnd);
        }
        if cfg.face && !self.cfg.face {
            unsafe { SetTimer(self.hwnd, T_FACE, 50, None) };
        }
        self.theme = Theme::from(&cfg);
        self.r.set_font(&cfg.font_family);
        if cfg.weather_city != self.cfg.weather_city {
            self.weather.set_place(&cfg.weather_city);
            if cfg.weather_city.trim().is_empty() {
                self.weather_now = None;
            }
        }
        if discord_keys(&cfg) != discord_keys(&self.cfg) {
            let (id, secret) = discord_keys(&cfg);
            self.discord.send(discord::Cmd::Config(id, secret));
        }
        if home_settings(&cfg) != home_settings(&self.cfg) {
            self.home.set(home_settings(&cfg));
        }
        if cfg.quotes != self.cfg.quotes || cfg.quote_alerts != self.cfg.quote_alerts {
            self.quotes.set(&cfg.quotes, &cfg.quote_alerts);
        }
        if cfg.football_team != self.cfg.football_team || cfg.football_leagues != self.cfg.football_leagues {
            self.football.set(&cfg.football_team, &cfg.football_leagues);
            if cfg.football_team.trim().is_empty() {
                self.football_now = None;
            }
        }
        if cfg.google_client_id != self.cfg.google_client_id || cfg.google_client_secret != self.cfg.google_client_secret {
            self.cal.send(gcal::Cmd::Configure(cfg.google_client_id.clone(), cfg.google_client_secret.clone()));
        }
        let phone_toggled = cfg.phone != self.cfg.phone;
        let obs_changed = cfg.obs != self.cfg.obs || cfg.obs_password != self.cfg.obs_password;
        let lyrics_turned_on = cfg.lyrics && !self.cfg.lyrics;
        if !cfg.lyrics {
            self.lyrics_now = None;
            self.lyr.clear();
        }
        if self.tab != Tab::Settings && !ui::visible_tabs(&cfg, !self.act_list.is_empty()).iter().any(|(t, _)| *t == self.tab) {
            self.tab = Tab::Media;
        }
        self.cfg = cfg;
        self.update_app_accent();
        self.update_call();
        if lyrics_turned_on {
            self.request_lyrics();
        }
        self.update_lyrics_mix();
        let hotkey_changed = self.hotkey_text != hotkeys_key(&self.cfg);
        if self.autostart != self.cfg.start_with_windows {
            self.autostart = self.cfg.start_with_windows;
            install::set_autostart(self.autostart);
        }
        self.layout();
        explorer::set_defaults(self.cfg.own_explorer, self.theme.accent);
        crate::paginas::janela::mudar_tema(crate::paginas::cores::Pal::do_config(&self.cfg));
        #[cfg(windows)]
        {
            explorer::seletor::ON.store(self.cfg.own_file_dialog, Ordering::Relaxed);
            crate::remoto::anfitriao::ilha::aplicar(self.hwnd.0 as isize, self.cfg.remote_host);
        }
        self.update_hook();
        if hotkey_changed {
            self.hotkey_text = hotkeys_key(&self.cfg);
            self.update_hotkey();
        }
        if phone_toggled {
            self.update_phone();
        }
        if obs_changed {
            self.update_obs();
        }
        if let Some(u) = &self.updater {
            u.auto.store(self.cfg.auto_update, std::sync::atomic::Ordering::Relaxed);
        }
        self.check_fullscreen();
        self.paint();
    }

    /// Registra os atalhos globais: explorador (Alt+X) e lançador (Alt+Espaço).
    pub(super) fn update_hotkey(&mut self) {
        unsafe {
            let _ = UnregisterHotKey(self.hwnd, HOTKEY_EXPLORER);
            let _ = UnregisterHotKey(self.hwnd, HOTKEY_LAUNCHER);
            for id in [HOTKEY_OCR, HOTKEY_COLOR, HOTKEY_AUDIO] {
                let _ = UnregisterHotKey(self.hwnd, id);
            }
        }
        // OCR, conta-gotas e saída de som (vazio = sem atalho)
        for (id, key, what) in [(HOTKEY_OCR, self.cfg.ocr_hotkey.clone(), "texto da tela"), (HOTKEY_COLOR, self.cfg.color_hotkey.clone(), "conta-gotas"), (HOTKEY_AUDIO, self.cfg.audio_out_hotkey.clone(), "saída de som")] {
            if key.trim().is_empty() {
                continue;
            }
            let Some((mods, vk)) = parse_hotkey(key.trim()) else {
                log(&format!("atalho {key} ({what}) não entendido"));
                self.show_notice(ui::G_WARN, format!("Atalho {key} não entendido"), format!("Use algo como Alt+X · {what}"), self.tab);
                continue;
            };
            if unsafe { RegisterHotKey(self.hwnd, id, mods | MOD_NOREPEAT, vk as u32).is_err() } {
                log(&format!("atalho {key} ({what}) já está em uso"));
                self.show_notice(ui::G_WARN, format!("Atalho {key} já está em uso"), format!("Escolha outro em Configurações → Avançado · {what}"), self.tab);
            }
        }
        // Alt+Espaço é o padrão, mas o PowerToys Run também usa: tenta os vizinhos
        let wanted = self.cfg.launcher_hotkey.trim().to_string();
        let mut tries = vec![wanted.clone()];
        if wanted.eq_ignore_ascii_case("Alt+Space") {
            tries.extend(["Win+Alt+Space".to_string(), "Ctrl+Alt+Space".to_string()]);
        }
        let mut got = None;
        for k in tries.iter().filter(|k| !k.is_empty()) {
            if let Some((mods, vk)) = parse_hotkey(k) {
                if unsafe { RegisterHotKey(self.hwnd, HOTKEY_LAUNCHER, mods | MOD_NOREPEAT, vk as u32).is_ok() } {
                    got = Some(k.clone());
                    break;
                }
            }
        }
        // Super sozinho também abre, se o menu do Plasma não estiver com ele
        #[cfg(target_os = "linux")]
        linux::atalhos::registrar(HOTKEY_LAUNCHER, "Lançador (Super)", 0, 0x5B);
        self.launcher_key_text = got.clone().unwrap_or_default();
        match got {
            Some(k) if k != wanted => {
                log(&format!("lançador: {wanted} já está em uso; usando {k}"));
                self.show_notice(ui::G_INFO, format!("Lançador: {}", key_label(&k)), format!("{} já é de outro programa", key_label(&wanted)), self.tab);
            }
            Some(k) => log(&format!("lançador: atalho {k}")),
            None if !wanted.is_empty() && parse_hotkey(&wanted).is_none() => {
                log(&format!("lançador: atalho {wanted} não entendido"));
                self.show_notice(ui::G_WARN, format!("Atalho {wanted} não entendido"), "Use algo como Alt+Space".into(), self.tab);
            }
            None if !wanted.is_empty() => {
                log(&format!("lançador: atalho {wanted} já está em uso"));
                self.show_notice(ui::G_WARN, format!("Atalho {} já está em uso", key_label(&wanted)), "Escolha outro em Configurações → Avançado".into(), self.tab);
            }
            None => {}
        }
        let Some((mods, vk)) = parse_hotkey(&self.cfg.explorer_hotkey) else {
            if !self.cfg.explorer_hotkey.trim().is_empty() {
                let k = self.cfg.explorer_hotkey.clone();
                self.show_notice(ui::G_WARN, format!("Atalho {k} não entendido"), "Use algo como Alt+X".into(), self.tab);
            }
            return;
        };
        let ok = unsafe { RegisterHotKey(self.hwnd, HOTKEY_EXPLORER, mods | MOD_NOREPEAT, vk as u32).is_ok() };
        if !ok {
            let k = self.cfg.explorer_hotkey.clone();
            self.show_notice(ui::G_WARN, format!("Atalho {k} já está em uso"), "Escolha outro em Configurações → Avançado".into(), self.tab);
        }
    }

    /// Liga/desliga a captura das teclas de volume conforme a config.
    pub(super) fn update_hook(&mut self) {
        let vol = self.cfg.replace_volume_keys && self.audio.is_some();
        let keys = self.cfg.dock && self.cfg.dock_hotkeys;
        #[cfg(target_os = "linux")]
        crate::linux::ilha::teclas(vol, keys, self.cfg.own_explorer);
        HOOK_ON.store(vol, Ordering::Relaxed);
        HOOK_DOCK.store(keys, Ordering::Relaxed);
        HOOK_EXPLORER.store(self.cfg.own_explorer, Ordering::Relaxed);
        #[cfg(windows)]
        let want = vol || keys || self.cfg.own_explorer;
        #[cfg(windows)]
        unsafe {
            if want && self.kb_hook.is_invalid() {
                let hinst = GetModuleHandleW(None).unwrap_or_default();
                self.kb_hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kb_hook), hinst, 0).unwrap_or_default();
            } else if !want && !self.kb_hook.is_invalid() {
                let _ = UnhookWindowsHookEx(self.kb_hook);
                self.kb_hook = HHOOK::default();
            }
        }
    }
}

/// "Alt+X", "Ctrl+Shift+E", "Win+F1" → (modificadores, tecla virtual).
/// "Win+Alt+Space" → "Win+Alt+Espaço" (para mostrar).
fn key_label(k: &str) -> String {
    k.split('+').map(|p| if p.trim().eq_ignore_ascii_case("space") { "Espaço" } else { p.trim() }).collect::<Vec<_>>().join("+")
}
