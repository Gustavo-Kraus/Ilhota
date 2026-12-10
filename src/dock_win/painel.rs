//! O painel em cima da dock: apps em segundo plano, calendário do relógio, miniaturas
//! das janelas (com a prévia ao vivo), pilhas de pastas e pastas de apps.

use super::*;

impl Dock {
    // ---------- apps em segundo plano ----------

    pub(super) fn show_tray(&mut self) {
        if matches!(self.panel.as_ref().and_then(|p| p.mode.as_ref()), Some(Mode::Tray { .. })) {
            self.close_panel();
            return;
        }
        let i = self.kinds().iter().position(|k| *k == Kind::Tray);
        let cx = i.and_then(|i| self.rects.get(i)).map(|r| self.pos.0 + (r.x + r.w / 2.0) as i32).unwrap_or(self.pos.0 + self.size.0 / 2);
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let apps = tray_apps();
        let (outs, ins) = (crate::audio::outputs(), crate::audio::inputs());
        let px = (32.0 * self.scale) as i32;
        let Some(p) = self.panel.as_mut() else { return };
        for (_, exe) in &apps {
            let k = format!("tray:{exe}");
            // sem ícone: fica sem imagem e o painel desenha a inicial
            if !p.r.has_image(&k) {
                // o exe da Ilhota não leva ícone: desenha o logo dela
                if is_own_exe(exe) {
                    if let Some(h) = crate::icon::hicon(px) {
                        p.r.add_hicon(&k, h);
                        unsafe {
                            let _ = DestroyIcon(h);
                        }
                        continue;
                    }
                }
                if let Some(b) = big_icon(exe, px) {
                    p.r.add_hbitmap(&k, b);
                }
            }
        }
        p.mode = Some(Mode::Tray { apps, outs, ins });
        p.hover = None;
        self.open_animated(cx);
    }

    /// Mostra o painel já montado subindo e acendendo.
    fn open_animated(&mut self, cx: i32) {
        if let Some(p) = self.panel.as_mut() {
            p.fade = Some((Instant::now(), Anim::In));
        }
        self.layout_panel(cx);
        self.paint_panel();
        if let Some(p) = self.panel.as_ref() {
            unsafe {
                let _ = ShowWindow(p.hwnd, SW_SHOWNOACTIVATE);
                SetTimer(self.hwnd, T_FADE, 15, None);
            }
        }
        self.kick();
    }

    // ---------- calendário do relógio ----------

    pub(super) fn show_calendar(&mut self) {
        if matches!(self.panel.as_ref().and_then(|p| p.mode.as_ref()), Some(Mode::Calendar { .. })) {
            self.close_panel();
            return;
        }
        let i = self.kinds().iter().position(|k| *k == Kind::Clock);
        let cx = i.and_then(|i| self.rects.get(i)).map(|r| self.pos.0 + (r.x + r.w / 2.0) as i32).unwrap_or(self.pos.0 + self.size.0 / 2);
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let events = self.agenda.iter().take(4).cloned().collect();
        let Some(p) = self.panel.as_mut() else { return };
        p.mode = Some(Mode::Calendar { year: t.wYear as i32, month: t.wMonth as u32, today: t.wDay as u32, events });
        p.hover = None;
        self.open_animated(cx);
    }

    /// Fixados na ordem da dock, na forma que vai para a config.
    fn pins_now(&self) -> Vec<String> {
        self.apps.iter().filter(|a| a.pinned && !a.leaving && !a.path.is_empty()).map(|a| pin_form(&a.path)).collect()
    }

    /// Salva a ordem dos fixados e avisa a ilha.
    pub(super) fn save_pins(&mut self) {
        let list = self.pins_now().join("|");
        if list == self.cfg.dock_apps {
            return;
        }
        self.cfg.dock_apps = list.clone();
        let (mut cfg, _) = crate::config::load();
        cfg.dock_apps = list;
        match crate::settings::save(&cfg, &["dock_apps"]) {
            Ok(()) => unsafe {
                let _ = PostMessageW(self.main, WM_DOCK, WPARAM(3), LPARAM(0));
            },
            Err(e) => crate::log(&format!("dock: não consegui salvar os fixados: {e}")),
        }
    }

    // ---------- painel: miniaturas e pilhas ----------

    fn ensure_panel(&mut self) -> bool {
        if self.panel.is_some() {
            return true;
        }
        unsafe {
            let Ok(hinst) = GetModuleHandleW(None) else { return false };
            let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let Ok(h) = CreateWindowExW(ex, w!("IlhotaDockPanel"), w!("Ilhota Dock Panel"), WS_POPUP, 0, 0, 10, 10, None, None, HINSTANCE::from(hinst), None) else { return false };
            let Ok(r) = Renderer::new(10, 10, self.scale, &self.cfg.font_family) else {
                let _ = DestroyWindow(h);
                return false;
            };
            self.panel = Some(Panel { hwnd: h, r, size: (0, 0), pos: (0, 0), mode: None, hover: None, cells: Vec::new(), closes: Vec::new(), footer: None, away: None, fade: None, dying: Vec::new() });
        }
        true
    }

    /// Mouse numa miniatura: depois de um tempinho, só aquela janela aparece.
    pub(super) fn live_hover(&mut self, hit: Option<usize>) {
        self.stop_live();
        unsafe {
            let _ = KillTimer(self.hwnd, T_LIVE);
            if hit.is_some() && matches!(self.panel.as_ref().and_then(|p| p.mode.as_ref()), Some(Mode::Peek { .. })) {
                SetTimer(self.hwnd, T_LIVE, 500, None);
            }
        }
    }

    pub(super) fn start_live(&mut self) {
        let Some(p) = self.panel.as_ref() else { return };
        let Some(Mode::Peek { wins, .. }) = p.mode.as_ref() else { return };
        let Some((h, _, iconic)) = p.hover.and_then(|i| wins.get(i)) else { return };
        if *iconic {
            return;
        }
        live_preview(true, *h, p.hwnd);
        self.live = Some(*h);
    }

    pub(super) fn stop_live(&mut self) {
        if self.live.take().is_some() {
            let keep = self.panel.as_ref().map(|p| p.hwnd).unwrap_or_default();
            live_preview(false, HWND::default(), keep);
        }
    }

