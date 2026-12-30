//! Lançador: busca, teclas, ações, área de transferência, perguntas ao Claude e respostas online (moeda e tradução).

use super::*;

impl App {
    // ---------- lançador ----------

    pub(super) fn toggle_launcher(&mut self) {
        if self.launcher.is_some() {
            self.close_launcher();
        } else {
            self.open_launcher();
        }
    }

    pub(super) fn open_launcher(&mut self) {
        if self.hidden || self.game.is_some() {
            return;
        }
        if self.settings_open() {
            self.end_edit(true);
        }
        if self.compose.take().is_some() {
            self.end_keyboard();
        }
        self.tour_encerrar();
        self.launcher = Some(launcher::State::default());
        // com a janela grande e sem o espaço do painel, o meio dela é o meio da ilha
        self.set_big = true;
        self.set_lat = false;
        self.layout();
        let m = Self::primary_rect();
        let lado = launcher_painel::lado_livre(self.win_x + self.r.width / 2, m.left, m.right, self.scale());
        if lado.is_some() {
            self.set_lat = true;
            self.layout();
        }
        let aprende = self.cfg.launcher_recent && self.cfg.launcher_learn;
        // os mais usados ficam no painel; sem espaço para ele, na lista
        self.learn.top = if aprende && lado.is_none() { 3 } else { 0 };
        self.learn.pins = launcher::pins_from(&self.cfg.launcher_pins);
        self.learn.recent = if self.cfg.launcher_recent { launcher_sys::recent_files(4) } else { Vec::new() };
        self.learn.layouts = layouts::names();
        self.learn.countdowns = self.countdowns();
        self.learn.conexoes = crate::conexoes::carregar();
        self.extensoes_atualizar(crate::extensoes::listar());
        if lado.is_some() {
            let mut painel = launcher_painel::Painel { lado, aprende, ..Default::default() };
            if aprende {
                let fora: Vec<String> = self.learn.pins.iter().map(|p| p.target.clone()).collect();
                painel.encher(&self.learn.usage, &fora, notes::now_unix());
            }
            self.icones_grandes(painel.usados.iter().chain(&painel.sugeridos).map(|i| i.target.clone()).collect());
            if let Some(l) = self.launcher.as_mut() {
                l.painel = painel;
            }
        }
        self.launcher_search();
        if self.set_mix.go(1.0) {
            self.start_anim();
        }
        self.animate_to(1.0);
        self.begin_keyboard();
        let hwnd = self.hwnd.0 as isize;
        self.indexer.refresh(move || unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_LAUNCH_INDEX, WPARAM(0), LPARAM(0));
        });
    }

    pub(super) fn close_launcher(&mut self) {
        if self.launcher.take().is_none() {
            return;
        }
        self.end_keyboard();
        self.leitor.cancelar();
        self.r.remove_prefix("lnch:");
        if self.tab == Tab::Settings {
            self.tab = Tab::Media;
        }
        if self.set_mix.go(0.0) {
            self.start_anim();
        }
        self.animate_to(0.0);
    }

    /// Refaz a lista de resultados (texto mudou ou o índice ficou pronto).
    pub(super) fn launcher_search(&mut self) {
        let query = self.launcher.as_ref().map(|l| l.query.clone()).unwrap_or_default();
        let extra = self.online_item(&query);
        let Some(l) = self.launcher.as_mut() else { return };
        l.armed = None; // lista nova: a confirmação de encerrar some
        let idx = self.indexer.index.lock().unwrap();
        let empty = launcher::Index::default();
        let index = idx.as_ref().map(|(i, _)| i).unwrap_or(&empty);
        let clips: &[String] = if self.cfg.launcher_clipboard && !obs::seguro() { &self.clips } else { &[] };
        // aprender desligado: os recentes ainda aparecem, mas sem o peso do uso
        let no_usage;
        let learn = if self.cfg.launcher_learn {
            &self.learn
        } else {
            no_usage = launcher::Learn { recent: self.learn.recent.clone(), ..Default::default() };
            &no_usage
        };
        l.results = launcher::search_with(&l.query, index, clips, learn);
        drop(idx);
        // conexões salvas entram depois de contas e comandos, antes de programas e arquivos
        let con = launcher::connection_items(&l.query, &self.learn.conexoes);
        if !con.is_empty() {
            let pos = l.results.iter().take_while(|i| matches!(i.kind, launcher::Kind::Answer | launcher::Kind::Command(_))).count();
            for (n, it) in con.into_iter().enumerate() {
                l.results.insert(pos + n, it);
            }
            l.results.truncate(launcher::MAX_RESULTS);
        }
        for it in launcher::extension_items(&l.query, &self.learn.extensoes).into_iter().rev() {
            l.results.insert(0, it);
        }
        l.results.truncate(launcher::MAX_RESULTS);
        if let Some(it) = extra {
            l.results.insert(0, it);
            l.results.truncate(launcher::MAX_RESULTS);
        }
        #[cfg(windows)]
        if let Some(it) = l.results.iter_mut().find(|i| i.kind == launcher::Kind::Command(launcher::Cmd::PausarPapel)) {
            if crate::papel::guarda::estado().geral.pausado {
                it.title = "Continuar papel".into();
            }
        }
        #[cfg(target_os = "linux")]
        if l.query.trim().is_empty() {
            l.results.truncate(launcher::MAX_RESULTS - 1);
            l.results.push(launcher::energia_item());
        }
        l.sel = l.sel.min(l.results.len().saturating_sub(1));
        // ícones dos programas e arquivos que vão aparecer
        let targets: Vec<String> = l.results.iter().filter(|i| matches!(i.kind, launcher::Kind::App | launcher::Kind::File | launcher::Kind::Folder)).map(|i| i.target.clone()).collect();
        let size = (24.0 * self.scale()).round() as i32;
        for t in targets {
            let key = ui::launcher_icon_key(&t);
            if !self.r.has_image(&key) {
                #[cfg(target_os = "linux")]
                launcher_sys::poe_icone(&mut self.r, &key, &t, size.max(16) as u32);
                #[cfg(windows)]
                match launcher_sys::icon(&t, size.max(16)) {
                    Some(bmp) => {
                        self.r.add_hbitmap(&key, bmp);
                    }
                    None => self.r.add_marker(&key),
                }
            }
        }
        self.previa_pedir();
        if !self.animating() {
            self.paint();
        }
    }

    /// Avisa a janela, de outra thread, que chegou algo da prévia.
    fn avisa_previa(&self) -> impl Fn() + Send + 'static {
        let hwnd = self.hwnd.0 as isize;
        move || unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_LAUNCH_PREVIA, WPARAM(0), LPARAM(0));
        }
    }

    /// Ícones grandes dos programas do painel (os que ainda não tem).
    fn icones_grandes(&mut self, mut targets: Vec<String>) {
        targets.retain(|t| !self.r.has_image(&launcher_painel::chave_icone(t)));
        if targets.is_empty() {
            return;
        }
        let px = (launcher_painel::ICONE * self.scale()).round() as i32;
        #[cfg(windows)]
        self.leitor.icones(targets, px, self.avisa_previa());
        #[cfg(target_os = "linux")]
        for t in targets {
            launcher_sys::poe_icone(&mut self.r, &launcher_painel::chave_icone(&t), &t, px as u32);
        }
    }

    /// Item selecionado mudou: busca o que a prévia dele precisa (sem travar a janela).
    fn previa_pedir(&mut self) {
        use launcher::Kind;
        let Some(l) = self.launcher.as_ref().filter(|l| l.modo() == launcher_painel::Modo::Previa) else { return };
        let Some(it) = l.results.get(l.sel).filter(|it| it.target != l.painel.detalhe.target).cloned() else { return };
        let mut detalhe = launcher_painel::Detalhe { target: it.target.clone(), ..Default::default() };
        match it.kind {
            Kind::App => {
                if self.cfg.launcher_learn {
                    detalhe = launcher_painel::detalhe_app(&it.target, &self.learn.usage, notes::now_unix());
                }
                self.icones_grandes(vec![it.target]);
            }
            Kind::File | Kind::Folder => {
                let px = (258.0 * self.scale()).round() as i32; // largura da caixa da prévia
                self.leitor.arquivo(it.target, px, obs::seguro(), self.avisa_previa());
            }
            _ => {}
        }
        if let Some(l) = self.launcher.as_mut() {
            l.painel.detalhe = detalhe;
        }
    }

    pub(super) fn previa_chegou(&mut self) {
        use launcher_painel::Chegou;
        let chegaram = self.leitor.chegaram();
        let Some(l) = self.launcher.as_mut() else { return }; // fechou: solta as imagens
        for c in chegaram {
            match c {
                Chegou::Detalhe(d) if d.target == l.painel.detalhe.target => l.painel.detalhe = d,
                Chegou::Detalhe(_) => {}
                Chegou::Imagem(chave, i) => i.guardar(&mut self.r, &chave),
            }
        }
        if !self.animating() {
            self.paint();
        }
    }

    pub(super) fn launcher_char(&mut self, ch: u32) {
        // qualquer tecla que não seja Enter cancela o "Enter de novo para encerrar"
        if ch != 0x0D && self.launcher.as_ref().is_some_and(|l| l.armed.is_some()) {
            self.launcher_search();
        }
        let Some(l) = self.launcher.as_mut() else { return };
        if let Some(ans) = &l.answer {
            match ch {
                0x1B => {
                    l.answer = None;
                    self.paint();
                    return;
                }
                0x0D => {
                    if let (Some(t), false) = (ans.text.clone(), ans.error) {
                        set_clipboard(&t);
                        self.close_launcher();
                        self.show_notice(ui::G_COPY, "Resposta copiada".into(), t.chars().take(60).collect(), self.tab);
                    }
                    return;
                }
                _ => l.answer = None, // digitou: volta para a busca
            }
        }
        match ch {
            0x1B => return self.close_launcher(),
            0x0D if unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(windows::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT.0 as i32) } < 0 => return self.launcher_extra(LaunchExtra::CopyPath),
            0x0D => return self.launcher_run(false),
            0x10 => return self.launcher_extra(LaunchExtra::Shelf), // Ctrl+P
            0x04 => return self.launcher_extra(LaunchExtra::Pin),   // Ctrl+D
            0x03 => return self.launcher_copy(), // Ctrl+C
            0x0A => return self.launcher_run(true), // Ctrl+Enter
            0x7F => {
                // Ctrl+Backspace: apaga a palavra
                let v: Vec<char> = l.query.chars().collect();
                let mut i = l.caret;
                while i > 0 && v[i - 1] == ' ' {
                    i -= 1;
                }
                while i > 0 && v[i - 1] != ' ' {
                    i -= 1;
                }
                l.query = v[..i].iter().chain(v[l.caret..].iter()).collect();
                l.caret = i;
            }
            0x01 => {
                // Ctrl+A: limpa
                l.query.clear();
                l.caret = 0;
            }
            _ => edit_char(&mut l.query, &mut l.caret, ch),
        }
        l.sel = 0;
        l.painel.ver = false;
        l.painel.foco = None;
        self.launcher_search();
    }

    pub(super) fn launcher_key(&mut self, vk: u16) -> bool {
        use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_LEFT, VK_RIGHT, VK_TAB, VK_UP};
        if self.launcher.as_ref().is_some_and(|l| l.armed.is_some()) {
            self.launcher_search(); // seta, Delete...: cancela a confirmação
        }
        let Some(l) = self.launcher.as_mut() else { return false };
        let n = l.query.chars().count();
        let count = l.results.len();
        // só setas e Tab mexem no foco do painel: o Enter passa por aqui antes de abrir o app
        let passo = match vk {
            v if v == VK_LEFT.0 => Some((-1, 0)),
            v if v == VK_RIGHT.0 => Some((1, 0)),
            v if v == VK_UP.0 => Some((0, -1)),
            v if v == VK_DOWN.0 || v == VK_TAB.0 => Some((0, 1)),
            _ => None,
        };
        if passo.is_some_and(|(dx, dy)| l.seta(dx, dy)) {
            self.paint();
            return true;
        }
        match vk {
            v if v == VK_DOWN.0 || v == VK_TAB.0 => l.sel = if count == 0 { 0 } else { (l.sel + 1) % count },
            v if v == VK_UP.0 => l.sel = if count == 0 { 0 } else { (l.sel + count - 1) % count },
            v if v == VK_LEFT.0 => l.caret = l.caret.saturating_sub(1),
            v if v == VK_RIGHT.0 => l.caret = (l.caret + 1).min(n),
            v if v == VK_HOME.0 => l.caret = 0,
            v if v == VK_END.0 => l.caret = n,
            v if v == VK_DELETE.0 => {
                if l.caret < n {
                    let mut v: Vec<char> = l.query.chars().collect();
                    v.remove(l.caret);
                    l.query = v.into_iter().collect();
                    l.sel = 0;
                    self.launcher_search();
                    return true;
                }
            }
            _ => return false,
        }
        self.previa_pedir();
        self.paint();
        true
    }

    /// Shift+Enter copia o caminho, Ctrl+P guarda na Prateleira, Ctrl+D fixa nos favoritos.
    pub(super) fn launcher_extra(&mut self, what: LaunchExtra) {
        use launcher::Kind;
        let Some(item) = self.launcher.as_ref().and_then(|l| l.item_atual()).cloned() else { return };
        let is_path = matches!(item.kind, Kind::File | Kind::Folder | Kind::App) && !item.target.starts_with(launcher_sys::APP);
        if !is_path {
            return;
        }
        // recentes do Windows são atalhos .lnk: usa o destino quando der
        let path = launcher_sys::resolve(&item.target);
        match what {
            LaunchExtra::CopyPath => {
                set_clipboard(&path);
                self.close_launcher();
                self.show_notice(ui::G_COPY, "Caminho copiado".into(), path.chars().take(60).collect(), self.tab);
            }
            LaunchExtra::Shelf => {
                self.close_launcher();
                shelf::merge(&mut self.shelf_items, vec![std::path::PathBuf::from(&path)]);
                shelf::save(&self.shelf_items);
                self.show_notice(ui::G_SHELF, "Na Prateleira".into(), item.title.clone(), Tab::Shelf);
            }
            LaunchExtra::Pin => {
                let (pins, on) = launcher::toggle_pin(&self.cfg.launcher_pins, &path);
                self.cfg.launcher_pins = pins;
                self.learn.pins = launcher::pins_from(&self.cfg.launcher_pins);
                self.pending_save.push("launcher_pins");
                self.save_settings();
                self.launcher_search();
                let msg = if on { "Fixado nos favoritos" } else { "Saiu dos favoritos" };
                if let Some(l) = self.launcher.as_mut() {
                    l.sel = l.results.iter().position(|i| i.target == path || i.target == item.target).unwrap_or(0);
                }
                log(&format!("lançador: {msg}: {path}"));
                self.paint();
            }
        }
    }

    /// Ctrl+C: arquivo/pasta vai para a área de transferência como no Explorer (Ctrl+V cola);
    /// conta, histórico, site etc. copiam o texto.
    fn launcher_copy(&mut self) {
        use launcher::Kind;
        let Some(item) = self.launcher.as_ref().and_then(|l| l.item_atual()).cloned() else { return };
        let is_path = matches!(item.kind, Kind::File | Kind::Folder | Kind::App) && !item.target.starts_with(launcher_sys::APP);
        if is_path {
            let path = std::path::PathBuf::from(launcher_sys::resolve(&item.target));
            #[cfg(target_os = "linux")]
            let ok = crate::linux::ilha::copiar_arquivos(vec![path.clone()]);
            #[cfg(windows)]
            let ok = crate::explorer::shell::invoke_verb(self.hwnd, &path.parent().map(|p| p.to_path_buf()).unwrap_or_default(), &[path.clone()], "copy");
            if ok {
                self.close_launcher();
                self.show_notice(ui::G_COPY, "Arquivo copiado".into(), item.title.chars().take(60).collect(), self.tab);
                return;
            }
            log(&format!("lançador: não deu para copiar {}", path.display()));
        }
        let text = match item.kind {
            Kind::Answer | Kind::Clip | Kind::Site => item.target.clone(),
            _ if is_path => launcher_sys::resolve(&item.target),
            _ => item.title.clone(),
        };
        if text.is_empty() {
            return;
        }
        set_clipboard(&text);
        self.close_launcher();
        self.show_notice(ui::G_COPY, "Copiado".into(), text.chars().take(60).collect(), self.tab);
    }

    #[cfg(windows)]
    fn proximo_papel_no_monitor(&mut self) {
        use windows::Win32::Graphics::Gdi::PtInRect;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut pt = Default::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let monitores = crate::papel::camada::monitores();
        let Some((monitor, _)) = monitores.iter().find(|(_, r)| unsafe { PtInRect(r, pt) }.as_bool()).or_else(|| monitores.first()) else { return };
        let monitor = monitor.clone();
        // lê a pasta dos papéis: fora da thread da ilha
        std::thread::spawn(move || {
            let ids: Vec<String> = crate::papel::acervo::instalados().into_iter().filter(|p| p.arquivo.to_string_lossy().starts_with("embutido:") || p.arquivo.is_file()).map(|p| p.id).collect();
            crate::papel::guarda::mudar(|e| {
                if let Some(novo) = proximo_papel(&ids, e.monitores.get(&monitor).map(String::as_str), &e.problemas) {
                    e.monitores.insert(monitor, novo);
                    e.ligado = true;
                    e.geral.pausado = false;
                }
            });
        });
    }

    /// Enter: abre/roda o resultado escolhido. `alt` (Ctrl+Enter): mostra na pasta.
    pub(super) fn launcher_run(&mut self, alt: bool) {
        use launcher::{Cmd, Kind};
        use media::Cmd as Cmd_;
        let Some(item) = self.launcher.as_ref().and_then(|l| l.item_atual()).cloned() else { return };
        if let Kind::Command(Cmd::Ask(q)) = &item.kind {
            return self.ask_start(q.clone()); // a resposta aparece no próprio lançador
        }
        // aviso sem conteúdo (ex.: "Nenhum layout ainda"): não copia nem apaga a área de transferência
        if matches!(item.kind, Kind::Answer | Kind::Clip) && item.target.is_empty() {
            return;
        }
        if let Kind::Command(Cmd::Kill(pid, name)) = &item.kind {
            // 1º Enter: pede confirmação no próprio item; 2º Enter (abaixo) encerra
            let Some(l) = self.launcher.as_mut() else { return };
            if l.armed != Some(*pid) {
                l.armed = Some(*pid);
                if let Some(it) = l.results.get_mut(l.sel) {
                    it.title = format!("Enter de novo para encerrar {name} ({pid})");
                    it.sub = "Qualquer outra tecla cancela".into();
                }
                return self.paint();
            }
        }
        self.close_launcher();
        // sem o título: pode ser texto copiado ou pergunta digitada
        log(&format!("lançador: {:?}", std::mem::discriminant(&item.kind)));
        // recentes do Windows (.lnk) não contam: o atalho muda de nome a cada uso
        if self.cfg.launcher_learn && item.sub != "Recente" {
            self.learn.usage.record(&item, notes::now_unix());
            self.learn.usage.save(&config::dir().join("lancador.json"));
        }
        match item.kind {
            Kind::App => launcher_sys::open(&item.target),
            Kind::File | Kind::Folder if alt => {
                let p = std::path::Path::new(&item.target);
                explorer::open_folder(p.parent().unwrap_or(p), Some(p));
            }
            Kind::Folder if std::path::Path::new(&item.target).is_dir() => explorer::open_folder(std::path::Path::new(&item.target), None),
            Kind::File | Kind::Folder => launcher_sys::open(&item.target),
            Kind::Answer | Kind::Clip => {
                set_clipboard(&item.target);
                let shown: String = item.target.chars().take(60).collect();
                self.show_notice(ui::G_COPY, "Copiado".into(), shown, self.tab);
            }
            Kind::Web => launcher_sys::open(&launcher::web_url(&self.cfg.launcher_search_url, &item.target)),
            Kind::Site => launcher_sys::open(&item.target),
            Kind::Command(c) => match c {
                Cmd::Timer(0) => self.toggle_timer(),
                Cmd::Timer(m) => {
                    self.timer_min = m;
                    self.timer_end = None;
                    self.timer_paused = None;
                    self.toggle_timer();
                }
                Cmd::Focus => self.toggle_focus(),
                Cmd::Stopwatch => self.toggle_stopwatch(),
                Cmd::PlayPause => self.media.send(Cmd_::TogglePlay),
                Cmd::Next => self.media.send(Cmd_::Next),
                Cmd::Prev => self.media.send(Cmd_::Prev),
                Cmd::Settings => self.open_settings(),
                Cmd::Tour => self.open_tour(),
                Cmd::Discreto => {
                    let on = obs::alternar_manual();
                    self.obs_changed();
                    let (t, s) = if on { ("Modo discreto ligado", "Avisos, histórico do copiar e respostas sem conteúdo") } else { ("Modo discreto desligado", "Tudo volta ao normal (se não estiver ao vivo)") };
                    self.show_notice(ui::G_EYE, t.into(), s.into(), self.tab);
                }
                Cmd::Explorer => explorer::toggle(self.theme.accent),
                // criar a janela manda mensagens para a ilha: abre depois, fora deste &mut
                #[cfg(windows)]
                Cmd::Papeis => unsafe {
                    let _ = PostMessageW(self.hwnd, dock_win::WM_DOCK, WPARAM(12), LPARAM(0));
                },
                #[cfg(windows)]
                Cmd::ProximoPapel => self.proximo_papel_no_monitor(),
                #[cfg(windows)]
                Cmd::PausarPapel => crate::papel::guarda::mudar(|e| e.geral.pausado = !e.geral.pausado),
                #[cfg(target_os = "linux")]
                Cmd::Papeis | Cmd::ProximoPapel | Cmd::PausarPapel => {}
                Cmd::Shelf => {
                    self.tab = Tab::Shelf;
                    self.animate_to(1.0);
                }
                Cmd::Capture => self.start_capture(),
                Cmd::Profile(p) => self.set_profile(p),
                Cmd::Remind(at, text) => {
                    if self.notes.add(&text) {
                        if let Some(n) = self.notes.items.first_mut() {
                            n.remind_at = Some(at);
                        }
                        self.notes.save();
                        log(&format!("lembrete: {text} em {} s", at - notes::now_unix()));
                        self.show_notice(ui::G_BELL, "Lembrete criado".into(), format!("{text} · {}", item.sub), Tab::Notes);
                    } else {
                        self.show_notice(ui::G_WARN, "Lista de notas cheia".into(), "Marque alguma como feita para abrir espaço".into(), Tab::Notes);
                    }
                }
                Cmd::Join => match self.join_index().and_then(|i| self.cal_state.events.get(i)).cloned() {
                    Some(e) if super::agenda::link_seguro(&e.link) => {
                        log(&format!("reunião: entrando em {}", e.title));
                        launcher_sys::open(&e.link);
                    }
                    Some(_) => self.show_notice(ui::G_WARN, "Link de reunião não abre".into(), "Só https ou apps de reunião conhecidos".into(), Tab::Today),
                    None => self.show_notice(ui::G_CAM, "Nenhuma reunião agora".into(), "Só as da agenda, com link, perto da hora".into(), Tab::Today),
                },
                Cmd::Spotify(q) => {
                    if self.spot.connected {
                        self.spotify.send(spotify::Cmd::Play(q.clone()));
                    } else {
                        // sem login: abre a busca no app do Spotify
                        launcher_sys::open(&format!("spotify:search:{}", http::encode(&q)));
                    }
                }
                Cmd::Lock => {
                    #[cfg(windows)]
                    let _ = std::process::Command::new("rundll32.exe").args(["user32.dll,LockWorkStation"]).spawn();
                    #[cfg(target_os = "linux")]
                    sys::bloquear();
                }
                #[cfg(target_os = "linux")]
                Cmd::Energia => sys::tela_de_energia(),
                Cmd::Ocr => self.start_ocr(),
                Cmd::ColorPick => self.start_picker(),
                Cmd::AudioOut(w) => self.switch_output(&w),
                Cmd::LayoutSave(n) => {
                    let count = layouts::save(&n);
                    log(&format!("layout: salvou {n} ({count} janelas)"));
                    if count == 0 {
                        self.show_notice(ui::G_WARN, format!("Layout \"{n}\" não salvo"), "Nenhuma janela para guardar, ou o arquivo não gravou".into(), self.tab);
                    } else {
                        self.show_notice(ui::G_WINDOWS, format!("Layout \"{n}\" salvo"), format!("{count} janelas · \"layout {n}\" arruma de novo"), self.tab);
                    }
                }
                Cmd::LayoutLoad(n) => self.load_layout(&n),
                Cmd::LayoutDelete(n) => {
                    if layouts::delete(&n) {
                        self.show_notice(ui::G_WINDOWS, format!("Layout \"{n}\" apagado"), String::new(), self.tab);
                    }
                }
                Cmd::Ssh(id) => {
                    log(&format!("ssh: conectando em {}", item.title));
                    if let Err(e) = crate::conexoes::conectar::conectar(&id) {
                        log(&format!("ssh: {e}"));
                        self.show_notice(ui::G_WARN, "Não deu para conectar".into(), e.chars().take(80).collect(), self.tab);
                    }
                }
                Cmd::Conexoes => crate::conexoes::janela::abrir(self.theme.accent),
                Cmd::Extensoes => {
                    let d = crate::extensoes::pasta();
                    let _ = std::fs::create_dir_all(&d);
                    open(&d);
                }
                Cmd::Ext(id, args) => self.extensao_rodar(&id, &args),
                Cmd::Tema(a) => self.tema(&a),
                Cmd::Ask(_) => {}
                Cmd::Kill(pid, name) => match launcher_sys::kill(pid, &name) {
                    Ok(()) => self.show_notice(ui::G_CHECK, "Encerrado".into(), format!("{name} ({pid})"), self.tab),
                    Err(e) => {
                        log(&format!("lançador: matar {name} ({pid}): {e}"));
                        self.show_notice(ui::G_WARN, e, format!("{name} ({pid})"), self.tab);
                    }
                },
            },
        }
    }

    /// Enter numa extensão: confere o hash e roda pelo `--run` (atividade com tempo, Parar e aviso no fim).
    fn extensao_rodar(&mut self, id: &str, args: &[String]) {
        let exts = self.extensoes_conferir(crate::extensoes::listar());
        let Some(e) = exts.iter().find(|e| e.id == id).filter(|e| crate::extensoes::ligada(&self.cfg.extensoes_ligadas, e)) else {
            return self.show_notice(ui::G_INFO, "Extensão desligada".into(), "Ligue em Configurações → Extensões".into(), self.tab);
        };
        // sem o próprio caminho não roda: um "ilhota.exe" relativo acharia outro binário no PATH
        let Ok(exe) = std::env::current_exe() else {
            return self.show_notice(ui::G_ERROR, format!("{} não rodou", e.nome), "Não achei o próprio programa".into(), self.tab);
        };
        let mut c = std::process::Command::new(exe);
        let run = crate::extensoes::comando(e, args).map(|cmd| c.args(["--run", "--oculto", "--title", &e.nome, "--id", &format!("ext-{}", e.id), "--"]).args(cmd));
        let r = run.and_then(|c| c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(drop).map_err(|e| e.to_string()));
        if let Err(m) = r {
            self.show_notice(ui::G_ERROR, format!("{} não rodou", e.nome), m, self.tab);
        }
    }

    /// Algo foi copiado: guarda o texto (respeita quem pede para não guardar,
    /// como gerenciadores de senha).
    pub(super) fn clipboard_changed(&mut self) {
        if let Some(t) = self.capture_pending {
            if t.elapsed() > std::time::Duration::from_secs(180) {
                self.capture_pending = None;
            } else if !self.try_capture() {
                // o recorte às vezes avisa antes de a imagem estar pronta
                self.capture_tries = 0;
                unsafe { SetTimer(self.hwnd, T_CAPTURE, 300, None) };
            }
        }
        if !self.cfg.launcher_clipboard {
            return;
        }
        if clipboard_private() {
            return;
        }
        let Some(t) = clipboard_text() else { return };
        if t.trim().is_empty() || t.len() > 20_000 {
            return;
        }
        self.clips.retain(|c| *c != t);
        self.clips.insert(0, t);
        self.clips.truncate(30);
    }

    /// "? pergunta" no lançador: manda para o Claude numa thread.
    fn ask_start(&mut self, q: String) {
        let Some(l) = self.launcher.as_mut() else { return };
        if self.cfg.claude_api_key.trim().is_empty() {
            l.answer = Some(launcher::Answer { question: q, text: Some("Coloque a chave da API do Claude em Configurações → Avançado (claude_api_key).".into()), error: true });
            self.paint();
            return;
        }
        l.answer = Some(launcher::Answer { question: q.clone(), text: None, error: false });
        log("claude: pergunta enviada");
        let (key, model, out, hwnd) = (self.cfg.claude_api_key.clone(), self.cfg.claude_model.clone(), self.ask_result.clone(), self.hwnd.0 as isize);
        let _ = std::thread::Builder::new().name("ask".into()).spawn(move || {
            let r = ask::ask(&key, &model, &q);
            let mut pendente = Some((q, r));
            // espera a resposta anterior ser lida: duas perguntas não se sobrescrevem
            loop {
                {
                    let mut slot = out.lock().unwrap();
                    if slot.is_none() {
                        *slot = pendente.take();
                        break;
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            crate::platform::post(hwnd, ask::WM_ASK, 0, 0);
        });
        self.paint();
    }

    pub(super) fn ask_done(&mut self) {
        let Some((q, r)) = self.ask_result.lock().unwrap().take() else { return };
        if let Err(e) = &r {
            log(&format!("claude: {e}"));
        }
        match self.launcher.as_mut().and_then(|l| l.answer.as_mut()).filter(|a| a.question == q) {
            Some(a) => {
                a.error = r.is_err();
                a.text = Some(r.unwrap_or_else(|e| e));
                self.paint();
            }
            // fechou o lançador antes (ou é de outra pergunta): mostra num aviso, certo ou errado
            None => match r {
                Ok(t) => self.show_notice(ui::G_STAR, "Claude respondeu".into(), t.chars().take(70).collect(), self.tab),
                Err(e) => self.show_notice(ui::G_ERROR, "Claude não respondeu".into(), e, self.tab),
            },
        }
    }

    /// Resposta online do lançador (moeda ou tradução): pronta, ou "buscando…"
    /// enquanto uma thread pega na internet e pede outra busca ao terminar.
    fn online_item(&mut self, q: &str) -> Option<launcher::Item> {
        let wait = |title: &str, sub: String| launcher::Item { kind: launcher::Kind::Answer, title: title.into(), sub, target: String::new() };
        let hwnd = self.hwnd.0 as isize;
        let notify = move || unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_LAUNCH_INDEX, WPARAM(0), LPARAM(0));
        };
        if self.cfg.currency {
            if let Some((num, from, to)) = launcher::currency_query(q) {
                let mut o = self.online.lock().unwrap();
                if let Some((rates, at)) = &o.rates {
                    if at.elapsed() < std::time::Duration::from_secs(6 * 3600) {
                        return Some(launcher::currency_answer(num, from, to, rates).unwrap_or_else(|| wait("Sem cotação para essa moeda", format!("{from} → {to}"))));
                    }
                }
                if let Some(e) = &o.rates_err {
                    if e.1.elapsed() < std::time::Duration::from_secs(60) {
                        return Some(wait("Não deu para buscar a cotação", e.0.clone()));
                    }
                }
                if !o.rates_busy {
                    o.rates_busy = true;
                    let online = self.online.clone();
                    std::thread::spawn(move || {
                        let res = fetch_rates();
                        let mut o = online.lock().unwrap();
                        o.rates_busy = false;
                        match res {
                            Ok(r) => o.rates = Some((r, Instant::now())),
                            Err(e) => o.rates_err = Some((e, Instant::now())),
                        }
                        drop(o);
                        notify();
                    });
                }
                return Some(wait("Buscando cotação…", format!("{} {from} → {to}", launcher::money_text(num))));
            }
        }
        if self.cfg.translate {
            if let Some((from, to, text)) = launcher::translate_query(q) {
                let key = format!("{from}|{to}|{text}");
                let langs = format!("{} → {}", launcher::lang_name(from), launcher::lang_name(to));
                let mut o = self.online.lock().unwrap();
                if let Some(res) = o.translations.get(&key) {
                    return Some(match res {
                        Ok(t) => launcher::Item { kind: launcher::Kind::Answer, title: t.clone(), sub: format!("{langs} · Enter copia"), target: t.clone() },
                        Err(e) => wait("Não deu para traduzir", e.clone()),
                    });
                }
                o.latest = key.clone();
                if o.busy.insert(key.clone()) {
                    let online = self.online.clone();
                    std::thread::spawn(move || {
                        // espera parar de digitar; se o texto mudou, desiste
                        std::thread::sleep(std::time::Duration::from_millis(650));
                        if online.lock().unwrap().latest != key {
                            online.lock().unwrap().busy.remove(&key);
                            return;
                        }
                        let res = fetch_translation(from, to, &text);
                        let mut o = online.lock().unwrap();
                        o.busy.remove(&key);
                        if o.translations.len() > 200 {
                            o.translations.clear();
                        }
                        o.translations.insert(key, res);
                        drop(o);
                        notify();
                    });
                }
                return Some(wait("Traduzindo…", langs));
            }
        }
        None
    }
}

