//! A lista da dock: as posições (botões, fixados, abertos, divisórias), montar a lista
//! com as janelas abertas, relógio e lixeira, tela cheia, tamanho e lugar da janela, e
//! o que cada app mostra (capa, selos, câmera/microfone, CPU e memória, pilhas, progresso).

use super::*;
use std::sync::Mutex;
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

/// Lixeira e pastas das pilhas custam disco (e travam em pasta grande ou de rede): uma
/// thread de fundo olha a cada 3 s e a dock só lê o resultado.
pub(super) static BG_TRASH: AtomicBool = AtomicBool::new(false);
/// A dock pediu desde a última volta (tela cheia ou opção desligada: ninguém pede, a thread fica quieta).
static BG_WANT: AtomicBool = AtomicBool::new(false);
static BG_DIRS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static BG_NEWEST: std::sync::LazyLock<Mutex<std::collections::HashMap<String, Option<PathBuf>>>> = std::sync::LazyLock::new(Default::default);
/// Miniatura do topo de cada pilha, já pronta (HBITMAP como isize; `None` = sem ícone). A UI consome.
static BG_IMG: Mutex<Option<std::collections::HashMap<String, Option<isize>>>> = Mutex::new(None);
/// Tamanho do ícone da pilha (a UI avisa; a thread de fundo gera nesse tamanho).
static BG_PX: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(32);

/// A thread de fundo, para acordá-la quando a dock pede trabalho (ela dorme com `park` quando ninguém pede).
static BG_THREAD: std::sync::OnceLock<std::thread::Thread> = std::sync::OnceLock::new();

fn bg_acorda() {
    if let Some(t) = BG_THREAD.get() {
        t.unpark();
    }
}

fn bg_start() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let h = std::thread::Builder::new().name("dock-fundo".into()).spawn(|| {
            // o ícone do arquivo (SHCreateItemFromParsingName) precisa de COM nesta thread
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            loop {
                if !BG_WANT.swap(false, Ordering::Relaxed) {
                    // sem pedido nenhum: dorme de vez (sem acordar a cada 3 s) até `bg_acorda`
                    std::thread::park();
                    continue;
                }
                BG_TRASH.store(trash_has_items(), Ordering::Relaxed);
                let dirs = BG_DIRS.lock().unwrap().clone();
                for d in dirs {
                    let newest = recent_files(Path::new(&d), 1).into_iter().next().map(|f| f.0);
                    let antes = BG_NEWEST.lock().unwrap().get(&d).cloned();
                    if antes.as_ref() == Some(&newest) {
                        continue;
                    }
                    // imagem antes de anunciar o topo: quando a UI vê o topo novo, a imagem já está pronta
                    if let Some(f) = &newest {
                        let bmp = file_image(&f.display().to_string(), BG_PX.load(Ordering::Relaxed).max(32)).map(|b| b.0 as isize);
                        let k = format!("stacktop:{}", f.display());
                        BG_IMG.lock().unwrap().get_or_insert_with(Default::default).insert(k, bmp);
                    }
                    BG_NEWEST.lock().unwrap().insert(d, newest);
                }
                std::thread::sleep(std::time::Duration::from_secs(3));
            }
        });
        if let Ok(h) = h {
            let _ = BG_THREAD.set(h.thread().clone());
        }
    });
}

impl Dock {
    pub(super) fn metrics(&self) -> Metrics {
        Metrics::from(&self.cfg, self.scale).shrink(self.fit)
    }