    pub(super) fn close_panel(&mut self) {
        self.stop_live();
        let Some(p) = self.panel.as_mut() else { return };
        let animate = p.mode.is_some();
        if let Some(Mode::Peek { thumbs, .. }) = &p.mode {
            // as miniaturas apagam junto com o painel e saem no fim
            p.dying.extend(thumbs.iter().copied().filter(|t| *t != 0));
        }
        let had = p.mode.take().is_some();
        p.hover = None;
        p.away = None;
        unsafe {
            if animate {
                // some descendo e apagando; o fim esconde a janela
                p.fade = Some((Instant::now(), Anim::Out));
                SetTimer(self.hwnd, T_FADE, 15, None);
            } else if p.fade.is_none_or(|f| f.1 != Anim::Out) {
                p.fade = None;
                let _ = ShowWindow(p.hwnd, SW_HIDE);
            }
        }
        if had {
            self.kick();
        }
    }

    fn panel_key(&self) -> Option<&str> {
        match self.panel.as_ref()?.mode.as_ref()? {
            Mode::Peek { key, .. } | Mode::Stack { key, .. } | Mode::Apps { key, .. } => Some(key),
            Mode::Calendar { .. } => Some("calendar"),
            Mode::Tray { .. } => Some("tray"),
        }
    }

    /// Centro (x de tela) do ícone do app `ai`.
    fn icon_center(&self, ai: usize) -> i32 {
        let x = self.slot_of(ai).and_then(|i| self.rects.get(i)).map(|r| r.x + r.w / 2.0).unwrap_or(self.size.0 as f32 / 2.0);
        self.pos.0 + x as i32
    }

    pub(super) fn show_peek(&mut self, ai: usize) {
        let Some(a) = self.apps.get(ai).filter(|a| !a.wins.is_empty() && !a.leaving) else { return };
        if self.panel_key() == Some(a.key.as_str()) {
            return;
        }
        let key = a.key.clone();
        let wins: Vec<(HWND, String, bool)> = a.wins.iter().take(6).map(|h| (*h, window_title(*h), unsafe { IsIconic(*h).as_bool() })).collect();
        let cx = self.icon_center(ai);
        // já mostrando outro app: desliza de lá em vez de fechar e abrir
        let from = self.panel.as_ref().filter(|p| matches!(p.mode, Some(Mode::Peek { .. }))).map(|p| p.pos.0);
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let Some(p) = self.panel.as_mut() else { return };
        let mut thumbs = Vec::new();
        for (h, _, iconic) in &wins {
            let t = if *iconic { None } else { unsafe { DwmRegisterThumbnail(p.hwnd, *h).ok() } };
            thumbs.push(t.unwrap_or(0));
        }
        p.mode = Some(Mode::Peek { key, wins, thumbs });
        p.hover = None;
        let Some(from) = from else {
            self.open_animated(cx);
            return;
        };
        self.layout_panel(cx);
        if let Some(p) = self.panel.as_mut() {
            let dx = from - p.pos.0;
            if dx != 0 {
                p.fade = Some((Instant::now(), Anim::Slide(dx)));
                unsafe {
                    SetTimer(self.hwnd, T_FADE, 15, None);
                }
            }
        }
        self.paint_panel();
    }

    pub(super) fn show_stack(&mut self, ai: usize) {
        let Some(a) = self.apps.get(ai).filter(|a| a.folder && !a.leaving) else { return };
        if self.panel_key() == Some(a.key.as_str()) {
            // segundo clique fecha
            self.close_panel();
            return;
        }
        let key = a.key.clone();
        let dir = PathBuf::from(&a.path);
        let name = a.name.clone();
        let cx = self.icon_center(ai);
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let files = recent_files(&dir, 12);
        let px = (64.0 * self.scale) as i32;
        let Some(p) = self.panel.as_mut() else { return };
        p.r.remove_prefix("stack:");
        for (f, _) in &files {
            let k = format!("stack:{}", f.display());
            if let Some(b) = file_image(&f.display().to_string(), px) {
                p.r.add_hbitmap(&k, b);
            }
        }
        p.mode = Some(Mode::Stack { key, dir, name, files });
        p.hover = None;
        self.open_animated(cx);
    }

    pub(super) fn show_appfolder(&mut self, ai: usize) {
        let Some(a) = self.apps.get(ai).filter(|a| a.appfolder() && !a.leaving) else { return };
        if self.panel_key() == Some(a.key.as_str()) {
            self.close_panel();
            return;
        }
        let key = a.key.clone();
        let name = a.name.clone();
        let members = a.group.clone();
        let cx = self.icon_center(ai);
        let items: Vec<(String, String, Option<HWND>)> = members
            .iter()
            .map(|m| {
                let x = self.member(m);
                let nm = x.map(|x| x.name.clone()).unwrap_or_else(|| app_name(m));
                (nm, m.clone(), x.and_then(|x| x.wins.first().copied()))
            })
            .collect();
        self.close_panel();
        if !self.ensure_panel() {
            return;
        }
        let px = (48.0 * self.scale) as i32;
        let Some(p) = self.panel.as_mut() else { return };
        for (_, path, _) in &items {
            let k = format!("afold:{path}");
            if !p.r.has_image(&k) {
                if let Some(b) = big_icon(path, px) {
                    p.r.add_hbitmap(&k, b);
                }
            }
        }
        p.mode = Some(Mode::Apps { key, name, items });
        p.hover = None;
        self.open_animated(cx);
    }

    /// Junta o app `from` no `to`: vira pasta (ou entra na pasta que já existe).
    pub(super) fn merge_apps(&mut self, from: usize, to: usize) {
        let (Some(f), Some(t)) = (self.apps.get(from), self.apps.get(to)) else { return };
        if from == to || f.path.is_empty() || f.appfolder() || !f.group.is_empty() || f.spacer() {
            return;
        }
        let fp = pin_form(&f.path);
        let new_path = if let Some((name, mut items)) = folder_parse(&t.path) {
            if !items.iter().any(|x| norm(x) == norm(&fp)) {
                items.push(fp);
            }
            folder_pin(&name, &items)
        } else {
            if t.path.is_empty() || !t.group.is_empty() || t.spacer() {
                return;
            }
            let taken: Vec<String> = self.apps.iter().filter(|a| a.appfolder()).map(|a| a.name.clone()).collect();
            let name = (1..).map(|n| if n == 1 { "Pasta".to_string() } else { format!("Pasta {n}") }).find(|n| !taken.contains(n)).unwrap_or_default();
            folder_pin(&name, &[pin_form(&t.path), fp])
        };
        let (n, items) = folder_parse(&new_path).unwrap_or_default();
        let t = &mut self.apps[to];
        t.path = new_path;
        t.group = items;
        t.pinned = true;
        t.name = n.clone();
        t.key = format!("folder:{}", n.to_lowercase());
        t.wins.clear();
        t.exe.clear();
        let f = &mut self.apps[from];
        f.pinned = false;
        if f.wins.is_empty() {
            f.leaving = true;
        }
        crate::log(&format!("dock: pasta de apps \"{n}\""));
        self.save_pins();
        self.refresh();
        self.place();
        self.kick();
    }

