//! Pintar e animar a dock: o desenho, a lupa, entrar/sair, esconder sozinha, a capa
//! girando, o clique nos ícones, o mini player da música e a animação "gênio".

use super::*;

impl Dock {
    pub(super) fn paint(&mut self) {
        // escondida pela tela cheia: ninguém vê (ao sair dela, pinta de novo)
        if self.size.0 <= 0 || self.fullscreen {
            return;
        }
        let m = self.metrics();
        let theme = crate::ui::Theme::from(&self.cfg);
        // ícones que faltam
        let px = (m.icon * m.mag).ceil() as i32;
        // lixeira vazia/cheia
        let tkey = format!("dock:trash:{}", self.trash_full as u8);
        if self.cfg.dock_trash && !self.r.has_image(&tkey) && !self.tried.contains(&tkey) {
            self.tried.insert(tkey.clone());
            match trash_icon(self.trash_full, px.max(48)) {
                Some(h) => unsafe {
                    self.r.add_hicon(&tkey, h);
                    let _ = DestroyIcon(h);
                },
                None => {
                    if let Some(b) = big_icon(RECYCLE, px.max(48)) {
                        self.r.add_hbitmap(&tkey, b);
                    }
                }
            }
        }
        // ícones dos membros dos grupos que não estão na dock
        // o disco é checado no máximo a cada 3 s: paint roda a cada quadro da animação
        if self.extra_em.is_none_or(|t| t.elapsed().as_secs() >= 3) {
            self.extra = self.apps.iter().flat_map(|a| a.group.iter()).filter(|m| self.member(m).is_none() && (Path::new(m.as_str()).exists() || m.to_lowercase().starts_with("shell:"))).cloned().collect();
            self.extra_em = Some(Instant::now());
        }
        let extra = self.extra.clone();
        for m in extra {
            let key = format!("dock:{}", norm(&m));
            if !self.r.has_image(&key) && self.tried.insert(key.clone()) {
                if let Some(b) = big_icon(&m, px.max(48)) {
                    self.r.add_hbitmap(&key, b);
                }
            }
        }
        for a in self.apps.iter().filter(|a| a.group.is_empty()) {
            let key = format!("dock:{}", a.key);
            if self.r.has_image(&key) || self.tried.contains(&key) {
                continue;
            }
            self.tried.insert(key.clone());
            if !a.path.is_empty() {
                // app da Loja aberto (não fixado): o .exe às vezes não tem ícone (WhatsApp novo); o do pacote tem
                let src = super::apps::appx_shell_path(&a.path).unwrap_or_else(|| a.path.clone());
                if let Some(b) = big_icon(&src, px.max(48)) {
                    self.r.add_hbitmap(&key, b);
                    continue;
                }
            }
            if let Some(h) = a.wins.first().and_then(|w| window_icon(*w)) {
                self.r.add_hicon(&key, h);
            }
        }
        // logo da Ilhota no botão do lançador
        if !self.r.has_image("dock:start") && !self.tried.contains("dock:start") {
            self.tried.insert("dock:start".into());
            if let Some(h) = crate::icon::hicon(px.max(48)) {
                self.r.add_hicon("dock:start", h);
                unsafe {
                    let _ = DestroyIcon(h);
                }
            }
        }
        let slots = self.slots();
        let kinds: Vec<Kind> = slots.iter().map(|s| s.0).collect();
        let scales = self.scales();
        let sep_a = self.sep_appear();
        let mut items: Vec<ViewItem> = Vec::with_capacity(slots.len());
        for (k, ai) in &slots {
            match (k, ai) {
                (Kind::App, Some(ai)) => {
                    let a = &self.apps[*ai];
                    let mut hop = a
                        .launched
                        .map(|t| {
                            let s = t.elapsed().as_secs_f32();
                            if s > 6.0 { 0.0 } else { (s * std::f32::consts::PI * 1.6).sin().abs() * (-s * 0.35).exp() }
                        })
                        .unwrap_or(0.0);
                    if let Some(t) = a.attention {
                        let s = t.elapsed().as_secs_f32();
                        if s < 2.6 {
                            hop = hop.max((s * std::f32::consts::PI * 2.0).sin().abs() * (1.0 - s / 2.6) * 0.85);
                        }
                    }
                    let mut it = ViewItem::new(Kind::App, &a.name, (a.group.is_empty()).then(|| format!("dock:{}", a.key)));
                    it.open = a.wins.len();
                    if !a.group.is_empty() {
                        it.minis = a.group.iter().map(|m| format!("dock:{}", self.member(m).map(|x| x.key.clone()).unwrap_or_else(|| norm(m)))).collect();
                        it.open = a.group.iter().filter(|m| self.member(m).is_some_and(|x| !x.wins.is_empty())).count();
                    }
                    it.hop = hop;
                    it.appear = a.appear;
                    it.focused = a.focused;
                    it.badge = self.badge_for(a);
                    it.progress = self.progress_for(a);
                    it.cover = self.cover_for(a);
                    it.hung = a.hung && !a.leaving;
                    it.privacy = self.privacy_for(a);
                    it.overlay = a.newest.as_ref().filter(|_| a.folder).map(|f| format!("stacktop:{}", f.display()));
                    if self.cfg.dock_load && !a.leaving {
                        it.load = a.load();
                    }
                    if it.hung {
                        it.name = format!("{} — não está respondendo", a.name);
                    } else if it.load > 0.0 {
                        it.name = if a.cpu >= 0.25 { format!("{} · CPU {:.0}%", a.name, a.cpu * 100.0) } else { format!("{} · {:.1} GB", a.name, a.ram as f32 / 1024.0) };
                    }
                    items.push(it);
                }
                (Kind::Sep, _) => {
                    let mut it = ViewItem::new(Kind::Sep, "", None);
                    // a divisória da lixeira/relógio fica sempre
                    let tail = slots.get(items.len() + 1).is_some_and(|n| matches!(n.0, Kind::Trash | Kind::Paginas | Kind::Papeis | Kind::Tray | Kind::Tasks | Kind::Clock | Kind::Desktop));
                    it.appear = if tail { 1.0 } else { sep_a };
                    items.push(it);
                }
                (Kind::Trash, _) => items.push(ViewItem::new(Kind::Trash, "Lixeira", Some(format!("dock:trash:{}", self.trash_full as u8)))),
                (Kind::Paginas, _) => items.push(ViewItem::new(Kind::Paginas, "Páginas", None)),
                (Kind::Papeis, _) => items.push(ViewItem::new(Kind::Papeis, "Papéis de parede", None)),
                (Kind::Tray, _) => items.push(ViewItem::new(Kind::Tray, "Bandeja e atalhos", None)),
                (Kind::Tasks, _) => items.push(ViewItem::new(Kind::Tasks, "Gerenciador de tarefas", None)),
                (Kind::Clock, _) => {
                    let mut it = ViewItem::new(Kind::Clock, "", None);
                    match &self.timer {
                        Some((time, what, frac)) => {
                            it.text = format!("{time}\n{what}");
                            it.progress = Some(*frac);
                        }
                        None => it.text = self.clock.clone(),
                    }
                    items.push(it);
                }
                (Kind::Space, _) => items.push(ViewItem::new(Kind::Space, "", None)),
                (Kind::Desktop, _) => items.push(ViewItem::new(Kind::Desktop, "Mostrar a área de trabalho", None)),
                (Kind::Files, _) => {
                    let mut it = ViewItem::new(Kind::Files, "Explorador de arquivos", None);
                    it.open = crate::explorer::is_open() as usize;
                    items.push(it);
                }
                (k, _) => items.push(ViewItem::new(*k, "", (*k == Kind::Start).then(|| "dock:start".to_string()))),
            }
        }
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let hover = self.mouse.and_then(|(x, y)| dock::hit(&self.rects, &kinds, x, y, &self.bar)).filter(|i| self.app_at(*i).is_none_or(|ai| !self.apps[ai].leaving));
        let blur = self.blur_on();
        let (bg, fg, mut opacity, highlight) = dock::theme_colors(self.theme_name(), theme.bg, theme.fg, self.cfg.dock_opacity.clamp(0.15, 1.0), self.music_col);
        if blur {
            // o acrílico já dá o fundo: a cor por cima fica mais leve
            opacity *= 0.62;
        }
        let art = self.media.as_ref().and_then(|m| m.art.clone().map(|a| (m.art_id, a)));
        let drag = self.drag.as_ref().filter(|d| d.active).and_then(|d| {
            let (x, y) = self.mouse?;
            Some((self.slot_of(d.ai)?, x, y, d.out))
        });
        let p = dock::Paint {
            items: &items,
            scales: &scales,
            hover,
            pressed: self.pressed,
            bg,
            fg,
            accent: theme.accent,
            opacity,
            highlight,
            labels: self.cfg.dock_labels && self.panel_mode_none(),
            drop: self.drop,
            art: art.as_ref().map(|(id, a)| (*id, a.as_slice())),
            drag,
            file_over: self.file_over.map(|f| f.0).or(self.merge_slot()),
            phase: self.born.elapsed().as_secs_f32(),
            reflect: self.cfg.dock_reflection,
            player: self.player_slot.zip(self.media.as_ref()).map(|(i, md)| (i, md.playing, md.title.as_str())),
        };
        self.r.begin();
        let (rects, bar) = dock::draw(&mut self.r, &m, &p, w, h, w / 2.0);
        self.rects = rects;
        self.bar = bar;
        let _ = self.r.present(self.hwnd, self.pos.0, self.pos.1);
        self.update_blur(bg);
    }