    /// Posições da dock agora: (tipo, índice do app).
    pub(super) fn slots(&self) -> Vec<(Kind, Option<usize>)> {
        let mut v = Vec::new();
        if self.cfg.dock_launcher {
            v.push((Kind::Start, None));
        }
        if self.cfg.dock_files {
            v.push((Kind::Files, None));
        }
        let np = self.apps.iter().filter(|a| a.pinned).count();
        for i in 0..np {
            v.push((if self.apps[i].spacer() { Kind::Space } else { Kind::App }, Some(i)));
        }
        if self.apps.len() > np && (np > 0 || self.cfg.dock_launcher || self.cfg.dock_files) {
            v.push((Kind::Sep, None));
        }
        for i in np..self.apps.len() {
            v.push((Kind::App, Some(i)));
        }
        // lixeira, bandeja e relógio no fim
        let tail: Vec<Kind> = [(self.cfg.dock_trash, Kind::Trash), (self.cfg.dock_paginas, Kind::Paginas), (self.cfg.dock_papeis, Kind::Papeis), (self.cfg.dock_tasks, Kind::Tasks), (self.cfg.dock_tray, Kind::Tray), (self.cfg.dock_clock, Kind::Clock), (self.cfg.dock_desktop, Kind::Desktop)].into_iter().filter(|x| x.0).map(|x| x.1).collect();
        if !tail.is_empty() {
            if !v.is_empty() {
                v.push((Kind::Sep, None));
            }
            v.extend(tail.into_iter().map(|k| (k, None)));
        }
        v
    }

    pub(super) fn kinds(&self) -> Vec<Kind> {
        self.slots().into_iter().map(|s| s.0).collect()
    }

    /// Índice do app na posição `i` (None = botão ou divisória).
    pub(super) fn app_at(&self, i: usize) -> Option<usize> {
        self.slots().get(i).and_then(|s| s.1)
    }

    pub(super) fn slot_of(&self, ai: usize) -> Option<usize> {
        self.slots().iter().position(|s| s.1 == Some(ai))
    }

    pub(super) fn sep_appear(&self) -> f32 {
        let np = self.apps.iter().filter(|a| a.pinned).count();
        self.apps[np..].iter().map(|a| a.appear).fold(0.0f32, f32::max)
    }

    /// Tamanho com a lupa e a entrada de cada posição.
    pub(super) fn scales(&self) -> Vec<f32> {
        self.slots()
            .iter()
            .map(|(k, ai)| match (k, ai) {
                (Kind::Start, _) => self.start_cur,
                (Kind::Files, _) => self.files_cur,
                (Kind::Trash, _) => self.trash_cur,
                (Kind::Paginas | Kind::Papeis | Kind::Tasks, _) => dock::botao(*k).map_or(1.0, |i| self.botoes_cur[i]),
                (_, Some(i)) => self.apps[*i].cur * self.apps[*i].appear,
                _ => 1.0,
            })
            .collect()
    }

    /// Relógio: atualiza o texto. `true` se mudou.
    pub(super) fn tick_clock(&mut self) -> bool {
        if !self.cfg.dock_clock {
            return false;
        }
        let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
        let mut ps = windows::Win32::System::Power::SYSTEM_POWER_STATUS::default();
        let battery = (unsafe { windows::Win32::System::Power::GetSystemPowerStatus(&mut ps) }.is_ok() && ps.BatteryFlag != 128 && ps.BatteryFlag != 255 && ps.BatteryLifePercent <= 100).then_some(ps.BatteryLifePercent);
        let txt = clock_text(t.wHour, t.wMinute, t.wDayOfWeek, t.wDay, t.wMonth, battery);
        if txt != self.clock {
            self.clock = txt;
            return true;
        }
        false
    }

    /// Lixeira cheia/vazia (a thread de fundo olha; aqui só se lê). `true` se mudou.
    pub(super) fn check_trash(&mut self) -> bool {
        if !self.cfg.dock_trash {
            return false;
        }
        bg_start();
        BG_WANT.store(true, Ordering::Relaxed);
        bg_acorda();
        let full = BG_TRASH.load(Ordering::Relaxed);
        let changed = full != self.trash_full;
        self.trash_full = full;
        changed
    }

    /// Apps abertos de um membro de grupo (caminho ou nome).
    pub(super) fn member(&self, m: &str) -> Option<&App> {
        let k = norm(m);
        self.apps.iter().find(|a| a.group.is_empty() && !a.leaving && (a.key == k || norm(&a.path) == k || (!m.contains(['\\', '/']) && a.matches(m))))
    }

