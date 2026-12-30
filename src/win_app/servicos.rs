//! Serviços de fora: API local, bateria dos aparelhos, celular (KDE Connect), atualização, Discord, GitHub, câmera e microfone.

use super::*;

impl App {
    // ---------- API local ----------

    pub(super) fn api_notices(&mut self) {
        let Some(q) = &self.api_q else { return };
        let items: Vec<api::Notice> = q.lock().unwrap().drain(..).collect();
        let (acts, notices): (Vec<api::Notice>, Vec<api::Notice>) = items.into_iter().partition(|n| n.claude.is_some());
        if !acts.is_empty() {
            for a in acts.into_iter().filter_map(|n| n.claude) {
                self.claude_event(a);
            }
            self.update_claude();
        }
        // um aviso por vez na tela: os outros do lote ficam no log
        let mut notices = notices;
        let ultimo = notices.pop();
        for n in &notices {
            log(&format!("api: aviso substituído na tela: {}", n.title));
        }
        if let Some(n) = ultimo {
            let from_claude = claude::is_claude(&n.icon);
            if from_claude {
                log(&format!("claude: {} | {}", n.title, n.body));
            }
            if from_claude {
                if !self.cfg.claude_notices {
                    return;
                }
                // "terminou" com o Claude na frente: você já está vendo
                if n.icon == claude::ICON_DONE && !self.cfg.claude_when_focused && claude_in_front() {
                    return;
                }
            }
            let tab = self.tab;
            let wait = n.icon == claude::ICON_WAIT;
            self.show_notice(ui::glyph_for(&n.icon), n.title, n.body, tab);
            self.claude_notice = from_claude;
            if wait {
                // pedido de atenção fica mais tempo
                unsafe { SetTimer(self.hwnd, T_OSD, (self.cfg.notice_ms * 3).max(8000), None) };
            }
        }
    }

    // ---------- bateria ----------