    /// Tema agora: com música tocando (e a opção ligada), a cor da capa.
    pub(super) fn theme_name(&self) -> &str {
        if self.cfg.music_color && self.music_col.is_some() && self.media.as_ref().is_some_and(|m| m.playing) {
            "musica"
        } else {
            &self.cfg.dock_theme
        }
    }

    fn panel_mode_none(&self) -> bool {
        self.panel.as_ref().is_none_or(|p| p.mode.is_none())
    }

    /// Um passo da animação (lupa, pulinho, entrar/sair, esconder). `true` = continua.
    pub(super) fn step(&mut self) -> bool {
        let dt = self.last.elapsed().as_secs_f32().clamp(0.001, 0.05);
        self.last = Instant::now();
        let m = self.metrics();
        let slots = self.slots();
        let kinds: Vec<Kind> = slots.iter().map(|s| s.0).collect();
        let center = self.size.0 as f32 / 2.0;
        let mx = self.mouse.map(|(x, _)| x).filter(|_| self.drop < 1.0);
        let target = dock::targets(&kinds, &m, center, mx);
        let k = (dt * 16.0).min(1.0);
        let mut moving = false;
        let mut ease = |c: &mut f32, t: f32, k: f32, eps: f32| {
            let d = t - *c;
            if d.abs() > eps {
                *c += d * k;
                moving = true;
            } else {
                *c = t;
            }
        };
        for ((kind, ai), t) in slots.iter().zip(&target) {
            match (kind, ai) {
                (Kind::Start, _) => ease(&mut self.start_cur, *t, k, 0.002),
                (Kind::Files, _) => ease(&mut self.files_cur, *t, k, 0.002),
                (Kind::Trash, _) => ease(&mut self.trash_cur, *t, k, 0.002),
                (Kind::App, Some(i)) => ease(&mut self.apps[*i].cur, *t, k, 0.002),
                _ => {}
            }
        }
        // entrando / saindo
        let ka = (dt * 9.0).min(1.0);
        for a in self.apps.iter_mut() {
            let t = if a.leaving { 0.0 } else { 1.0 };
            ease(&mut a.appear, t, ka, 0.01);
        }
        let before = self.apps.len();
        self.apps.retain(|a| !(a.leaving && a.appear <= 0.0));
        if self.apps.len() != before {
            self.place();
            self.drag_idx();
        }
        // esconder sozinha
        if self.autohide() {
            let busy = self.reveal || self.mouse.is_some() || self.pressed.is_some() || self.file_over.is_some() || !self.panel_mode_none();
            let want = if busy { 0.0 } else { self.hidden_drop() };
            let d = want - self.drop;
            if d.abs() > 0.5 {
                self.drop += d * (dt * 12.0).min(1.0);
                moving = true;
            } else {
                self.drop = want;
            }
        } else {
            self.drop = 0.0;
        }
        let hopping = self.apps.iter().any(|a| a.launched.is_some_and(|t| t.elapsed().as_secs_f32() < 6.0) || a.attention.is_some_and(|t| t.elapsed().as_secs_f32() < 2.6));
        self.paint();
        moving || hopping
    }