    /// Lê as janelas abertas e monta a lista. `true` se mudou.
    pub(super) fn refresh(&mut self) -> bool {
        let live = crate::layouts::live_windows();
        let own = unsafe { GetWindowThreadProcessId(self.main, None) };
        let fg = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
        let fresh = if self.ready { 0.0 } else { 1.0 };
        let carry = |mut a: App, old: Option<&App>| {
            match old {
                Some(o) => {
                    a.launched = o.launched;
                    a.attention = o.attention;
                    a.newest = o.newest.clone();
                    a.cpu = o.cpu;
                    a.ram = o.ram;
                    a.cur = o.cur;
                    a.appear = o.appear;
                }
                None => a.appear = fresh,
            }
            // disco só de tempos em tempos: stat em caminho de rede offline travaria a UI a cada tique
            if a.pinned {
                match old {
                    Some(o) if o.path == a.path && o.checado.is_some_and(|t| t.elapsed() < CHECA_PIN) => {
                        a.folder = o.folder;
                        a.existe = o.existe;
                        a.checado = o.checado;
                    }
                    _ => {
                        let p = Path::new(&a.path);
                        a.folder = p.is_dir();
                        a.existe = p.exists();
                        a.checado = Some(Instant::now());
                    }
                }
            }
            a
        };
        let mut list: Vec<App> = Vec::new();
        let mut spaces = 0;
        let mut heal = false;
        let files_button = self.cfg.dock_files && crate::explorer::OWN.load(Ordering::Relaxed);
        for p in pins(&self.cfg.dock_apps) {
            if p == "-" {
                let key = format!("spacer:{spaces}");
                spaces += 1;
                let old = self.apps.iter().find(|a| a.key == key);
                list.push(carry(App::new(key, "-".into(), String::new(), true), old));
                continue;
            }
            if let Some((name, items)) = folder_parse(&p) {
                let key = format!("folder:{}", name.to_lowercase());
                if list.iter().any(|a| a.key == key) {
                    continue;
                }
                let old = self.apps.iter().find(|a| a.key == key);
                let mut a = carry(App::new(key, p.clone(), name, true), old);
                a.group = items;
                list.push(a);
                continue;
            }
            let (form, target) = self.resolve_pin(&p);
            if form != p {
                heal = true;
            }
            let p = form;
            let key = if target.is_empty() { app_key(&p) } else { app_key(&target) };
            if list.iter().any(|a| a.key == key) {
                continue;
            }
            // com o explorador da Ilhota, o botão Arquivos já faz o papel do Explorer do Windows
            let src = if target.is_empty() { &p } else { &target };
            if files_button && Path::new(src).file_stem().is_some_and(|s| s.eq_ignore_ascii_case("explorer")) {
                continue;
            }
            let old = self.apps.iter().find(|a| a.key == key);
            let name = old.map(|o| o.name.clone()).unwrap_or_else(|| app_name(&p));
            let mut a = carry(App::new(key, p.clone(), name, true), old);
            if !target.is_empty() && !target.to_lowercase().starts_with("shell:") {
                a.exe = norm(&target);
            }
            list.push(a);
        }
        for (name, items) in groups(&self.cfg.dock_groups) {
            let key = format!("group:{}", name.to_lowercase());
            if list.iter().any(|a| a.key == key) {
                continue;
            }
            let old = self.apps.iter().find(|a| a.key == key);
            let mut g = carry(App::new(key, String::new(), name, true), old);
            g.group = items;
            list.push(g);
        }
        for l in live {
            if unsafe { GetWindowThreadProcessId(l.hwnd, None) } == own {
                continue;
            }
            let uwp = l.exe.to_lowercase().ends_with("\\applicationframehost.exe");
            // a Loja muda o título a cada navegação: a chave é a da janela (hwnd), não o título
            let key = if uwp {
                self.apps.iter().find(|a| a.key.starts_with("uwp:") && a.wins.contains(&l.hwnd)).map(|a| a.key.clone()).unwrap_or_else(|| format!("uwp:{}", l.title.to_lowercase()))
            } else {
                app_key(&l.exe)
            };
            let tb = title_count(&l.title);
            let hung = unsafe { IsHungAppWindow(l.hwnd).as_bool() };
            if let Some(a) = list.iter_mut().find(|a| a.key == key) {
                if !uwp {
                    a.exe = norm(&l.exe);
                    // fixado apontando para uma pasta velha: passa a apontar para o que está aberto
                    if a.pinned && !a.spacer() && !a.path.to_lowercase().starts_with("shell:") && !a.path.to_lowercase().ends_with(".lnk") && a.checado.is_some() && !a.existe {
                        a.path = pin_form(&l.exe);
                        // o caminho novo precisa ser checado no próximo refresh (o cache é do caminho antigo)
                        a.checado = None;
                        heal = true;
                    }
                }
                a.wins.push(l.hwnd);
                a.title_badge = a.title_badge.max(tb);
                a.hung |= hung;
                continue;
            }
            if !self.cfg.dock_running {
                continue;
            }
            let old = self.apps.iter().find(|a| a.key == key);
            let name = if uwp { l.title.clone() } else { old.map(|o| o.name.clone()).unwrap_or_else(|| app_name(&l.exe)) };
            let mut a = carry(App::new(key, if uwp { String::new() } else { l.exe.clone() }, name, false), old);
            if !uwp {
                a.exe = norm(&l.exe);
            }
            a.wins.push(l.hwnd);
            a.title_badge = tb;
            a.hung = hung;
            list.push(a);
        }
        // quem saiu encolhe no lugar antes de sumir
        for o in &self.apps {
            if o.appear > 0.01 && !list.iter().any(|a| a.key == o.key) {
                let mut g = App::new(o.key.clone(), o.path.clone(), o.name.clone(), o.pinned);
                g.folder = o.folder;
                g.existe = o.existe;
                g.checado = o.checado;
                g.group = o.group.clone();
                g.cur = o.cur;
                g.appear = o.appear;
                g.leaving = true;
                list.push(g);
            }
        }
        // ordem: fixados primeiro (na ordem da config quando ela mudou por fora), depois os abertos na ordem de antes
        let old_pos = |k: &str| self.apps.iter().position(|a| a.key == k).unwrap_or(usize::MAX);
        let reorder = self.reorder;
        let cfg_keys: Vec<String> = list.iter().filter(|a| a.pinned && !a.leaving).map(|a| a.key.clone()).collect();
        list.sort_by_key(|a| {
            let pos = if a.pinned && reorder { cfg_keys.iter().position(|k| *k == a.key).unwrap_or(usize::MAX) } else { old_pos(&a.key) };
            (!a.pinned, pos)
        });
        self.reorder = false;
        for a in list.iter_mut() {
            if !a.wins.is_empty() {
                a.launched = None;
            }
            if a.launched.is_some_and(|t| t.elapsed().as_secs_f32() > 8.0) {
                a.launched = None;
            }
            a.focused = !a.wins.is_empty() && a.wins.contains(&fg);
            if a.focused {
                a.attention = None;
            }
        }
        let changed = list.len() != self.apps.len() || list.iter().zip(&self.apps).any(|(a, b)| a.key != b.key || a.wins.len() != b.wins.len() || a.name != b.name || a.leaving != b.leaving || a.focused != b.focused || a.pinned != b.pinned || a.title_badge != b.title_badge || a.hung != b.hung);
        let anim = list.iter().any(|a| a.appear < 1.0 || a.leaving);
        self.apps = list;
        self.drag_idx();
        if heal && self.ready {
            crate::log("dock: fixados com caminho velho consertados");
            self.save_pins();
        }
        if anim {
            self.kick();
        }
        changed
    }