fn fetch_rates() -> std::result::Result<std::collections::HashMap<String, f64>, String> {
    let r = http::get("https://open.er-api.com/v6/latest/USD", &[])?;
    let j = r.json().ok_or("resposta inválida")?;
    let rates = j.get("rates").and_then(|v| v.as_object()).ok_or("sem cotações")?;
    Ok(rates.iter().filter_map(|(k, v)| Some((k.clone(), v.as_f64()?))).collect())
}

fn fetch_translation(from: &str, to: &str, text: &str) -> std::result::Result<String, String> {
    let url = format!("https://api.mymemory.translated.net/get?q={}&langpair={from}%7C{to}", http::encode(text));
    let r = http::get(&url, &[])?;
    let j = r.json().ok_or("resposta inválida")?;
    let t = j.pointer("/responseData/translatedText").and_then(|v| v.as_str()).ok_or("sem tradução")?;
    if t.trim().is_empty() || t.contains("MYMEMORY WARNING") {
        return Err("limite do serviço de tradução".into());
    }
    Ok(t.to_string())
}

#[derive(Clone, Copy)]
pub(super) enum LaunchExtra {
    CopyPath,
    Shelf,
    Pin,
}

/// O que foi copiado pediu para ficar fora de históricos (senhas etc.).
#[cfg(windows)]
fn clipboard_private() -> bool {
    use windows::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
    unsafe {
        let ex = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        let no_hist = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
        let no_cloud = RegisterClipboardFormatW(w!("CanUploadToCloudClipboard"));
        (ex != 0 && IsClipboardFormatAvailable(ex).is_ok()) || (no_hist != 0 && IsClipboardFormatAvailable(no_hist).is_ok()) || (no_cloud != 0 && IsClipboardFormatAvailable(no_cloud).is_ok())
    }
}