    pub(super) fn kick(&mut self) {
        // escondida pela tela cheia: animar seria trabalho à toa (volta ao sair dela)
        if !self.anim && !self.fullscreen {
            self.anim = true;
            self.last = Instant::now();
            unsafe {
                SetTimer(self.hwnd, T_ANIM, 15, None);
            }
        }
    }

    /// Capa girando ou barra sem total: repinta sozinha (devagar).
    pub(super) fn update_spin(&mut self) {
        let cover = self.media.as_ref().is_some_and(|m| m.playing) && self.apps.iter().any(|a| self.cover_for(a).is_some());
        let indet = self.cfg.dock_progress && self.apps.iter().any(|a| matches!(self.progress_for(a), Some(None)));
        let want = (cover || indet) && !self.fullscreen;
        if want != self.spinning {
            self.spinning = want;
            self.spin_last = Instant::now();
            unsafe {
                if want {
                    SetTimer(self.hwnd, T_SPIN, 40, None);
                } else {
                    let _ = KillTimer(self.hwnd, T_SPIN);
                }
            }
        }
    }

    /// Mouse perto da borda de baixo (esconder sozinha) → aparece. Também fecha o painel.
    pub(super) fn edge_check(&mut self) {
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        self.panel_check(pt);
        if !self.autohide() || self.fullscreen {
            return;
        }
        let m = self.metrics();
        let half = (self.bar.w.max(m.icon * 3.0) / 2.0) as i32;
        let cx = self.pos.0 + self.size.0 / 2;
        let near = pt.y >= self.floor - (4.0 * self.scale) as i32 && pt.y <= self.floor + 2 && (pt.x - cx).abs() <= half;
        if near && !self.reveal {
            self.reveal = true;
            self.left_at = None;
            self.kick();
        } else if self.reveal && self.mouse.is_none() && self.file_over.is_none() {
            // saiu: espera um pouco e desce
            let t = *self.left_at.get_or_insert_with(Instant::now);
            if t.elapsed().as_millis() > 700 && !near {
                self.reveal = false;
                self.left_at = None;
                self.kick();
            }
        }
    }

