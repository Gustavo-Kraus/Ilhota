//! A lista da dock: fixados da config, janelas abertas, grupos, e as contas de lugar e tamanho.

use super::*;

/// Fixado da config → app (sem janelas). "firefox.desktop", "/pasta", "/x/y.desktop" ou "/programa".
pub(super) fn resolver(pin: &str) -> App {
    let igual = |p: &Programa| {
        let mut a = App::new(p.id.to_lowercase(), pin.into(), p.nome.clone(), true);
        a.prog = Some(Arc::new(p.clone()));
        a
    };
    let p = Path::new(pin);
    if !p.is_absolute() {
        let id = pin.trim_end_matches(".desktop");
        let l = programas::todos();
        return match l.iter().find(|x| x.id.eq_ignore_ascii_case(id)).cloned().or_else(|| programas::da_janela(id)) {
            Some(x) => igual(&x),
            None => App::new(id.to_lowercase(), pin.into(), id.rsplit('.').next().unwrap_or(id).into(), true),
        };
    }
    let nome = p.file_name().map_or_else(|| pin.to_string(), |n| n.to_string_lossy().into_owned());
    if p.is_dir() {
        let mut a = App::new(folder_key(p), pin.into(), nome, true);
        a.folder = true;
        return a;
    }
    if let Some(x) = programas::todos().iter().find(|x| x.arquivo == p) {
        return igual(x);
    }
    let base = p.file_stem().map_or_else(|| nome.clone(), |n| n.to_string_lossy().into_owned());
    let mut a = App::new(base.to_lowercase(), pin.into(), base.clone(), true);
    if p.is_file() && p.extension().is_none_or(|e| e != "desktop") {
        // programa solto: o caminho vai entre aspas, como a linha Exec manda
        let exec = format!("\"{}\"", pin.replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%"));
        a.prog = Some(Arc::new(Programa { id: base.clone(), arquivo: p.into(), nome: base.clone(), icone: base.to_lowercase(), exec, ..Default::default() }));
    }
    a
}

/// Os dois fixados são o mesmo app ou pasta?
pub(super) fn mesma_coisa(a: &str, b: &str) -> bool {
    a == b || (a != "-" && b != "-" && !a.starts_with('@') && !b.starts_with('@') && resolver(a).key == resolver(b).key)
}

/// Como fixar uma janela sem `.desktop`: pelo executável, se ele for mesmo o programa
/// (fixar o "python3" de um script abriria outra coisa).
fn pin_do_exe(app_id: &str, pid: u32) -> String {
    let Some(exe) = sistema::exe_de(pid) else { return String::new() };
    let igual = exe.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(app_id));
    if igual && exe.is_file() && !exe.to_string_lossy().contains(['|', '>', '\n']) { exe.to_string_lossy().into_owned() } else { String::new() }
}

/// Janela principal de `id` (um diálogo conta como a janela que o abriu).
pub(super) fn raiz(l: &[Aberta], mut id: u32) -> u32 {
    // o limite evita rodar para sempre se dois programas malucos se disserem mãe um do outro
    for _ in 0..8 {
        match l.iter().find(|j| j.id == id) {
            Some(j) if j.mae != 0 && l.iter().any(|m| m.id == j.mae) => id = j.mae,
            _ => break,
        }
    }
    id
}

/// Tem tela cheia mandando em `tela` (retângulo lógico)? A janela em foco decide; com o foco
/// em outro monitor, um vídeo em tela cheia aqui continua valendo.
/// shortcut: não olha em que área de trabalho virtual ela está; pedir ao protocolo se confundir.
pub(super) fn cheia_em(l: &[Aberta], tela: Rect) -> bool {
    let aqui = |j: &Aberta| tela.contains(j.geo.0 as f32 + j.geo.2 as f32 / 2.0, j.geo.1 as f32 + j.geo.3 as f32 / 2.0);
    match l.iter().find(|j| j.ativa()) {
        Some(a) if aqui(a) => a.tela_cheia(),
        Some(_) => l.iter().any(|j| j.tela_cheia() && !j.minimizada() && aqui(j)),
        None => false,
    }
}

impl Dock {
    pub(super) fn metrics(&self, s: f32) -> Metrics {
        Metrics::from(&self.cfg, s).shrink(self.fit)
    }