    pub(super) fn battery_changed(&mut self) {
        let list = self.batteries.list.lock().unwrap().clone();
        self.bat_connect.retain(|(_, t)| t.elapsed().as_secs() < 40);
        for d in &list {
            let prev = self.bat_list.iter().find(|p| p.name == d.name);
            // pendência sem nome (vazia) não casa com qualquer aparelho
            if let Some(pos) = self.bat_connect.iter().position(|(n, _)| !n.trim().is_empty() && (n.eq_ignore_ascii_case(&d.name) || n.contains(&d.name) || d.name.contains(n.as_str()))) {
                self.bat_connect.remove(pos);
                if self.cfg.notice_bluetooth {
                    self.show_notice(ui::G_BT, d.name.clone(), format!("Conectado · {}% de bateria", d.pct), Tab::Controls);
                }
            } else if self.cfg.battery_notices && d.pct <= 15 && prev.map_or(true, |p| p.pct > 15) {
                self.show_notice(ui::G_BATTERY, "Bateria fraca".into(), format!("{} · {}%", d.name, d.pct), Tab::Controls);
            }
        }
        if list != self.bat_list {
            log(&format!("bateria: {}", list.iter().map(|d| format!("{} {}%", d.name, d.pct)).collect::<Vec<_>>().join(", ")));
        }
        self.bat_list = list;
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- celular (KDE Connect) ----------

    /// Liga ou desliga o serviço conforme a config.
    pub(super) fn update_phone(&mut self) {
        if !self.cfg.phone {
            if self.phone.take().is_some() {
                log("celular: desligado");
                explorer::set_phone(None);
            }
            self.phone_devs.clear();
            self.phone_reply = None;
            return;
        }
        if self.phone.is_some() {
            return;
        }
        let hwnd = self.hwnd.0 as isize;
        let dir = config::dir();
        let d2 = dir.clone();
        let store = phone::Storage {
            load: Box::new(move |k| std::fs::read_to_string(dir.join(k)).ok()),
            save: Box::new(move |k, v| {
                let _ = std::fs::create_dir_all(&d2);
                let _ = std::fs::write(d2.join(k), v);
            }),
            load_secret: Box::new(|k| gcal::load_secret(k)),
            save_secret: Box::new(|k, v| gcal::save_secret(k, v)),
        };
        let name = platform::nome_do_pc();
        let notify = Box::new(move || unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_PHONE, WPARAM(0), LPARAM(0));
        });
        match phone::start(&name, store, notify) {
            Ok(p) => {
                self.phone_name = p.state.lock().unwrap().my_name.clone();
                log(&format!("celular: ligado como \"{}\"", self.phone_name));
                explorer::set_phone(Some(p.handle()));
                self.phone = Some(p);
                self.phone_changed();
            }
            Err(e) => {
                log(&format!("celular: não ligou: {e}"));
                self.show_notice(ui::G_WARN, "Celular não ligou".into(), e, self.tab);
            }
        }
    }

    /// Liga, troca de senha ou desliga a conexão com o OBS conforme a config.
    pub(super) fn update_obs(&mut self) {
        self.obs = None; // o Drop encerra a thread e limpa o estado
        if self.cfg.obs {
            self.obs = Some(obs::Handle::start(self.hwnd.0 as isize, &self.cfg.obs_password));
            log("obs: ligado (procurando ws://127.0.0.1:4455)");
        }
        self.obs_changed();
    }

    /// Mudou o vivo/gravando (ou o modo discreto): selo, relógio e lançador seguem o `obs::seguro()`.
    pub(super) fn obs_changed(&mut self) {
        if obs::faixa().is_some() {
            unsafe { SetTimer(self.hwnd, T_OBS, 1000, None) };
        }
        log(&format!("obs: {} (modo seguro {})", obs::faixa().unwrap_or_else(|| "parado".into()), if obs::seguro() { "ligado" } else { "desligado" }));
        if let Some(l) = self.launcher.as_mut() {
            // a prévia é lida de novo: no modo seguro, sem o conteúdo do arquivo
            l.painel.detalhe = Default::default();
            self.leitor.cancelar();
            self.r.remove_prefix("lnch:p:");
            self.launcher_search(); // o histórico do copiar entra ou sai da lista
        }
        if !self.animating() {
            self.paint();
        }
    }

    /// O aparelho mostrado na aba (o que pede atenção, senão o conectado).
    pub(super) fn phone_current(&self) -> Option<&phone::Device> {
        let d = &self.phone_devs;
        d.iter().find(|d| d.connected && (d.pairing.is_some() || d.ringing.is_some())).or_else(|| d.iter().find(|d| d.connected)).or_else(|| d.first())
    }

    pub(super) fn update_changed(&mut self) {
        let Some(u) = &self.updater else { return };
        let evs: Vec<update::Event> = u.events.lock().unwrap().drain(..).collect();
        for e in evs {
            match e {
                update::Event::Ready(v, path, notes) => {
                    let sub = if notes.is_empty() { "Clique para atualizar".to_string() } else { format!("{notes} · clique para atualizar") };
                    self.show_notice(ui::G_SYNC, format!("Ilhota {v} disponível"), sub, Tab::Media);
                    self.update_notice = Some(path);
                    // fica mais tempo que um aviso comum
                    unsafe {
                        SetTimer(self.hwnd, T_OSD, 12_000, None);
                    }
                }
                update::Event::UpToDate => self.show_notice(ui::G_SYNC, "Ilhota está atualizada".into(), format!("versão {}", update::CURRENT), Tab::Media),
                update::Event::Failed(e) => self.show_notice(ui::G_SYNC, "Não deu para procurar atualização".into(), e, Tab::Media),
            }
        }
    }

    pub(super) fn discord_changed(&mut self) {
        let st = self.discord.snapshot();
        let was = std::mem::replace(&mut self.discord_st, st);
        // mutaram você pelo Discord (atalho, outro app): aviso rápido se a aba não está aberta
        let now = &self.discord_st;
        if self.cfg.discord && now.in_call() && was.in_call() && (now.mute != was.mute || now.deaf != was.deaf) && !(self.open.value > 0.5 && self.tab == Tab::Discord) {
            let (title, glyph) = match (now.deaf, now.mute) {
                (true, _) => ("Ensurdecido no Discord", ui::G_DEAF),
                (false, true) => ("Mutado no Discord", ui::G_MIC_OFF),
                _ => ("Microfone ligado no Discord", ui::G_MIC),
            };
            let sub = if now.channel.is_empty() { "Chamada privada".to_string() } else { now.channel.clone() };
            self.show_notice(glyph, title.into(), sub, Tab::Discord);
            return;
        }
        // fala só aparece na aba Discord: sem ela aberta, repinta só quando muda o que a barra mostra
        if self.cfg.discord {
            let aba = self.open.value > 0.5 && self.tab == Tab::Discord;
            if aba || now.in_call() != was.in_call() || now.mute != was.mute || now.deaf != was.deaf || now.channel != was.channel {
                self.paint();
            }
        }
    }

    pub(super) fn phone_changed(&mut self) {
        let Some(p) = &self.phone else { return };
        let (devs, events) = {
            let mut st = p.state.lock().unwrap();
            (st.devices.clone(), std::mem::take(&mut st.events))
        };
        self.phone_devs = devs;
        for e in events {
            use phone::Event as E;
            let (glyph, title, sub, long) = match e {
                E::Notif { app, title, text, .. } => {
                    if !self.cfg.phone_notices {
                        continue;
                    }
                    let (title, text) = obs::aviso(&app, title, text);
                    let t = if title.is_empty() { app.clone() } else { title };
                    // "WhatsApp · Chego em 10 min": dá para saber de onde veio
                    let sub = match (app.is_empty() || app == t, text.is_empty()) {
                        (_, true) => app,
                        (true, false) => text,
                        (false, false) => format!("{app} · {text}"),
                    };
                    let long = sub.chars().count() > 40;
                    (ui::G_PHONE, t, sub, long)
                }
                E::Ringing { who } => (ui::G_CALL, if obs::seguro() { "Ligação no celular".into() } else { format!("{who} ligando") }, "Celular · aba Celular silencia".into(), true),
                E::Missed { who } => (ui::G_CALL, "Ligação perdida".into(), if obs::seguro() { String::new() } else { who }, false),
                E::PairRequest { device, code } => {
                    // com modo seguro (transmissão) nem o aparelho nem o código aparecem
                    if obs::seguro() {
                        (ui::G_PHONE, "Pedido de pareamento".into(), "Confirme na aba Celular".into(), true)
                    } else {
                        (ui::G_PHONE, format!("{device} quer parear"), format!("Código {code} · confirme na aba Celular"), true)
                    }
                }
                E::Paired { device } => (ui::G_CHECK, "Celular pareado".into(), device, false),
                E::Unpaired { device } => (ui::G_INFO, "Pareamento desfeito".into(), device, false),
                E::Ping { device } => (ui::G_PHONE, "Ping".into(), device, false),
                E::LowBattery { device, pct } => (ui::G_BATTERY, "Bateria fraca".into(), format!("{device} · {pct}%"), false),
            };
            log(&format!("celular: {title} | {}", sub.chars().take(60).collect::<String>()));
            self.show_notice(glyph, title, sub, Tab::Phone);
            if long {
                unsafe { SetTimer(self.hwnd, T_OSD, (self.cfg.notice_ms * 3).max(8000), None) };
            }
        }
        if !self.animating() {
            self.paint();
        }
    }

    pub(super) fn phone_send(&mut self) {
        let Some((dev, rid, _, text, _)) = self.phone_reply.take() else { return };
        self.end_keyboard();
        if !text.trim().is_empty() {
            if let Some(p) = &self.phone {
                p.send(phone::Cmd::Reply { device: dev, reply_id: rid, text: text.trim().to_string() });
            }
            self.show_notice(ui::G_CHECK, "Resposta enviada".into(), if obs::seguro() { String::new() } else { text.chars().take(60).collect() }, Tab::Phone);
        }
        self.paint();
    }

    // ---------- GitHub ----------

    pub(super) fn github_changed(&mut self) {
        let (running, done, err) = {
            let mut st = self.github.state.lock().unwrap();
            (st.running.clone(), std::mem::take(&mut st.done), st.error.clone())
        };
        for d in done {
            log(&format!("github: {} · {} → {}", d.repo, d.name, d.conclusion));
            let (glyph, title) = match d.conclusion.as_str() {
                "success" => (ui::G_CHECK, format!("{} passou", d.name)),
                "cancelled" => (ui::G_INFO, format!("{} cancelado", d.name)),
                "neutral" | "skipped" => (ui::G_INFO, format!("{} pulado", d.name)),
                _ => (ui::G_ERROR, format!("{} falhou", d.name)),
            };
            self.show_notice(glyph, title, d.repo.clone(), Tab::Media);
        }
        if let Some(e) = err {
            log(&e);
        }
        if running != self.gh_running {
            self.gh_running = running;
            self.update_claude();
        }
    }

    // ---------- câmera e microfone ----------

    /// Timer, foco ou cronômetro no relógio da dock.
    pub(super) fn push_dock_timer(&self) {
        if !self.cfg.dock {
            return;
        }
        let f = self.focus_view();
        let t = if f.active {
            let total = if f.brk { self.break_len() } else { self.cfg.focus_minutes.max(1) * 60 };
            Some((f.left, Some(total), if f.brk { "pausa" } else { "foco" }, f.running))
        } else if let Some(l) = self.timer_left() {
            Some((l, Some(self.timer_min.max(1) * 60), "timer", self.timer_end.is_some()))
        } else {
            self.sw_secs().map(|v| (v, None, "cronômetro", self.sw_start.is_some()))
        };
        dock_win::set_timer(t.map(|(left, total, what, running)| {
            let time = if left >= 3600 { format!("{}:{:02}:{:02}", left / 3600, left / 60 % 60, left % 60) } else { format!("{}:{:02}", left / 60, left % 60) };
            let label = if running { what.to_string() } else { format!("{what} · parado") };
            let frac = total.map(|t| 1.0 - left as f32 / t.max(1) as f32);
            (time, label, frac)
        }));
    }

    pub(super) fn privacy_changed(&mut self) {
        let now = self.privacy.state.lock().unwrap().clone();
        if self.cfg.notice_privacy {
            let new_cam: Vec<String> = now.cam.iter().filter(|a| !self.in_use.cam.contains(a)).cloned().collect();
            let new_mic: Vec<String> = now.mic.iter().filter(|a| !self.in_use.mic.contains(a)).cloned().collect();
            if !new_cam.is_empty() && !new_mic.is_empty() {
                self.show_notice(ui::G_CAM, "Câmera e microfone em uso".into(), format!("{} · {}", new_cam.join(", "), new_mic.join(", ")), Tab::Media);
            } else if !new_cam.is_empty() {
                self.show_notice(ui::G_CAM, "Câmera em uso".into(), new_cam.join(", "), Tab::Media);
            } else if !new_mic.is_empty() {
                self.show_notice(ui::G_MIC, "Microfone em uso".into(), new_mic.join(", "), Tab::Media);
            }
        }
        if now != self.in_use {
            log(&format!("privacidade: câmera {:?} · microfone {:?}", now.cam, now.mic));
        }
        self.in_use = now;
        self.push_dock();
        self.update_call();
        if !self.animating() {
            self.paint();
        }
    }
}

/// A janela da frente é o app do Claude.
fn claude_in_front() -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        foreground_exe(pid).as_deref() == Some("claude")
    }
}