    /// Foco do relógio rodando (não pausa nem parado).
    pub(super) fn focusing(&self) -> bool {
        self.timer.as_ref().is_some_and(|t| t.1 == "foco")
    }

    /// Esconde sozinha: a opção ou o foco (com a opção dele ligada).
    pub(super) fn autohide(&self) -> bool {
        self.cfg.dock_autohide || (self.cfg.dock_focus_hide && self.focusing())
    }

    /// Clique na posição `i`. Devolve uma ação para fazer fora do empréstimo.
    pub(super) fn click(&mut self, i: usize) -> Option<Do> {
        let kinds = self.kinds();
        let r = match kinds.get(i)? {
            Kind::Start => Some(Do::Main(1)),
            Kind::Files => Some(Do::Explorer),
            Kind::Sep | Kind::Battery => None,
            Kind::Trash => Some(Do::Launch("shell:RecycleBinFolder".to_string())),
            Kind::Tray => Some(Do::TrayPanel),
            Kind::Tasks => Some(Do::Main(10)),
            Kind::Paginas => Some(Do::Main(11)),
            Kind::Papeis => Some(Do::Main(12)),
            Kind::Clock => Some(Do::Calendar),
            Kind::Desktop => Some(Do::WinKey(b'D')),
            Kind::Space => None,
            Kind::App => {
                let ai = self.app_at(i)?;
                if self.apps[ai].leaving {
                    crate::log("dock: clique ignorado (app saindo da dock)");
                    return None;
                }
                if self.apps[ai].appfolder() {
                    return Some(Do::AppFolder(ai));
                }
                if !self.apps[ai].group.is_empty() {
                    // grupo: abre quem falta, traz os abertos
                    let mut v = Vec::new();
                    for m in self.apps[ai].group.clone() {
                        match self.member(&m) {
                            Some(x) if !x.wins.is_empty() => v.push(Do::Activate(x.wins[0])),
                            Some(x) if !x.path.is_empty() => v.push(Do::Launch(x.path.clone())),
                            _ if Path::new(&m).exists() || m.contains(':') => v.push(Do::Launch(m.clone())),
                            _ => {}
                        }
                    }
                    self.apps[ai].launched = Some(Instant::now());
                    return Some(Do::Many(v));
                }
                let a = &mut self.apps[ai];
                // a lista de janelas só é relida a cada ~3 s: uma que acabou de fechar não vale
                a.wins.retain(|w| unsafe { windows::Win32::UI::WindowsAndMessaging::IsWindow(*w).as_bool() });
                if a.folder {
                    return Some(Do::Stack(ai));
                }
                if own_explorer(a) {
                    return Some(Do::Explorer);
                }
                if a.wins.is_empty() {
                    if a.path.is_empty() {
                        crate::log(&format!("dock: clique ignorado ({} sem caminho para abrir)", a.name));
                        return None;
                    }
                    a.launched = Some(Instant::now());
                    Some(Do::Launch(repair_path(&a.path).unwrap_or_else(|| a.path.clone())))
                } else {
                    let fg = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
                    match a.wins.iter().position(|w| *w == fg) {
                        // já está na frente: uma janela minimiza, várias alternam
                        Some(_) if a.wins.len() == 1 => Some(Do::Minimize(a.wins[0])),
                        Some(p) => Some(Do::Activate(a.wins[(p + 1) % a.wins.len()])),
                        None => Some(Do::Activate(a.wins[0])),
                    }
                }
            }
        };
        if self.cfg.dock_genie {
            match &r {
                Some(Do::Launch(p)) if !p.starts_with("shell:") => {
                    let wa = self.work_area();
                    let (w, h) = ((wa.right - wa.left) * 6 / 10, (wa.bottom - wa.top) * 6 / 10);
                    let cx = (wa.left + wa.right) / 2;
                    let cy = (wa.top + wa.bottom) / 2;
                    self.start_genie(i, RECT { left: cx - w / 2, top: cy - h / 2, right: cx + w / 2, bottom: cy + h / 2 }, false);
                }
                Some(Do::Activate(h)) if unsafe { IsIconic(*h).as_bool() } => {
                    let mut wp = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                    if unsafe { GetWindowPlacement(*h, &mut wp) }.is_ok() {
                        self.start_genie(i, wp.rcNormalPosition, false);
                    }
                }
                Some(Do::Minimize(h)) => {
                    let mut rc = RECT::default();
                    if unsafe { GetWindowRect(*h, &mut rc) }.is_ok() {
                        self.start_genie(i, rc, true);
                    }
                }
                _ => {}
            }
        }
        r
    }