    /// Posições da dock agora: (tipo, índice do app).
    pub(super) fn slots(&self) -> Vec<(Kind, Option<usize>)> {
        let c = &self.cfg;
        let mut v = Vec::new();
        if c.dock_launcher {
            v.push((Kind::Start, None));
        }
        if c.dock_files {
            v.push((Kind::Files, None));
        }
        let np = self.apps.iter().filter(|a| a.pinned).count();
        for i in 0..np {
            v.push((if self.apps[i].spacer() { Kind::Space } else { Kind::App }, Some(i)));
        }
        if self.apps.len() > np && !v.is_empty() {
            v.push((Kind::Sep, None));
        }
        v.extend((np..self.apps.len()).map(|i| (Kind::App, Some(i))));
        let fim = [(c.dock_trash, Kind::Trash), (c.dock_paginas, Kind::Paginas), (c.dock_tasks, Kind::Tasks), (c.dock_tray, Kind::Tray), (c.dock_battery && self.bateria.is_some(), Kind::Battery), (c.dock_clock, Kind::Clock), (c.dock_desktop, Kind::Desktop)];
        if !v.is_empty() && fim.iter().any(|x| x.0) {
            v.push((Kind::Sep, None));
        }
        v.extend(fim.into_iter().filter(|x| x.0).map(|x| (x.1, None)));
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
        self.apps.iter().filter(|a| !a.pinned).map(|a| a.appear).fold(0.0, f32::max)
    }

    /// Tamanho com a lupa e a entrada de cada posição.
    pub(super) fn scales(&self) -> Vec<f32> {
        self.slots()
            .iter()
            .map(|s| match s {
                (Kind::Start, _) => self.start_cur,
                (Kind::Files, _) => self.files_cur,
                (Kind::Trash, _) => self.trash_cur,
                (Kind::Paginas | Kind::Papeis | Kind::Tasks, _) => dock::botao(s.0).map_or(1.0, |i| self.botoes_cur[i]),
                (_, Some(i)) => self.apps[*i].cur * self.apps[*i].appear,
                _ => 1.0,
            })
            .collect()
    }

    /// Largura da barra parada, com as medidas `m`.
    fn largura(&self, m: &Metrics) -> f32 {
        let k = self.kinds();
        dock::layout(&k, &vec![1.0; k.len()], m, 0.0, 0.0).1.w
    }

    /// Meio da barra, conforme o alinhamento.
    pub(super) fn centro(&self, cx: &Cx) -> f32 {
        let m = self.metrics(cx.s);
        let beira = m.margin.max(8.0 * cx.s) + self.largura(&m) / 2.0;
        match self.cfg.dock_align.as_str() {
            "left" | "esquerda" => beira,
            "right" | "direita" => cx.w - beira,
            _ => cx.w / 2.0,
        }
    }

    /// Altura da camada, espaço reservado embaixo e o encolher para caber na tela.
    pub(super) fn place(&mut self, cx: &mut Cx) {
        let base = Metrics::from(&self.cfg, cx.s);
        let cheia = self.largura(&base) + base.icon * (base.mag - 1.0) * 2.0;
        let cabe = (if cx.tela.w > 0.0 { cx.tela.w * cx.s } else { cx.w }) - 24.0 * cx.s;
        let fit = if cheia > cabe && cabe > 0.0 { (cabe / cheia).max(0.4) } else { 1.0 };
        if (fit - self.fit).abs() > 0.002 {
            self.fit = fit;
        }
        let m = self.metrics(cx.s);
        let alt = (m.window_h() / cx.s).ceil() as u32;
        if alt != self.altura {
            self.altura = alt;
            cx.tamanho(0, alt);
        }
        let reserva = if self.cfg.dock_reserve && !self.cfg.dock_autohide { ((m.bar_h() + m.margin * 2.0) / cx.s).ceil() as i32 } else { 0 };
        if reserva != self.reserva {
            self.reserva = reserva;
            cx.reserva(reserva);
        }
    }

    pub(super) fn aberta(&self, id: u32) -> Option<&Aberta> {
        self.abertas.iter().find(|j| j.id == id)
    }

    /// Janela em foco (a principal dela).
    pub(super) fn ativa(&self) -> Option<u32> {
        self.abertas.iter().find(|j| j.ativa()).map(|j| raiz(&self.abertas, j.id))
    }

    pub(super) fn tem_tela_cheia(&self, cx: &Cx) -> bool {
        cheia_em(&self.abertas, cx.tela)
    }