    /// Fixado da config → (forma guardada, destino do atalho). Loja: guarda pelo id do pacote;
    /// pasta de versão que sumiu: acha a nova. Lembra por um tempo: ler o .lnk e olhar o disco
    /// a cada tique, para cada fixado, era trabalho à toa (quase nunca muda).
    fn resolve_pin(&mut self, p: &str) -> (String, String) {
        if let Some((t, form, target)) = self.pin_cache.get(p) {
            if t.elapsed().as_secs() < PIN_TTL_SECS {
                return (form.clone(), target.clone());
            }
        }
        let form = match pin_form(p) {
            f if f != p => f,
            _ => repair_path(p).unwrap_or_else(|| p.to_string()),
        };
        let target = if form.to_lowercase().ends_with(".lnk") { lnk_target(&form).unwrap_or_default() } else { form.clone() };
        // fixados que saíram da lista não ficam guardados para sempre
        self.pin_cache.retain(|_, v| v.0.elapsed().as_secs() < PIN_TTL_SECS);
        self.pin_cache.insert(p.to_string(), (Instant::now(), form.clone(), target.clone()));
        (form, target)
    }

    /// Tela cheia (jogo, vídeo) na frente? Barato (só a janela da frente): roda até com a dock
    /// escondida, para ela voltar logo. Some/volta e liga/desliga os timers. `true` se mudou.
    pub(super) fn update_fullscreen(&mut self) -> bool {
        let fs = unsafe {
            // foco na outra tela não tira a tela cheia desta (vídeo continua rodando aqui)
            let fgw = deciding_window(&self.mon);
            let mut cls = [0u16; 32];
            let n = GetClassNameW(fgw, &mut cls);
            let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
            let mut rc = RECT::default();
            !fgw.is_invalid() && fgw != self.hwnd && !["Progman", "WorkerW", "Shell_TrayWnd"].contains(&cls.as_str()) && GetWindowRect(fgw, &mut rc).is_ok() && covers_monitor(&rc, &self.mon)
        };
        if fs == self.fullscreen {
            return false;
        }
        self.fullscreen = fs;
        unsafe {
            let _ = ShowWindow(self.hwnd, if fs { SW_HIDE } else { SW_SHOWNOACTIVATE });
            if fs {
                // escondida: nada de borda, animação nem vidro (o vidro é outra janela, some junto)
                let _ = KillTimer(self.hwnd, T_EDGE);
                let _ = KillTimer(self.hwnd, T_PEEK);
                let _ = KillTimer(self.hwnd, T_ANIM);
                self.anim = false;
                if !self.blur.is_invalid() {
                    let _ = ShowWindow(self.blur, SW_HIDE);
                }
            } else {
                SetTimer(self.hwnd, T_EDGE, 120, None);
            }
        }
        if fs {
            self.close_panel();
        }
        // o vidro se reposiciona no próximo desenho
        self.blur_rect = (-1, 0, 0, 0);
        self.update_spin();
        if !fs {
            // relógio, lixeira e pilhas pararam na tela cheia: volta já com tudo em dia
            let _ = self.tick_clock() | self.check_trash() | self.update_stacks();
            // o que ficou parado enquanto escondida (apps entrando, esconder sozinha) anda de novo
            self.kick();
        }
        true
    }