    /// Tira um app da pasta (volta a ser fixado logo depois dela); com 1 só, a pasta some.
    pub(super) fn folder_remove(&mut self, key: &str, member: &str) {
        let Some(i) = self.apps.iter().position(|a| a.key == key) else { return };
        let Some((name, mut items)) = folder_parse(&self.apps[i].path) else { return };
        items.retain(|x| x != member);
        let mut pins_now = self.pins_now();
        // pasta fora da lista de fixados: não mexe em nada (senão apagaria o fixado de outro app)
        let Some(at) = pins_now.iter().position(|x| *x == self.apps[i].path) else { return };
        let mut put = vec![member.to_string()];
        if items.len() <= 1 {
            put.extend(items.drain(..));
            pins_now.remove(at);
            for (k, x) in put.into_iter().enumerate() {
                pins_now.insert(at + k, x);
            }
        } else {
            pins_now[at] = folder_pin(&name, &items);
            pins_now.insert(at + 1, member.to_string());
        }
        self.write_pins(pins_now.join("|"));
    }

    /// Desfaz a pasta: os apps voltam para a dock no lugar dela.
    pub(super) fn folder_dissolve(&mut self, key: &str) {
        let Some(i) = self.apps.iter().position(|a| a.key == key) else { return };
        let Some((_, items)) = folder_parse(&self.apps[i].path) else { return };
        let mut pins_now = self.pins_now();
        let Some(at) = pins_now.iter().position(|x| *x == self.apps[i].path) else { return };
        pins_now.remove(at);
        for (k, x) in items.into_iter().enumerate() {
            pins_now.insert(at + k, x);
        }
        self.write_pins(pins_now.join("|"));
    }

    fn write_pins(&mut self, list: String) {
        let (mut cfg, _) = crate::config::load();
        cfg.dock_apps = list.clone();
        self.cfg.dock_apps = list;
        match crate::settings::save(&cfg, &["dock_apps"]) {
            Ok(()) => unsafe {
                let _ = PostMessageW(self.main, WM_DOCK, WPARAM(3), LPARAM(0));
            },
            Err(e) => crate::log(&format!("dock: não consegui salvar os fixados: {e}")),
        }
        self.close_panel();
        self.refresh();
        self.place();
        self.kick();
    }

    /// Tamanho, células e lugar do painel (em cima do ícone).
    fn layout_panel(&mut self, cx: i32) {
        let s = self.scale;
        let shadow = 16.0 * s;
        let pad = 12.0 * s;
        let mon = self.mon;
        let top_of_bar = self.pos.1 + self.bar.y as i32 - (10.0 * s) as i32;
        let Some(p) = self.panel.as_mut() else { return };
        // outro painel abrindo no meio do apagar: cancela o apagar
        if p.fade.is_some_and(|f| f.1 == Anim::Out) {
            p.fade = None;
            for t in p.dying.drain(..) {
                unsafe {
                    let _ = DwmUnregisterThumbnail(t);
                }
            }
        }
        let mut cells = Vec::new();
        let mut closes = Vec::new();
        let mut footer = None;
        let (w, h) = match &p.mode {
            Some(Mode::Peek { wins, .. }) => {
                let n = wins.len().max(1) as f32;
                let gap = 8.0 * s;
                let maxw = (mon.right - mon.left) as f32 - shadow * 2.0 - 40.0 * s;
                let cw = (220.0 * s).min((maxw - pad * 2.0 - gap * (n - 1.0)) / n);
                let title_h = 28.0 * s;
                let th = cw * 0.58;
                for i in 0..wins.len() {
                    let x = shadow + pad + i as f32 * (cw + gap);
                    cells.push(Rect::new(x, shadow + pad, cw, title_h + th));
                    closes.push(Rect::new(x + cw - 24.0 * s, shadow + pad + 3.0 * s, 22.0 * s, 22.0 * s));
                }
                (shadow * 2.0 + pad * 2.0 + n * cw + (n - 1.0) * gap, shadow * 2.0 + pad * 2.0 + title_h + th)
            }
            Some(Mode::Stack { files, .. }) => {
                let n = files.len();
                let cols = n.clamp(1, 4) as f32;
                let rows = n.div_ceil(4).max(1) as f32;
                let cw = 96.0 * s;
                let ch = 104.0 * s;
                let head = 34.0 * s;
                let foot = 40.0 * s;
                let w = shadow * 2.0 + pad * 2.0 + cols.max(3.0) * cw;
                let left = shadow + pad + (w - shadow * 2.0 - pad * 2.0 - cols * cw) / 2.0;
                for i in 0..n {
                    let (c, r) = ((i % 4) as f32, (i / 4) as f32);
                    cells.push(Rect::new(left + c * cw, shadow + pad + head + r * ch, cw, ch));
                }
                let h = shadow * 2.0 + pad * 2.0 + head + rows * ch + foot;
                footer = Some(Rect::new(shadow + pad, h - shadow - pad - foot + 8.0 * s, w - shadow * 2.0 - pad * 2.0, foot - 8.0 * s));
                (w, h)
            }
            Some(Mode::Apps { items, .. }) => {
                let n = items.len();
                let cols = n.clamp(1, 4) as f32;
                let rows = n.div_ceil(4).max(1) as f32;
                let cw = 84.0 * s;
                let ch = 88.0 * s;
                let head = 34.0 * s;
                let w = shadow * 2.0 + pad * 2.0 + cols.max(3.0) * cw;
                let left = shadow + pad + (w - shadow * 2.0 - pad * 2.0 - cols * cw) / 2.0;
                for i in 0..n {
                    let (c, r) = ((i % 4) as f32, (i / 4) as f32);
                    cells.push(Rect::new(left + c * cw, shadow + pad + head + r * ch, cw, ch));
                }
                (w, shadow * 2.0 + pad * 2.0 + head + rows * ch)
            }
            Some(Mode::Tray { apps, outs, ins }) => {
                // compacto como o do Windows: ícones pequenos sem nome, e embaixo
                // as listas de saída de som e microfone (células depois dos apps)
                const COLS: usize = 6;
                let inner = 288.0 * s;
                let w = shadow * 2.0 + pad * 2.0 + inner;
                let x0 = shadow + pad;
                let cw = inner / COLS as f32;
                let ch = 44.0 * s;
                let mut y = shadow + pad + 30.0 * s;
                for i in 0..apps.len() {
                    let (c, r) = ((i % COLS) as f32, (i / COLS) as f32);
                    cells.push(Rect::new(x0 + c * cw, y + r * ch, cw, ch));
                }
                y += apps.len().div_ceil(COLS).max(1) as f32 * ch + 6.0 * s;
                let row = 34.0 * s;
                for list in [outs, ins] {
                    y += 30.0 * s; // divisória + título da seção
                    for _ in list.iter().take(8) {
                        cells.push(Rect::new(x0, y, inner, row));
                        y += row;
                    }
                    if list.is_empty() {
                        y += row;
                    }
                }
                y += 8.0 * s;
                let foot = 30.0 * s;
                footer = Some(Rect::new(x0, y, inner, foot));
                (w, y + foot + pad + shadow)
            }
            Some(Mode::Calendar { events, .. }) => {
                // grade 7×6 e embaixo os eventos (cada um é uma célula clicável)
                let cell = 34.0 * s;
                let head = 40.0 * s;
                let week = 22.0 * s;
                let ev_h = 40.0 * s;
                let w = shadow * 2.0 + pad * 2.0 + cell * 7.0;
                let grid_bottom = shadow + pad + head + week + cell * 6.0;
                let n = events.len().max(1) as f32;
                for (i, _) in events.iter().enumerate() {
                    cells.push(Rect::new(shadow + pad, grid_bottom + 10.0 * s + i as f32 * ev_h, cell * 7.0, ev_h - 4.0 * s));
                }
                (w, grid_bottom + 10.0 * s + n * ev_h + pad + shadow)
            }
            None => return,
        };
        let (wi, hi) = (w.ceil() as i32, h.ceil() as i32);
        if (wi, hi) != p.size {
            let _ = p.r.resize(wi, hi);
            p.size = (wi, hi);
        }
        let x = (cx - wi / 2).clamp(mon.left, (mon.right - wi).max(mon.left));
        let y = top_of_bar - hi + shadow as i32;
        p.pos = (x, y);
        p.cells = cells;
        p.closes = closes;
        p.footer = footer;
        unsafe {
            // abrindo animado: aparece só depois do primeiro quadro (sem o quadro velho)
            let show = if p.fade.is_some_and(|f| f.1 == Anim::In) { SET_WINDOW_POS_FLAGS(0) } else { SWP_SHOWWINDOW };
            let _ = SetWindowPos(p.hwnd, HWND_TOPMOST, x, y, wi, hi, SWP_NOACTIVATE | show);
        }
    }