    /// App da dock que é o membro `m` de um grupo (fixado ou nome solto).
    pub(super) fn member(&self, m: &str) -> Option<&App> {
        let k = m.trim_end_matches(".desktop").to_lowercase();
        self.apps.iter().find(|a| a.group.is_empty() && !a.leaving && !a.spacer() && (a.key == k || a.path == m || (!m.contains(['/', '.']) && a.matches(m))))
    }

    /// Foco do relógio rodando (não pausa nem parado).
    pub(super) fn focusing(&self) -> bool {
        self.timer.as_ref().is_some_and(|t| t.1 == "foco")
    }

    /// Esconde sozinha: a opção ou o foco (com a opção dele ligada).
    pub(super) fn autohide(&self) -> bool {
        self.cfg.dock_autohide || (self.cfg.dock_focus_hide && self.focusing())
    }

    /// Monta a lista a partir da config e das janelas abertas. `true` se mudou.
    pub(super) fn refresh(&mut self) -> bool {
        let novo = if self.ready { 0.0 } else { 1.0 };
        // o que continua leva o estado da animação
        let leva = |mut a: App, old: Option<&App>| {
            match old {
                Some(o) => {
                    (a.launched, a.attention, a.pedia) = (o.launched, o.attention, o.pedia);
                    (a.cpu, a.ram, a.exe) = (o.cpu, o.ram, o.exe.clone());
                    (a.cur, a.appear) = (o.cur, o.appear);
                    a.newest = o.newest.clone();
                }
                None => a.appear = novo,
            }
            a
        };
        let velho = |k: &str| self.apps.iter().find(|a| a.key == k);
        let mut list: Vec<App> = Vec::new();
        for p in pins(&self.cfg.dock_apps) {
            let a = if p == "-" {
                App::new(format!("spacer:{}", list.iter().filter(|a| a.spacer()).count()), p, String::new(), true)
            } else if let Some((nome, itens)) = folder_parse(&p) {
                let mut a = App::new(format!("folder:{}", nome.to_lowercase()), p, nome, true);
                a.group = itens;
                a
            } else if let Some(o) = self.apps.iter().find(|a| a.pinned && !a.leaving && a.path == p && (a.prog.is_some() || a.folder)) {
                // já resolvido: não olha o disco a cada aviso do KWin
                let mut a = App::new(o.key.clone(), p, o.name.clone(), true);
                (a.prog, a.folder) = (o.prog.clone(), o.folder);
                a
            } else {
                resolver(&p)
            };
            if !list.iter().any(|x| x.key == a.key) {
                let o = velho(&a.key);
                list.push(leva(a, o));
            }
        }
        for (nome, itens) in groups(&self.cfg.dock_groups) {
            let key = format!("group:{}", nome.to_lowercase());
            if !list.iter().any(|a| a.key == key) {
                let mut g = App::new(key, String::new(), nome, true);
                g.group = itens;
                let o = velho(&g.key);
                list.push(leva(g, o));
            }
        }
        let (abertas, eu, ativa) = (self.abertas.clone(), std::process::id(), self.ativa());
        for j in abertas.iter() {
            if j.pid == eu || j.fora_da_barra() || raiz(&abertas, j.id) != j.id {
                continue;
            }
            let (key, prog) = match self.conhecidos.get(&j.app_id) {
                Some(x) => x.clone(),
                None => {
                    let p = programas::da_janela(&j.app_id).map(Arc::new);
                    let x = (p.as_ref().map_or_else(|| if j.app_id.is_empty() { format!("janela:{}", j.id) } else { j.app_id.to_lowercase() }, |p| p.id.to_lowercase()), p);
                    if x.1.is_some() {
                        self.conhecidos.insert(j.app_id.clone(), x.clone());
                    }
                    x
                }
            };
            let i = match list.iter().position(|a| a.key == key) {
                Some(i) => i,
                None if !self.cfg.dock_running => continue,
                None => {
                    let nome = prog.as_ref().map(|p| p.nome.clone()).or_else(|| Some(j.app_id.rsplit('.').next().unwrap_or("").to_string()).filter(|n| !n.is_empty())).unwrap_or_else(|| j.titulo.clone());
                    let o = self.apps.iter().find(|a| a.key == key);
                    let caminho = match (&prog, o) {
                        (Some(p), _) => format!("{}.desktop", p.id),
                        (None, Some(o)) => o.path.clone(),
                        (None, None) => pin_do_exe(&j.app_id, j.pid),
                    };
                    let mut a = App::new(key, caminho, nome, false);
                    a.prog = prog;
                    a.icone = j.icone.clone();
                    list.push(leva(a, o));
                    list.len() - 1
                }
            };
            let a = &mut list[i];
            a.wins.push(j.id);
            a.title_badge = a.title_badge.max(title_count(&j.titulo));
        }
        // quem saiu encolhe no lugar antes de sumir
        for o in self.apps.iter().filter(|o| o.appear > 0.01 && !o.spacer()) {
            if !list.iter().any(|a| a.key == o.key) {
                let mut g = App::new(o.key.clone(), o.path.clone(), o.name.clone(), o.pinned);
                (g.prog, g.icone, g.folder, g.group) = (o.prog.clone(), o.icone.clone(), o.folder, o.group.clone());
                (g.cur, g.appear, g.leaving) = (o.cur, o.appear, true);
                list.push(g);
            }
        }
        // fixados primeiro (na ordem da config quando ela mudou por fora), depois os abertos na ordem de antes
        let da_config: Vec<String> = list.iter().filter(|a| a.pinned && !a.leaving).map(|a| a.key.clone()).collect();
        let de_antes: Vec<String> = self.apps.iter().map(|a| a.key.clone()).collect();
        let reorder = std::mem::take(&mut self.reorder);
        list.sort_by_key(|a| (!a.pinned, if a.pinned && reorder { &da_config } else { &de_antes }.iter().position(|k| *k == a.key).unwrap_or(usize::MAX)));
        for a in list.iter_mut() {
            if !a.wins.is_empty() || a.launched.is_some_and(|t| t.elapsed().as_secs_f32() > 8.0) {
                a.launched = None;
            }
            a.focused = ativa.is_some_and(|w| a.wins.contains(&w));
            let pede = abertas.iter().any(|j| j.pede_atencao() && a.wins.contains(&raiz(&abertas, j.id)));
            if a.focused {
                a.attention = None;
            } else if pede && !a.pedia {
                a.attention = Some(Instant::now());
            }
            a.pedia = pede;
        }
        let igual = |a: &App, b: &App| a.key == b.key && a.wins == b.wins && a.name == b.name && a.leaving == b.leaving && a.focused == b.focused && a.pinned == b.pinned && a.title_badge == b.title_badge;
        let mudou = list.len() != self.apps.len() || !list.iter().zip(&self.apps).all(|(a, b)| igual(a, b));
        self.apps = list;
        self.drag_idx(); // o app arrastado pode ter fechado
        mudou
    }