    pub(super) fn hidden_drop(&self) -> f32 {
        let m = self.metrics();
        m.bar_h() + m.margin + 16.0 * self.scale
    }

    /// Tamanho e lugar da janela (e o espaço reservado embaixo).
    pub(super) fn place(&mut self) {
        unsafe {
            let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
            let _ = GetMonitorInfoW(mon, &mut mi);
            self.mon = mi.rcMonitor;
            // muitos ícones: encolhe para caber (com folga para a lupa)
            let base = Metrics::from(&self.cfg, self.scale);
            let kinds = self.kinds();
            let full_w = dock::layout(&kinds, &vec![1.0; kinds.len()], &base, 0.0, 0.0).1.w + base.icon * (base.mag - 1.0) * 2.0;
            let room = (mi.rcMonitor.right - mi.rcMonitor.left) as f32 - 24.0 * self.scale;
            let fit = if full_w > room { (room / full_w).max(0.4) } else { 1.0 };
            if (fit - self.fit).abs() > 0.002 {
                self.fit = fit;
                self.tried.retain(|k| !k.starts_with("dock:trash"));
            }
            let m = self.metrics();
            let reserve = self.cfg.dock_reserve && !self.cfg.dock_autohide;
            if reserve {
                let mut abd = appbar_data(self.hwnd);
                if !self.appbar {
                    SHAppBarMessage(ABM_NEW, &mut abd);
                    self.appbar = true;
                }
                let band = (m.bar_h() + m.margin * 2.0).ceil() as i32;
                abd.rc = RECT { left: mi.rcMonitor.left, right: mi.rcMonitor.right, bottom: mi.rcMonitor.bottom, top: mi.rcMonitor.bottom - band };
                SHAppBarMessage(ABM_QUERYPOS, &mut abd);
                abd.rc.top = abd.rc.bottom - band;
                SHAppBarMessage(ABM_SETPOS, &mut abd);
                self.floor = abd.rc.bottom;
            } else {
                if self.appbar {
                    let mut abd = appbar_data(self.hwnd);
                    SHAppBarMessage(ABM_REMOVE, &mut abd);
                    self.appbar = false;
                }
                self.floor = mi.rcWork.bottom;
            }
            let mw = mi.rcMonitor.right - mi.rcMonitor.left;
            let kinds = self.kinds();
            let w = (m.window_w(&kinds).ceil() as i32).min(mw).max(50);
            let h = m.window_h().ceil() as i32;
            let unmag: f32 = dock::layout(&kinds, &vec![1.0; kinds.len()], &m, 0.0, 0.0).1.w;
            let side = (m.margin.max(8.0 * self.scale)) as i32;
            let x = match self.cfg.dock_align.as_str() {
                "left" | "esquerda" => mi.rcMonitor.left + side - (w - unmag as i32) / 2,
                "right" | "direita" => mi.rcMonitor.right - side - unmag as i32 - (w - unmag as i32) / 2,
                _ => mi.rcMonitor.left + (mw - w) / 2,
            };
            let y = self.floor - h;
            if (w, h) != self.size {
                let _ = self.r.resize(w, h);
                self.size = (w, h);
            }
            self.pos = (x, y);
            let _ = SetWindowPos(self.hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        }
    }

    /// Capa do app de música (se este app é o que está tocando).
    pub(super) fn cover_for(&self, a: &App) -> Option<f32> {
        let m = self.media.as_ref()?;
        // navegador tocando vídeo não vira disco
        (self.cfg.dock_cover && m.art.is_some() && !a.leaving && !BROWSERS.contains(&a.stem().as_str()) && a.matches(&m.app)).then_some(self.spin)
    }

    pub(super) fn badge_for(&self, a: &App) -> u32 {
        if !self.cfg.dock_badges || a.leaving {
            return 0;
        }
        let n: u32 = self.status.badges.iter().filter(|(app, _)| a.matches(app)).map(|(_, n)| *n).sum();
        n.max(a.title_badge)
    }

    /// Câmera (2) / microfone (1) em uso por este app.
    pub(super) fn privacy_for(&self, a: &App) -> u8 {
        if a.leaving || a.spacer() {
            return 0;
        }
        let mut v = 0;
        if self.status.cam.iter().any(|x| a.matches(x)) {
            v |= 2;
        }
        if self.status.mic.iter().any(|x| a.matches(x)) {
            v |= 1;
        }
        v
    }

    /// CPU e memória de cada app (a cada 3 s, somando os processos com o mesmo exe).
    /// A foto de todos os processos custa; 3 s ainda acompanha bem a barrinha.
    pub(super) fn sample_load(&mut self) -> bool {
        use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
        use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        if !self.cfg.dock_load {
            let any = self.apps.iter().any(|a| a.cpu > 0.0 || a.ram > 0);
            for a in self.apps.iter_mut() {
                a.cpu = 0.0;
                a.ram = 0;
            }
            return any;
        }
        let wall = match self.load_at {
            Some(t) if t.elapsed().as_secs_f32() < 2.9 => return false,
            Some(t) => t.elapsed().as_secs_f32(),
            None => 0.0,
        };
        self.load_at = Some(Instant::now());
        // exes que interessam: os apps abertos
        let wanted: HashSet<String> = self.apps.iter().filter(|a| !a.wins.is_empty() && !a.exe.is_empty()).filter_map(|a| Path::new(&a.exe).file_name().map(|f| f.to_string_lossy().to_string())).collect();
        let mut per: std::collections::HashMap<String, (u64, u64)> = std::collections::HashMap::new();
        let mut now_times = std::collections::HashMap::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
                let exe = String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase();
                if wanted.contains(&exe) {
                    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                        let (mut c, mut x, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
                        let mut used = 0u64;
                        if GetProcessTimes(h, &mut c, &mut x, &mut k, &mut u).is_ok() {
                            let t = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
                            let total = t(k) + t(u);
                            if let Some(prev) = self.cpu_prev.get(&e.th32ProcessID) {
                                used = total.saturating_sub(*prev);
                            }
                            now_times.insert(e.th32ProcessID, total);
                        }
                        let mut mc = PROCESS_MEMORY_COUNTERS { cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
                        let mem = if GetProcessMemoryInfo(h, &mut mc, mc.cb).is_ok() { mc.WorkingSetSize as u64 } else { 0 };
                        let _ = CloseHandle(h);
                        let slot = per.entry(exe).or_default();
                        slot.0 += used;
                        slot.1 += mem;
                    }
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        self.cpu_prev = now_times;
        let ncpu = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) as f32;
        let mut changed = false;
        for a in self.apps.iter_mut() {
            let exe = Path::new(&a.exe).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let (cpu, ram) = match per.get(&exe).filter(|_| !a.wins.is_empty()) {
                // 100 ns → s, dividido pelo tempo e pelos núcleos
                Some((used, mem)) if wall > 0.0 => ((*used as f32 / 1e7 / wall / ncpu).min(1.0), (*mem / 1_048_576) as u32),
                Some((_, mem)) => (a.cpu, (*mem / 1_048_576) as u32),
                None => (0.0, 0),
            };
            let before = a.load();
            a.cpu = cpu;
            a.ram = ram;
            changed |= (a.load() - before).abs() > 0.02 || (before > 0.0) != (a.load() > 0.0);
        }
        changed
    }

    /// Pilhas: o arquivo mais novo de cada pasta (a thread de fundo varre) e a miniatura dele.
    pub(super) fn update_stacks(&mut self) -> bool {
        let dirs: Vec<String> = self.apps.iter().filter(|a| a.folder && !a.leaving).map(|a| a.path.clone()).collect();
        if dirs.is_empty() {
            return false;
        }
        bg_start();
        BG_WANT.store(true, Ordering::Relaxed);
        bg_acorda();
        *BG_DIRS.lock().unwrap() = dirs;
        let px = (self.metrics().icon * 0.7).ceil() as i32;
        BG_PX.store(px, Ordering::Relaxed);
        let mut changed = false;
        for i in 0..self.apps.len() {
            if !self.apps[i].folder || self.apps[i].leaving {
                continue;
            }
            // ainda não varreu esta pasta: espera (não apaga o que já tinha)
            let Some(newest) = BG_NEWEST.lock().unwrap().get(&self.apps[i].path).cloned() else { continue };
            if newest != self.apps[i].newest {
                // o topo antigo saiu: solta a imagem dele (senão cresce para sempre), se outra pilha não usa
                if let Some(old) = self.apps[i].newest.clone() {
                    if !self.apps.iter().enumerate().any(|(j, b)| j != i && b.newest.as_ref() == Some(&old)) {
                        self.r.remove_image(&format!("stacktop:{}", old.display()));
                    }
                }
                if let Some(f) = &newest {
                    let k = format!("stacktop:{}", f.display());
                    let pronta = BG_IMG.lock().unwrap().get_or_insert_with(Default::default).remove(&k);
                    match pronta {
                        Some(Some(h)) if !self.r.has_image(&k) => {
                            self.r.add_hbitmap(&k, HBITMAP(h as *mut std::ffi::c_void));
                        }
                        Some(Some(h)) => unsafe {
                            let _ = DeleteObject(HBITMAP(h as *mut std::ffi::c_void));
                        },
                        Some(None) if !self.r.has_image(&k) => self.r.add_marker(&k),
                        // pronta já foi usada (a dock foi recriada e perdeu as imagens): pede de novo à thread de fundo
                        None if !self.r.has_image(&k) => {
                            BG_NEWEST.lock().unwrap().remove(&self.apps[i].path);
                            continue;
                        }
                        _ => {}
                    }
                }
                self.apps[i].newest = newest;
                changed = true;
            }
        }
        changed
    }

    pub(super) fn progress_for(&self, a: &App) -> Option<Option<f32>> {
        if !self.cfg.dock_progress || a.leaving {
            return None;
        }
        let stem = a.stem();
        for (needles, f) in &self.status.progress {
            // o primeiro da lista que existe na dock leva a barra
            let Some(first) = needles.iter().find(|n| self.apps.iter().any(|x| !x.leaving && (x.key == **n || x.stem() == **n))) else { continue };
            if a.key == *first || stem == *first {
                return Some(*f);
            }
        }
        None
    }
}