    /// O mini player: retângulos da pílula e dos botões (se aberto).
    pub(super) fn player_hit(&self, x: f32, y: f32) -> Option<Option<usize>> {
        let i = self.player_slot?;
        let rc = self.rects.get(i)?;
        let (pill, btn) = dock::player_rects(*rc, self.scale, self.size.0 as f32);
        let inside = |r: &Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
        // a pílula e o vão até o disco; o disco em si é do app (clicar nele abre o Spotify)
        let (bl, br) = (pill.x.min(rc.x), (pill.x + pill.w).max(rc.x + rc.w));
        if !inside(&pill) && !(x >= bl && x < br && y >= pill.y && y < rc.y) {
            return None;
        }
        Some(btn.iter().position(inside))
    }

    /// Mouse em cima do disco da música: abre o mini player (fica enquanto estiver nele).
    pub(super) fn update_player(&mut self, x: f32, y: f32, slot: Option<usize>) {
        let on_cover = slot.filter(|i| self.app_at(*i).is_some_and(|ai| self.cover_for(&self.apps[ai]).is_some()));
        let keep = self.player_hit(x, y).is_some();
        let want = on_cover.or(if keep { self.player_slot } else { None });
        if want != self.player_slot {
            self.player_slot = want;
        }
    }

    fn work_area(&self) -> RECT {
        let mut wa = self.mon;
        wa.bottom = self.floor.min(self.mon.bottom);
        wa
    }