    // ---------- fixados ----------

    /// Fixados na ordem da dock, na forma que vai para a config.
    fn pins_now(&self) -> Vec<String> {
        self.apps.iter().filter(|a| a.pinned && !a.leaving && !a.path.is_empty()).map(|a| a.path.clone()).collect()
    }

    pub(super) fn save_pins(&mut self, cx: &mut Cx) {
        self.gravar_pins(self.pins_now().join("|"), cx);
    }

    pub(super) fn gravar_pins(&mut self, lista: String, cx: &mut Cx) {
        if lista != self.cfg.dock_apps {
            self.cfg.dock_apps = lista;
            self.gravar("dock_apps", cx);
        }
    }

    /// Junta o app `from` no `to`: vira pasta (ou entra na pasta que já existe).
    pub(super) fn merge_apps(&mut self, from: usize, to: usize, cx: &mut Cx) {
        let (f, t) = (self.apps[from].path.clone(), self.apps[to].path.clone());
        let nova = match folder_parse(&t) {
            Some((nome, mut itens)) => {
                if !itens.contains(&f) {
                    itens.push(f.clone());
                }
                folder_pin(&nome, &itens)
            }
            None => {
                let nome = (1..).map(|n| if n == 1 { "Pasta".to_string() } else { format!("Pasta {n}") }).find(|n| !self.apps.iter().any(|a| a.appfolder() && a.name == *n)).unwrap_or_default();
                folder_pin(&nome, &[t.clone(), f.clone()])
            }
        };
        let l: Vec<String> = self.pins_now().into_iter().filter(|p| *p != f).map(|p| if p == t { nova.clone() } else { p }).collect();
        self.gravar_pins(l.join("|"), cx);
    }

    /// Tira um app da pasta (volta a ser fixado logo depois dela); com 1 só, a pasta some.
    pub(super) fn folder_remove(&mut self, key: &str, membro: &str, cx: &mut Cx) {
        let Some(pasta) = self.apps.iter().find(|a| a.key == key).map(|a| a.path.clone()) else { return };
        let l = tirar_da_pasta(self.pins_now(), &pasta, membro);
        self.gravar_pins(l.join("|"), cx);
    }