    /// Transparência e deslocamento (dx, dy) da animação agora, e se acabou.
    fn fade_now(&self) -> (u8, i32, i32, bool) {
        let Some(p) = self.panel.as_ref() else { return (255, 0, 0, true) };
        let Some((t0, anim)) = p.fade else { return (255, 0, 0, true) };
        let s = self.scale;
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        match anim {
            Anim::In => {
                let t = (ms / FADE_IN_MS).min(1.0);
                let e = 1.0 - (1.0 - t).powi(3);
                ((255.0 * e) as u8, 0, (10.0 * s * (1.0 - e)) as i32, t >= 1.0)
            }
            Anim::Out => {
                let t = (ms / FADE_OUT_MS).min(1.0);
                let e = t * t;
                ((255.0 * (1.0 - e)) as u8, 0, (8.0 * s * e) as i32, t >= 1.0)
            }
            Anim::Slide(dx) => {
                let t = (ms / SLIDE_MS).min(1.0);
                let e = 1.0 - (1.0 - t).powi(3);
                (255, (dx as f32 * (1.0 - e)) as i32, 0, t >= 1.0)
            }
        }
    }

    pub(super) fn fade_step(&mut self) {
        let (a, dx, dy, done) = self.fade_now();
        let hwnd = self.hwnd;
        let Some(p) = self.panel.as_mut() else {
            unsafe {
                let _ = KillTimer(hwnd, T_FADE);
            }
            return;
        };
        let Some((_, anim)) = p.fade else {
            unsafe {
                let _ = KillTimer(hwnd, T_FADE);
            }
            return;
        };
        p.r.fade(p.hwnd, p.pos.0 + dx, p.pos.1 + dy, a);
        // miniaturas do DWM acompanham a transparência
        let live: Vec<isize> = match &p.mode {
            Some(Mode::Peek { thumbs, .. }) => thumbs.clone(),
            _ => Vec::new(),
        };
        for t in live.iter().chain(p.dying.iter()).filter(|t| **t != 0) {
            let props = DWM_THUMBNAIL_PROPERTIES { dwFlags: DWM_TNP_OPACITY, opacity: a, ..Default::default() };
            unsafe {
                let _ = DwmUpdateThumbnailProperties(*t, &props);
            }
        }
        if done {
            p.fade = None;
            unsafe {
                let _ = KillTimer(hwnd, T_FADE);
                if anim == Anim::Out {
                    let _ = ShowWindow(p.hwnd, SW_HIDE);
                    for t in p.dying.drain(..) {
                        let _ = DwmUnregisterThumbnail(t);
                    }
                }
            }
        }
    }