    // ---------- gênio ----------

    /// Começa a animação entre o ícone da posição `i` e a janela `win` (tela).
    fn start_genie(&mut self, i: usize, win: RECT, shrink: bool) {
        let Some(rc) = self.rects.get(i).copied() else { return };
        if win.right - win.left < 40 || win.bottom - win.top < 40 {
            return;
        }
        let icon = RECT { left: self.pos.0 + rc.x as i32, top: self.pos.1 + rc.y as i32, right: self.pos.0 + (rc.x + rc.w) as i32, bottom: self.pos.1 + (rc.y + rc.h) as i32 };
        let area = RECT { left: win.left.min(icon.left), top: win.top.min(icon.top), right: win.right.max(icon.right), bottom: win.bottom.max(icon.bottom) };
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        let theme = crate::ui::Theme::from(&self.cfg);
        let col = self.music_col.filter(|_| self.theme_name() == "musica").unwrap_or(theme.accent);
        if self.genie.is_none() {
            unsafe {
                let Ok(hinst) = GetModuleHandleW(None) else { return };
                let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
                let Ok(hw) = CreateWindowExW(ex, w!("IlhotaDockGenie"), w!("Ilhota Dock Genie"), WS_POPUP, 0, 0, 10, 10, None, None, HINSTANCE::from(hinst), None) else { return };
                let Ok(r) = Renderer::new(w.max(10), h.max(10), self.scale, &self.cfg.font_family) else {
                    let _ = DestroyWindow(hw);
                    return;
                };
                self.genie = Some(Genie { hwnd: hw, r, icon, win, area, start: Instant::now(), shrink, col });
            }
        }
        let Some(g) = self.genie.as_mut() else { return };
        let _ = g.r.resize(w.max(10), h.max(10));
        g.icon = icon;
        g.win = win;
        g.area = area;
        g.start = Instant::now();
        g.shrink = shrink;
        g.col = col;
        unsafe {
            let _ = SetWindowPos(g.hwnd, HWND_TOPMOST, area.left, area.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            SetTimer(self.hwnd, T_GENIE, 12, None);
        }
        self.genie_frame();
    }

    /// Um quadro do gênio. `false` = acabou.
    pub(super) fn genie_frame(&mut self) -> bool {
        const DUR: f32 = 0.30;
        let Some(g) = self.genie.as_mut() else { return false };
        let t = g.start.elapsed().as_secs_f32() / DUR;
        if t >= 1.0 {
            unsafe {
                let _ = ShowWindow(g.hwnd, SW_HIDE);
            }
            return false;
        }
        let ease = |x: f32| {
            let x = x.clamp(0.0, 1.0);
            1.0 - (1.0 - x).powi(3)
        };
        // 0 = no ícone, 1 = na janela
        let t = if g.shrink { 1.0 - t } else { t };
        let (ox, oy) = (g.area.left as f32, g.area.top as f32);
        let lerp = |a: f32, b: f32, k: f32| a + (b - a) * k;
        let (ic, wn) = (g.icon, g.win);
        // cada linha anda no seu tempo: a de cima vai na frente (escorre)
        const ROWS: usize = 14;
        let mut left = Vec::with_capacity(ROWS + 1);
        let mut right = Vec::with_capacity(ROWS + 1);
        for k in 0..=ROWS {
            let v = k as f32 / ROWS as f32;
            let p = ease(t * 1.5 - (1.0 - v) * 0.5);
            let y = lerp(ic.top as f32 + (ic.bottom - ic.top) as f32 * v, wn.top as f32 + (wn.bottom - wn.top) as f32 * v, p) - oy;
            let l = lerp(ic.left as f32, wn.left as f32, p) - ox;
            let r = lerp(ic.right as f32, wn.right as f32, p) - ox;
            left.push((l, y));
            right.push((r, y));
        }
        let mut poly = left.clone();
        poly.extend(right.into_iter().rev());
        let a = 0.55 * (1.0 - (t - 0.85).max(0.0) / 0.15);
        g.r.begin();
        g.r.fill_poly(&poly, [g.col[0], g.col[1], g.col[2], a]);
        let _ = g.r.present(g.hwnd, g.area.left, g.area.top);
        true
    }
}