    /// Desfaz a pasta: os apps voltam para a dock no lugar dela.
    pub(super) fn folder_dissolve(&mut self, key: &str, cx: &mut Cx) {
        let Some((pasta, itens)) = self.apps.iter().find(|a| a.key == key).map(|a| (a.path.clone(), a.group.clone())) else { return };
        let l: Vec<String> = self.pins_now().into_iter().flat_map(|p| if p == pasta { itens.clone() } else { vec![p] }).collect();
        self.gravar_pins(l.join("|"), cx);
    }

    // ---------- enfeites de cada app ----------

    /// Capa do app de música (navegador tocando vídeo não vira disco).
    pub(super) fn cover_for(&self, a: &App) -> Option<f32> {
        let m = self.media.as_ref()?;
        (self.cfg.dock_cover && m.art.is_some() && !a.leaving && !a.navegador() && a.matches(&m.app)).then_some(self.spin)
    }

    pub(super) fn badge_for(&self, a: &App) -> u32 {
        if !self.cfg.dock_badges || a.leaving {
            return 0;
        }
        let n: u32 = self.status.badges.iter().filter(|(app, _)| a.matches(app)).map(|(_, n)| *n).sum();
        n.max(a.title_badge).max(self.anuncios.get(&a.key).map_or(0, |x| x.conta))
    }

    /// Câmera (2) / microfone (1) em uso por este app.
    pub(super) fn privacy_for(&self, a: &App) -> u8 {
        let usa = |l: &[String]| !a.leaving && l.iter().any(|x| a.matches(x));
        usa(&self.status.cam) as u8 * 2 + usa(&self.status.mic) as u8
    }

    pub(super) fn progress_for(&self, a: &App) -> Option<Option<f32>> {
        if !self.cfg.dock_progress || a.leaving {
            return None;
        }
        if let Some(f) = self.anuncios.get(&a.key).and_then(|x| x.progresso) {
            return Some(Some(f.clamp(0.0, 1.0)));
        }
        let e = |a: &App, n: &str| a.key == n || a.alvo().stem == n;
        // o primeiro da lista que existe na dock leva a barra
        self.status.progress.iter().find_map(|(quem, f)| {
            let n = quem.iter().find(|n| self.apps.iter().any(|x| !x.leaving && e(x, n)))?;
            e(a, n).then_some(*f)
        })
    }

    /// CPU e memória de cada app aberto. `true` se algum anel mudou.
    pub(super) fn sample_load(&mut self) -> bool {
        let abertas = self.abertas.clone();
        for a in self.apps.iter_mut() {
            a.exe = a.wins.first().and_then(|w| abertas.iter().find(|j| j.id == *w)).and_then(|j| sistema::exe_de(j.pid));
        }
        let quais: HashSet<PathBuf> = self.apps.iter().filter_map(|a| a.exe.clone()).collect();
        let seg = self.load_at.elapsed().as_secs_f32().max(0.1);
        self.load_at = Instant::now();
        let (soma, agora) = if quais.is_empty() { Default::default() } else { sistema::cargas(&quais, &self.cpu_prev) };
        self.cpu_prev = agora;
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as f32;
        let nucleos = std::thread::available_parallelism().map_or(4, |n| n.get()) as f32;
        let mut mudou = false;
        for a in self.apps.iter_mut() {
            let antes = a.load();
            (a.cpu, a.ram) = a.exe.as_ref().and_then(|e| soma.get(e)).map_or((0.0, 0), |(t, mb)| ((*t as f32 / hz / seg / nucleos).min(1.0), *mb));
            mudou |= (a.load() - antes).abs() > 0.02 || (antes > 0.0) != (a.load() > 0.0);
        }
        mudou
    }
}

/// Lista de fixados sem `membro` na `pasta`; ele volta logo depois dela.
pub(super) fn tirar_da_pasta(pins: Vec<String>, pasta: &str, membro: &str) -> Vec<String> {
    let Some((nome, mut itens)) = folder_parse(pasta) else { return pins };
    itens.retain(|x| x != membro);
    pins.into_iter()
        .flat_map(|p| {
            if p != pasta {
                vec![p]
            } else if itens.len() <= 1 {
                itens.iter().cloned().chain([membro.to_string()]).collect()
            } else {
                vec![folder_pin(&nome, &itens), membro.to_string()]
            }
        })
        .collect()
}