/// O seguinte na ordem da galeria, dando a volta e pulando os que derrubaram o motor.
fn proximo_papel(ids: &[String], atual: Option<&str>, problemas: &std::collections::BTreeSet<String>) -> Option<String> {
    let inicio = ids.iter().position(|i| Some(i.as_str()) == atual).map_or(0, |n| n + 1);
    ids.iter().cycle().skip(inicio).take(ids.len()).find(|i| !problemas.contains(*i)).cloned()
}

#[cfg(test)]
mod tests {
    use super::proximo_papel;

    #[test]
    fn proximo_papel_da_a_volta_e_pula_problemas() {
        let ids: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        let p = |atual: Option<&str>, ruins: &[&str]| proximo_papel(&ids, atual, &ruins.iter().map(|s| s.to_string()).collect());
        assert_eq!(p(None, &[]), Some("a".into()));
        assert_eq!(p(Some("a"), &[]), Some("b".into()));
        assert_eq!(p(Some("c"), &[]), Some("a".into()));
        assert_eq!(p(Some("sumiu"), &[]), Some("a".into()));
        assert_eq!(p(Some("a"), &["b"]), Some("c".into()));
        assert_eq!(p(Some("a"), &["b", "c"]), Some("a".into()));
        assert_eq!(p(Some("a"), &["a", "b", "c"]), None);
        assert_eq!(proximo_papel(&[], None, &Default::default()), None);
    }
}