    pub(super) fn paint_panel(&mut self) {
        let theme = crate::ui::Theme::from(&self.cfg);
        let glass = self.cfg.dock_theme == "vidro";
        let (bg, fg, _, _) = dock::theme_colors(self.theme_name(), theme.bg, theme.fg, 1.0, self.music_col);
        let bg = if glass { [0.12, 0.12, 0.14, 1.0] } else { bg };
        let fg = if glass { [1.0, 1.0, 1.0, 1.0] } else { fg };
        let accent = theme.accent;
        let s = self.scale;
        // ícone do app (para janelas minimizadas)
        let app_icon = match self.panel.as_ref().and_then(|p| p.mode.as_ref()) {
            Some(Mode::Peek { key, .. }) => Some(format!("dock:{key}")),
            _ => None,
        };
        let fade = self.fade_now();
        let icon_src = app_icon.as_ref().and_then(|k| self.apps.iter().find(|a| format!("dock:{}", a.key) == *k)).map(|a| (a.path.clone(), a.wins.first().copied()));
        let Some(p) = self.panel.as_mut() else { return };
        if p.mode.is_none() {
            return;
        }
        if let (Some(k), Some((path, win))) = (app_icon.as_ref(), icon_src) {
            if !p.r.has_image(k) {
                if let Some(b) = (!path.is_empty()).then(|| big_icon(&path, (64.0 * s) as i32)).flatten() {
                    p.r.add_hbitmap(k, b);
                } else if let Some(h) = win.and_then(window_icon) {
                    p.r.add_hicon(k, h);
                } else {
                    p.r.add_marker(k);
                }
            }
        }
        let shadow = 16.0 * s;
        let (w, h) = (p.size.0 as f32, p.size.1 as f32);
        let body = Rect::new(shadow, shadow, w - shadow * 2.0, h - shadow * 2.0);
        let shape = crate::render::Shape { rect: body, top_r: 16.0 * s, bottom_r: 16.0 * s, ear_r: 0.0 };
        p.r.begin();
        p.r.shadow(&shape, 14.0 * s, 0.35);
        p.r.fill_shape(&shape, &crate::render::Fill::Solid([bg[0], bg[1], bg[2], 0.96]));
        let mut thumb_rects: Vec<Option<RECT>> = Vec::new();
        let hover = p.hover;
        match p.mode.as_ref() {
            Some(Mode::Peek { wins, thumbs, .. }) => {
                for (i, ((_, title, iconic), cell)) in wins.iter().zip(&p.cells).enumerate() {
                    let hov = hover == Some(i);
                    if hov {
                        p.r.round_rect(*cell, 10.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    let title_h = 28.0 * s;
                    let tr = Rect::new(cell.x + 8.0 * s, cell.y, cell.w - (if hov { 34.0 } else { 14.0 }) * s, title_h);
                    let t = if title.is_empty() { "Janela".to_string() } else { title.clone() };
                    p.r.text(&t, tr, 12.0 * s, fg, Align::Left, false);
                    if hov {
                        let c = p.closes[i];
                        p.r.circle(c.x + c.w / 2.0, c.y + c.h / 2.0, c.w / 2.0, [0.93, 0.26, 0.24, 0.95]);
                        p.r.text("✕", c, 10.5 * s, [1.0, 1.0, 1.0, 1.0], Align::Center, true);
                    }
                    let area = Rect::new(cell.x + 6.0 * s, cell.y + title_h, cell.w - 12.0 * s, cell.h - title_h - 6.0 * s);
                    let t = thumbs.get(i).copied().unwrap_or(0);
                    let src = if t != 0 && !iconic { unsafe { DwmQueryThumbnailSourceSize(t).ok() } } else { None };
                    match src.filter(|z| z.cx > 0 && z.cy > 0) {
                        Some(z) => {
                            let k = (area.w / z.cx as f32).min(area.h / z.cy as f32);
                            let (dw, dh) = (z.cx as f32 * k, z.cy as f32 * k);
                            let dx = area.x + (area.w - dw) / 2.0;
                            let dy = area.y + (area.h - dh) / 2.0;
                            thumb_rects.push(Some(RECT { left: dx as i32, top: dy as i32, right: (dx + dw) as i32, bottom: (dy + dh) as i32 }));
                        }
                        None => {
                            // minimizada: o ícone grande e um aviso
                            p.r.round_rect(area, 8.0 * s, [fg[0], fg[1], fg[2], 0.06]);
                            let isz = 44.0 * s;
                            if let Some(k) = app_icon.as_deref().filter(|k| p.r.has_image(k)) {
                                p.r.draw_image(k, Rect::new(area.x + (area.w - isz) / 2.0, area.y + area.h / 2.0 - isz * 0.75, isz, isz), 1.0);
                            }
                            p.r.text("Minimizada", Rect::new(area.x, area.y + area.h / 2.0 + isz * 0.35, area.w, 18.0 * s), 11.0 * s, [fg[0], fg[1], fg[2], 0.6], Align::Center, false);
                            thumb_rects.push(None);
                        }
                    }
                }
            }
            Some(Mode::Stack { name, files, .. }) => {
                let head = Rect::new(body.x + 14.0 * s, body.y + 10.0 * s, body.w - 28.0 * s, 26.0 * s);
                p.r.text(name, head, 14.0 * s, fg, Align::Left, true);
                if files.is_empty() {
                    p.r.text("Pasta vazia", Rect::new(body.x, body.y + 50.0 * s, body.w, 30.0 * s), 12.0 * s, [fg[0], fg[1], fg[2], 0.6], Align::Center, false);
                }
                for (i, ((f, label), cell)) in files.iter().zip(&p.cells).enumerate() {
                    if hover == Some(i) {
                        p.r.round_rect(Rect::new(cell.x + 3.0 * s, cell.y + 2.0 * s, cell.w - 6.0 * s, cell.h - 4.0 * s), 10.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    let isz = 56.0 * s;
                    let ir = Rect::new(cell.x + (cell.w - isz) / 2.0, cell.y + 8.0 * s, isz, isz);
                    let k = format!("stack:{}", f.display());
                    if p.r.has_image(&k) {
                        p.r.draw_image(&k, ir, 1.0);
                    } else {
                        p.r.round_rect(ir, 10.0 * s, [fg[0], fg[1], fg[2], 0.15]);
                    }
                    let short: String = if label.chars().count() > 16 { label.chars().take(14).collect::<String>() + "…" } else { label.clone() };
                    p.r.text(&short, Rect::new(cell.x + 2.0 * s, ir.y + isz + 6.0 * s, cell.w - 4.0 * s, 18.0 * s), 10.5 * s, fg, Align::Center, false);
                }
                if let Some(fr) = p.footer {
                    let hov = hover == Some(usize::MAX);
                    p.r.round_rect(fr, fr.h / 2.0, if hov { [accent[0], accent[1], accent[2], 0.9] } else { [fg[0], fg[1], fg[2], 0.10] });
                    p.r.text("Abrir pasta", fr, 12.0 * s, if hov { [1.0, 1.0, 1.0, 1.0] } else { fg }, Align::Center, true);
                }
            }
            Some(Mode::Apps { name, items, .. }) => {
                p.r.text(name, Rect::new(body.x + 16.0 * s, body.y + 10.0 * s, body.w - 32.0 * s, 24.0 * s), 14.0 * s, fg, Align::Center, true);
                for (i, ((nm, path, win), cell)) in items.iter().zip(&p.cells).enumerate() {
                    if hover == Some(i) {
                        p.r.round_rect(Rect::new(cell.x + 3.0 * s, cell.y + 2.0 * s, cell.w - 6.0 * s, cell.h - 4.0 * s), 10.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    let isz = 44.0 * s;
                    let ir = Rect::new(cell.x + (cell.w - isz) / 2.0, cell.y + 8.0 * s, isz, isz);
                    let k = format!("afold:{path}");
                    if p.r.has_image(&k) {
                        p.r.draw_image(&k, ir, 1.0);
                    } else {
                        p.r.round_rect(ir, 10.0 * s, [accent[0], accent[1], accent[2], 0.85]);
                        let ini: String = nm.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                        p.r.text(&ini, ir, 18.0 * s, [1.0, 1.0, 1.0, 1.0], Align::Center, true);
                    }
                    if win.is_some() {
                        p.r.circle(cell.x + cell.w / 2.0, ir.y + isz + 4.0 * s, 2.0 * s, [fg[0], fg[1], fg[2], 0.8]);
                    }
                    let t = fit_text(&mut p.r, nm, cell.w - 6.0 * s, 10.5 * s, false);
                    p.r.text(&t, Rect::new(cell.x + 3.0 * s, ir.y + isz + 8.0 * s, cell.w - 6.0 * s, 18.0 * s), 10.5 * s, fg, Align::Center, false);
                }
            }
            Some(Mode::Tray { apps, outs, ins }) => {
                let dim = [fg[0], fg[1], fg[2], 0.55];
                let x0 = body.x + 12.0 * s;
                let iw = body.w - 24.0 * s;
                p.r.text("Em segundo plano", Rect::new(x0 + 4.0 * s, body.y + 8.0 * s, iw, 22.0 * s), 12.5 * s, fg, Align::Left, true);
                // nome do app sob o mouse no canto do título (os ícones não têm nome)
                if let Some((name, _)) = hover.and_then(|i| apps.get(i)) {
                    let t = fit_text(&mut p.r, name, iw * 0.5, 11.0 * s, false);
                    p.r.text(&t, Rect::new(x0, body.y + 8.0 * s, iw - 4.0 * s, 22.0 * s), 11.0 * s, dim, Align::Right, false);
                }
                if apps.is_empty() {
                    p.r.text("Nenhum app na bandeja", Rect::new(x0, body.y + 30.0 * s, iw, 44.0 * s), 11.5 * s, dim, Align::Center, false);
                }
                for (i, ((name, exe), cell)) in apps.iter().zip(&p.cells).enumerate() {
                    if hover == Some(i) {
                        p.r.round_rect(Rect::new(cell.x + 3.0 * s, cell.y + 3.0 * s, cell.w - 6.0 * s, cell.h - 6.0 * s), 8.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    let isz = 24.0 * s;
                    let ir = Rect::new(cell.x + (cell.w - isz) / 2.0, cell.y + (cell.h - isz) / 2.0, isz, isz);
                    let k = format!("tray:{exe}");
                    if p.r.has_image(&k) {
                        p.r.draw_image(&k, ir, 1.0);
                    } else {
                        p.r.round_rect(ir, 6.0 * s, [accent[0], accent[1], accent[2], 0.85]);
                        let ini: String = name.chars().next().map(|c| c.to_uppercase().collect()).unwrap_or_default();
                        p.r.text(&ini, ir, 12.0 * s, [1.0, 1.0, 1.0, 1.0], Align::Center, true);
                    }
                }
                // saída de som e microfone: linhas com rádio, a escolhida em destaque
                let mut ci = apps.len();
                // mesma conta do layout_panel
                let mut top = body.y + 12.0 * s + 30.0 * s + apps.len().div_ceil(6).max(1) as f32 * 44.0 * s + 6.0 * s;
                for (list, title, glyph) in [(outs, "Saída de som", 0u8), (ins, "Microfone", 1u8)] {
                    top += 30.0 * s;
                    let ty = top - 30.0 * s;
                    top += list.iter().take(8).count().max(1) as f32 * 34.0 * s;
                    let top = ty + 30.0 * s;
                    p.r.round_rect(Rect::new(x0, ty + 4.0 * s, iw, 1.0 * s.max(1.0)), 0.0, [fg[0], fg[1], fg[2], 0.10]);
                    // ícone da seção: alto-falante ou microfone desenhado
                    let (gx, gy) = (x0 + 10.0 * s, ty + 19.0 * s);
                    if glyph == 0 {
                        p.r.round_rect(Rect::new(gx - 5.0 * s, gy - 3.0 * s, 4.0 * s, 6.0 * s), 1.0 * s, dim);
                        p.r.fill_poly(&[(gx - 2.0 * s, gy - 3.0 * s), (gx + 3.0 * s, gy - 7.0 * s), (gx + 3.0 * s, gy + 7.0 * s), (gx - 2.0 * s, gy + 3.0 * s)], dim);
                        p.r.stroke_curve((gx + 5.5 * s, gy - 4.0 * s), (gx + 8.5 * s, gy), (gx + 5.5 * s, gy + 4.0 * s), 1.4 * s, dim);
                    } else {
                        p.r.round_rect(Rect::new(gx - 2.5 * s, gy - 7.0 * s, 5.0 * s, 9.0 * s), 2.5 * s, dim);
                        p.r.stroke_curve((gx - 5.0 * s, gy), (gx, gy + 7.0 * s), (gx + 5.0 * s, gy), 1.4 * s, dim);
                        p.r.round_rect(Rect::new(gx - 0.6 * s, gy + 3.5 * s, 1.2 * s, 4.0 * s), 0.0, dim);
                    }
                    p.r.text(title, Rect::new(x0 + 24.0 * s, ty + 10.0 * s, iw - 24.0 * s, 18.0 * s), 11.5 * s, dim, Align::Left, true);
                    if list.is_empty() {
                        p.r.text("Nenhum aparelho ligado", Rect::new(x0 + 24.0 * s, top, iw, 34.0 * s), 11.5 * s, dim, Align::Left, false);
                    }
                    for o in list.iter().take(8) {
                        let Some(c) = p.cells.get(ci).copied() else { break };
                        let rr = Rect::new(c.x, c.y + 2.0 * s, c.w, c.h - 4.0 * s);
                        if o.default {
                            p.r.round_rect(rr, 8.0 * s, [accent[0], accent[1], accent[2], 0.18]);
                        } else if hover == Some(ci) {
                            p.r.round_rect(rr, 8.0 * s, [fg[0], fg[1], fg[2], 0.08]);
                        }
                        let (rx, ry) = (rr.x + 12.0 * s, rr.y + rr.h / 2.0);
                        if o.default {
                            p.r.circle(rx, ry, 7.0 * s, [accent[0], accent[1], accent[2], 1.0]);
                            p.r.circle(rx, ry, 2.8 * s, [1.0, 1.0, 1.0, 1.0]);
                        } else {
                            p.r.circle(rx, ry, 7.0 * s, [fg[0], fg[1], fg[2], 0.45]);
                            p.r.circle(rx, ry, 5.6 * s, [bg[0], bg[1], bg[2], 1.0]);
                        }
                        let tx = rx + 14.0 * s;
                        let t = fit_text(&mut p.r, &o.name, rr.x + rr.w - tx - 8.0 * s, 12.0 * s, o.default);
                        p.r.text(&t, Rect::new(tx, rr.y, rr.x + rr.w - tx - 8.0 * s, rr.h), 12.0 * s, fg, Align::Left, o.default);
                        ci += 1;
                    }
                }
                if let Some(fr) = p.footer {
                    let hov = hover == Some(usize::MAX);
                    p.r.round_rect(Rect::new(fr.x, fr.y - 4.0 * s, fr.w, 1.0 * s.max(1.0)), 0.0, [fg[0], fg[1], fg[2], 0.10]);
                    p.r.round_rect(Rect::new(fr.x, fr.y + 2.0 * s, fr.w, fr.h - 2.0 * s), 8.0 * s, if hov { [fg[0], fg[1], fg[2], 0.10] } else { [0.0, 0.0, 0.0, 0.0] });
                    p.r.text("Mais opções de som e sistema  ›", Rect::new(fr.x + 10.0 * s, fr.y + 2.0 * s, fr.w - 20.0 * s, fr.h - 2.0 * s), 11.5 * s, if hov { fg } else { dim }, Align::Left, false);
                }
            }
            Some(Mode::Calendar { year, month, today, events }) => {
                let cell = 34.0 * s;
                let (x0, y0) = (body.x + 12.0 * s, body.y + 12.0 * s);
                p.r.text(&format!("{} de {}", MONTHS_LONG[(*month as usize).clamp(1, 12) - 1], year), Rect::new(x0 + 6.0 * s, y0, cell * 7.0, 28.0 * s), 15.0 * s, fg, Align::Left, true);
                let wy = y0 + 40.0 * s;
                for (k, d) in ["D", "S", "T", "Q", "Q", "S", "S"].iter().enumerate() {
                    p.r.text(d, Rect::new(x0 + k as f32 * cell, wy, cell, 20.0 * s), 11.0 * s, [fg[0], fg[1], fg[2], 0.55], Align::Center, true);
                }
                let (days, first) = month_grid(*year, *month);
                let gy = wy + 22.0 * s;
                for day in 1..=days {
                    let idx = first + day - 1;
                    let (c, r) = ((idx % 7) as f32, (idx / 7) as f32);
                    let rc = Rect::new(x0 + c * cell, gy + r * cell, cell, cell);
                    let is_today = day == *today;
                    if is_today {
                        p.r.circle(rc.x + cell / 2.0, rc.y + cell / 2.0, cell * 0.42, [accent[0], accent[1], accent[2], 1.0]);
                    }
                    let col = if is_today { [1.0, 1.0, 1.0, 1.0] } else { fg };
                    p.r.text(&day.to_string(), rc, 12.5 * s, col, Align::Center, is_today);
                }
                if events.is_empty() {
                    let ey = gy + cell * 6.0 + 10.0 * s;
                    p.r.text("Nada na agenda", Rect::new(x0, ey, cell * 7.0, 36.0 * s), 12.0 * s, [fg[0], fg[1], fg[2], 0.55], Align::Center, false);
                }
                for (i, (e, rc)) in events.iter().zip(&p.cells).enumerate() {
                    if hover == Some(i) && !e.link.is_empty() {
                        p.r.round_rect(*rc, 8.0 * s, [fg[0], fg[1], fg[2], 0.10]);
                    }
                    p.r.round_rect(Rect::new(rc.x + 4.0 * s, rc.y + 7.0 * s, 3.0 * s, rc.h - 14.0 * s), 1.5 * s, [accent[0], accent[1], accent[2], 1.0]);
                    p.r.text(&e.title, Rect::new(rc.x + 14.0 * s, rc.y + 2.0 * s, rc.w - 18.0 * s, rc.h * 0.55), 12.5 * s, fg, Align::Left, true);
                    let when = if e.link.is_empty() { e.when.clone() } else { format!("{} · entrar", e.when) };
                    p.r.text(&when, Rect::new(rc.x + 14.0 * s, rc.y + rc.h * 0.5, rc.w - 18.0 * s, rc.h * 0.45), 10.5 * s, [fg[0], fg[1], fg[2], 0.6], Align::Left, false);
                }
            }
            None => {}
        }
        let _ = p.r.present_alpha(p.hwnd, p.pos.0 + fade.1, p.pos.1 + fade.2, fade.0);
        // as miniaturas de verdade vêm do DWM por cima do painel
        if let Some(Mode::Peek { thumbs, .. }) = p.mode.as_ref() {
            for (t, rc) in thumbs.iter().zip(&thumb_rects) {
                if *t == 0 {
                    continue;
                }
                let props = DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY | DWM_TNP_SOURCECLIENTAREAONLY,
                    rcDestination: rc.unwrap_or_default(),
                    rcSource: RECT::default(),
                    opacity: fade.0,
                    fVisible: BOOL::from(rc.is_some()),
                    fSourceClientAreaOnly: BOOL::from(false),
                };
                unsafe {
                    let _ = DwmUpdateThumbnailProperties(*t, &props);
                }
            }
        }
    }

    /// Fecha o painel quando o mouse vai embora (miniaturas) ou clica fora (pilha).
    pub(super) fn panel_check(&mut self, pt: POINT) {
        if DRAG_OUT.load(Ordering::Relaxed) {
            return;
        }
        let Some(p) = self.panel.as_ref() else { return };
        let Some(mode) = p.mode.as_ref() else { return };
        let inside = |x: i32, y: i32, w: i32, h: i32| pt.x >= x && pt.x < x + w && pt.y >= y && pt.y < y + h;
        let sh = (16.0 * self.scale) as i32;
        // o painel e o vão até a dock
        let in_panel = inside(p.pos.0 + sh, p.pos.1 + sh, p.size.0 - 2 * sh, p.size.1 - sh + (14.0 * self.scale) as i32);
        let top = self.rects.iter().map(|r| r.y).fold(self.bar.y, f32::min);
        let in_dock = inside(self.pos.0 + self.bar.x as i32, self.pos.1 + top as i32, self.bar.w as i32, (self.bar.y + self.bar.h - top) as i32);
        let click = unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 || (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0 };
        // bandeja e calendário: só ficam abertos com o mouse neles (ou no botão); somem logo que sai
        let kinds = self.kinds();
        let btn_slot = match mode {
            Mode::Tray { .. } => kinds.iter().position(|k| *k == Kind::Tray),
            Mode::Calendar { .. } => kinds.iter().position(|k| *k == Kind::Clock),
            Mode::Stack { key, .. } | Mode::Apps { key, .. } => self.apps.iter().position(|a| a.key == *key).and_then(|ai| self.slot_of(ai)),
            Mode::Peek { .. } => None,
        };
        if !matches!(mode, Mode::Peek { .. }) {
            let in_btn = btn_slot.and_then(|i| self.rects.get(i)).is_some_and(|r| {
                inside(self.pos.0 + r.x as i32, self.pos.1 + top as i32, r.w as i32, (self.bar.y + self.bar.h - top) as i32)
            });
            if in_panel || in_btn {
                if let Some(p) = self.panel.as_mut() {
                    p.away = None;
                }
                return;
            }
            let since = self.panel.as_mut().map(|p| *p.away.get_or_insert_with(Instant::now));
            if click || since.is_some_and(|t| t.elapsed().as_millis() > 250) {
                self.close_panel();
            }
            return;
        }
        if in_panel || in_dock {
            if let Some(p) = self.panel.as_mut() {
                p.away = None;
            }
            return;
        }
        let since = self.panel.as_mut().map(|p| *p.away.get_or_insert_with(Instant::now));
        if since.is_some_and(|t| t.elapsed().as_millis() > 350) {
            self.close_panel();
        }
    }

    pub(super) fn panel_hit(&self, x: f32, y: f32) -> Option<usize> {
        let p = self.panel.as_ref()?;
        if p.footer.is_some_and(|f| x >= f.x && x < f.x + f.w && y >= f.y && y < f.y + f.h) {
            return Some(usize::MAX);
        }
        p.cells.iter().position(|c| x >= c.x && x < c.x + c.w && y >= c.y && y < c.y + c.h)
    }

    /// Clique no painel: o que fazer (fora do empréstimo).
    pub(super) fn panel_click(&mut self, x: f32, y: f32, middle: bool) -> Option<Do> {
        let i = self.panel_hit(x, y)?;
        let p = self.panel.as_mut()?;
        let on_close = p.closes.get(i).is_some_and(|c| x >= c.x && x < c.x + c.w && y >= c.y && y < c.y + c.h);
        let cx = p.pos.0 + p.size.0 / 2;
        match p.mode.as_mut()? {
            Mode::Peek { wins, thumbs, .. } => {
                let (h, _, _) = *wins.get(i)?;
                if middle || on_close {
                    if let Some(t) = thumbs.get(i).copied().filter(|t| *t != 0) {
                        unsafe {
                            let _ = DwmUnregisterThumbnail(t);
                        }
                    }
                    wins.remove(i);
                    thumbs.remove(i);
                    if wins.is_empty() {
                        self.close_panel();
                    } else {
                        p.hover = None;
                        self.layout_panel(cx);
                        self.paint_panel();
                    }
                    return Some(Do::Close(h));
                }
                self.close_panel();
                Some(Do::Activate(h))
            }
            Mode::Stack { dir, files, .. } => {
                let target = if i == usize::MAX { dir.display().to_string() } else { files.get(i)?.0.display().to_string() };
                self.close_panel();
                Some(Do::Open(target))
            }
            Mode::Apps { items, .. } => {
                let (_, path, win) = items.get(i)?.clone();
                self.close_panel();
                Some(match win {
                    Some(h) => Do::Activate(h),
                    None => Do::Launch(path),
                })
            }
            Mode::Tray { apps, outs, ins } => {
                if i == usize::MAX {
                    self.close_panel();
                    return Some(Do::Tray);
                }
                // escolher saída de som ou microfone: troca e continua aberto
                if i >= apps.len() {
                    let k = i - apps.len();
                    let no = outs.len().min(8);
                    let (o, input) = if k < no { (outs.get(k)?.clone(), false) } else { (ins.get(k - no)?.clone(), true) };
                    let ok = if input { crate::audio::set_input(&o.id) } else { crate::audio::set_output(&o.id) };
                    if ok {
                        crate::log(&format!("dock: {} → {}", if input { "microfone" } else { "saída de som" }, o.name));
                    }
                    *outs = crate::audio::outputs();
                    *ins = crate::audio::inputs();
                    self.layout_panel(cx);
                    self.paint_panel();
                    return None;
                }
                let exe = apps.get(i)?.1.clone();
                self.close_panel();
                if is_own_exe(&exe) {
                    return Some(Do::IlhotaMenu);
                }
                // abrir de novo um app de bandeja mostra a janela dele
                Some(Do::Launch(pin_form(&exe)))
            }
            Mode::Calendar { events, .. } => {
                let link = events.get(i)?.link.clone();
                // só https: o link vem de texto de convite, não é confiável para ShellExecute
                if !link_https(&link) {
                    return None;
                }
                self.close_panel();
                Some(Do::Open(link))
            }
        }
    }
}

/// Link de reunião aceito para abrir: só `https://` sem espaços (o texto do convite não é confiável).
pub(super) fn link_https(s: &str) -> bool {
    s.starts_with("https://") && !s.chars().any(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use super::link_https;

    #[test]
    fn so_aceita_https_sem_espacos() {
        assert!(link_https("https://meet.google.com/abc-defg-hij"));
        assert!(!link_https(""));
        assert!(!link_https("http://zoom.us/j/1"));
        assert!(!link_https("file:///C:/x.exe"));
        assert!(!link_https("https://evil.example/zoom.us/j/1 x"));
    }
}
