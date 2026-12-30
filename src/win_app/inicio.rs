//! Início do app: ganchos de eventos do Windows, vigia da config, registro das classes e o `main`.

use super::*;
use super::agenda::load_event_reminders;
#[cfg(windows)]
use super::janela::{shadow_proc, wndproc};
use super::retrato::{snapshot, strip_snapshot};

#[cfg(windows)]
unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    let h = HWND_MAIN.with(|h| *h.borrow());
    let _ = PostMessageW(HWND(h as _), WM_FOREGROUND, WPARAM(0), LPARAM(0));
}

#[cfg(windows)]
/// Uma janela apareceu: se for o progresso de cópia do Explorer, consulta.
unsafe extern "system" fn on_show(_: HWINEVENTHOOK, _: u32, h: HWND, id_object: i32, id_child: i32, _: u32, _: u32) {
    if id_object != 0 || id_child != 0 {
        return; // só janelas (OBJID_WINDOW, CHILDID_SELF)
    }
    let mut buf = [0u16; 64];
    let n = GetClassNameW(h, &mut buf) as usize;
    let classe = String::from_utf16_lossy(&buf[..n]);
    explorer::seletor::janela_apareceu(h, &classe);
    if classe == transfer::COPY_CLASS {
        let main = HWND_MAIN.with(|h| *h.borrow());
        let _ = PostMessageW(HWND(main as _), transfer::WM_TRANSFER, WPARAM(0), LPARAM(0));
    }
}

#[cfg(windows)]
fn watch_config(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    let _ = std::thread::Builder::new().name("config-watch".into()).spawn(move || unsafe {
        let dir = HSTRING::from(config::dir().as_os_str());
        let Ok(h) = FindFirstChangeNotificationW(&dir, false, FILE_NOTIFY_CHANGE_LAST_WRITE) else { return };
        loop {
            WaitForSingleObject(h, INFINITE);
            let _ = PostMessageW(HWND(raw as _), WM_CONFIG_CHANGED, WPARAM(0), LPARAM(0));
            if FindNextChangeNotification(h).is_err() {
                let _ = FindCloseChangeNotification(h);
                return;
            }
        }
    });
}

#[cfg(windows)]
fn register(class: PCWSTR, proc_: WNDPROC, hinst: HINSTANCE) -> Result<()> {
    unsafe {
        let wc = WNDCLASSW { lpfnWndProc: proc_, hInstance: hinst, lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
        RegisterClassW(&wc);
    }
    Ok(())
}

/// Comandos que valem nos dois sistemas (`--stats`, `--run`…). Verdadeiro = era um deles e já rodou.
pub(crate) fn comandos(args: &[String]) -> Result<bool> {
    if args.get(1).map(|s| s.as_str()) == Some("--claude-hook") {
        // chamado pelos hooks do Claude Code: sempre sai com 0 (nunca trava o Claude)
        let (cfg, _) = config::load();
        claude::hook(cfg.api_port);
        std::process::exit(0);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--activity") {
        let (cfg, _) = config::load();
        let r = activity::cli_json(&args[2..]).and_then(|j| api::post(cfg.api_port, "/activity", &j.to_string()));
        if let Err(e) = r {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--run") {
        let (cfg, _) = config::load();
        let port = cfg.api_port;
        let code = activity::run_cli(
            &args[2..],
            |j| api::post(port, "/activity", &j.to_string()),
            |id| {
                api::get_json(port, &format!("/activity/clicks?id={}", http::encode(id)))
                    .ok()
                    .and_then(|j| j["clicks"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()))
                    .unwrap_or_default()
            },
        );
        std::process::exit(code);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--notify") {
        let (cfg, _) = config::load();
        let arg = |i: usize| args.get(i).map(|s| s.as_str()).unwrap_or("");
        if let Err(e) = api::send_cli(cfg.api_port, arg(2), arg(3), arg(4)) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--strip-snapshot") {
        return strip_snapshot(args.get(2).map(|s| s.as_str()).unwrap_or("faixa.png")).map(|_| true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--stats") {
        let mut sm = Sampler::default();
        sm.sample();
        std::thread::sleep(std::time::Duration::from_millis(1000));
        let st = sm.sample();
        println!("CPU {:.0}%  RAM {:.0}%  GPU {}", st.cpu * 100.0, st.ram * 100.0, st.gpu.map(|g| format!("{:.0}%", g * 100.0)).unwrap_or_else(|| "sem contador".into()));
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--calendar-test") {
        let (cfg, _) = config::load();
        gcal::debug(&cfg.google_client_id, &cfg.google_client_secret);
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--jogos") {
        games::debug();
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--discord") {
        let (cfg, _) = config::load();
        discord::debug(&cfg.discord_client_id, &cfg.discord_client_secret);
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--futebol") {
        let (cfg, _) = config::load();
        let team = args.get(2).cloned().unwrap_or(cfg.football_team);
        football::debug(&team, &cfg.football_leagues);
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--weather") {
        weather::debug(args.get(2).map(|s| s.as_str()).unwrap_or("São Paulo"));
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--sys-test") {
        let sys = sys::Sys::start(0, true);
        let secs = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(4);
        std::thread::sleep(std::time::Duration::from_secs(secs));
        let st = sys.state.lock().unwrap();
        for e in &st.events {
            match e {
                sys::Event::Notification(n) => println!("aviso: notificação nova de [{}] {}", n.app, n.title),
                sys::Event::BtConnected(n) => println!("aviso: {n} conectou"),
                sys::Event::BtDisconnected(n) => println!("aviso: {n} desconectou"),
            }
        }
        println!("bluetooth: {:?}  wifi: {:?}", st.bt, st.wifi);
        println!("aparelhos: {:?}", st.bt_devices.iter().map(|(_, n)| n).collect::<Vec<_>>());
        println!("rede: {:?}", st.net);
        println!("acesso às notificações: {}  quantidade: {}", st.notif_access, st.notifs.len());
        for n in st.notifs.iter().take(3) {
            println!("  - [{}] {} ({} caracteres no corpo)", n.app, n.title.chars().take(40).collect::<String>(), n.body.chars().count());
        }
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--saidas") {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        for o in audio::outputs() {
            println!("{} {}", if o.default { "*" } else { " " }, o.name);
        }
        return Ok(true);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--volume") {
        #[cfg(windows)]
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let a = audio::Audio::new(HWND::default())?;
        match a.get() {
            Some((v, m)) => println!("volume={:.0}% mudo={m}", v * 100.0),
            None => println!("sem dispositivo de áudio"),
        }
        println!("brilho: {}", audio::brightness_supported());
        if let Some(id) = args.get(2) {
            println!("volume do app {id}: {:?}", a.change_app(id, 0.0));
        }
        return Ok(true);
    }
    if args.len() >= 3 && args[1] == "--snapshot" {
        return snapshot(&args[2]).map(|_| true);
    }
    Ok(false)
}

/// A ilha com tudo ligado (música, tempo, agenda…), ainda sem desenhar.
pub(crate) fn novo_app(hwnd: HWND, shadow_hwnd: HWND, cfg: Config, r: Renderer, #[cfg(windows)] sr: Renderer) -> Result<App> {
    let media = Media::start(hwnd.0 as isize);
    let sys_handle = sys::Sys::start(hwnd.0 as isize, cfg.modules.notifications);
    let weather_handle = weather::WeatherHandle::start(hwnd.0 as isize, cfg.weather_city.clone());
    let discord_handle = {
        let (id, secret) = discord_keys(&cfg);
        discord::Handle::start(hwnd.0 as isize, &id, &secret)
    };
    let home_handle = home::Handle::start(hwnd.0 as isize, home_settings(&cfg));
    let quotes_handle = quotes::Handle::start(hwnd.0 as isize, cfg.quotes.clone(), cfg.quote_alerts.clone());
    let football_handle = football::Handle::start(hwnd.0 as isize, cfg.football_team.clone(), cfg.football_leagues.clone());
    let cal_handle = gcal::Calendar::start(hwnd.0 as isize, cfg.google_client_id.clone(), cfg.google_client_secret.clone());
    let acts0 = activity::shared();
    let api_queue = cfg.api_enabled.then(|| api::start(hwnd.0 as isize, cfg.api_port, acts0.clone()));
    if cfg.api_enabled {
        extensoes::iniciar(cfg.api_port); // entrega pela API local
    }
    games::ENABLED.store(cfg.game_downloads, std::sync::atomic::Ordering::Relaxed);
    games::start(hwnd.0 as isize, acts0.clone());
    let fps = cfg.fps;
    let privacy_w = privacy::Privacy::start(hwnd);
    let batteries0 = battery::Batteries::new(hwnd.0 as isize);
    batteries0.refresh(1500);
    let timer_min0 = cfg.timer_minutes.max(1);
    let spotify0 = spotify::Spotify::start(hwnd, cfg.spotify_client_id.clone());
    let github0 = github::GitHub::start(hwnd, github::parse_repos(&cfg.github_repos), cfg.github_token.clone(), cfg.github_status);
    let in_use0 = privacy_w.state.lock().unwrap().clone();
    shelf::ENABLED.store(cfg.shelf, std::sync::atomic::Ordering::Relaxed);
    Ok(App {
        hwnd,
        shadow_hwnd,
        theme: Theme::from(&cfg),
        cfg,
        r,
        #[cfg(windows)]
        sr,
        media,
        now: None,
        sampler: Sampler::default(),
        open: Tween::new(0.0, true),
        mix: Tween::new(0.0, false),
        audio: audio::Audio::new(hwnd).ok(),
        osd: Tween::new(0.0, false),
        osd_kind: OsdKind::Volume,
        osd_value: 0.0,
        osd_muted: false,
        osd_glyph: ui::G_BELL,
        osd_title: String::new(),
        osd_sub: String::new(),
        #[cfg(windows)]
        kb_hook: HHOOK::default(),
        sys: sys_handle,
        sys_state: sys::State::default(),
        net_est: Default::default(),
        tab: Tab::Media,
        tab_hint: None,
        notif_scroll: 0,
        weather: weather_handle,
        weather_now: None,
        lyr: lyrics::LyricsHandle::start(hwnd.0 as isize),
        lyrics_now: None,
        lyrics_mix: Tween::new(0.0, false),
        claude_mix: Tween::new(0.0, false),
        claude_sess: Vec::new(),
        claude_turn: false,
        claude_timer: false,
        fit_w: Tween::new(0.0, false),
        music_w: 0.0,
        privacy: privacy_w,
        in_use: in_use0,
        shelf_items: shelf::load(),
        shelf_hover: false,
        ssh_lista: Vec::new(),
        ssh_ids: Vec::new(),
        // checked_sub: com o PC ligado há menos de 1 min, "agora - 60 s" estouraria
        ssh_em: std::time::Instant::now().checked_sub(std::time::Duration::from_secs(60)).unwrap_or_else(std::time::Instant::now),
        shelf_press: None,
        shelf_drag: None,
        transfer_w: transfer::Watch::start(hwnd),
        transfers: Vec::new(),
        batteries: batteries0,
        bat_list: Vec::new(),
        bat_connect: Vec::new(),
        bat_minutes: 0,
        timer_end: None,
        timer_paused: None,
        timer_min: timer_min0,
        sw_start: None,
        sw_acc: std::time::Duration::ZERO,
        spotify: spotify0,
        spot: spotify::State::default(),
        github: github0,
        gh_running: Vec::new(),
        acts: acts0,
        act_list: Vec::new(),
        live_on: false,
        live_last: Instant::now(),
        frames: frames::Frames::new(hwnd, fps),
        live_start: Instant::now(),
        eq: [0.0; 3],
        skip_shadow: false,
        cal: cal_handle,
        cal_state: gcal::CalState::default(),
        reminded: Default::default(),
        event_reminders: load_event_reminders(),
        api_q: api_queue,
        focus_end: None,
        focus_paused: None,
        focus_break: false,
        focus_done: 0,
        set_view: settings::View::default(),
        set_mix: Tween::new(0.0, false),
        size_mix: Tween::new(0.0, true),
        set_big: false,
        set_lat: false,
        dragging: None,
        cfg_mtime: None,
        mixer_ticks: 0,
        drag_at: None,
        drag_x: None,
        mv: None,
        claude_notice: false,
        football: football_handle,
        discord: discord_handle,
        discord_st: discord::State::default(),
        football_now: None,
        quotes: quotes_handle,
        quotes_now: Vec::new(),
        home: home_handle,
        home_now: Vec::new(),
        ocr_pending: false,
        ocr_result: Default::default(),
        ask_result: Default::default(),
        picker: None,
        swatch: None,
        layout_pass: None,
        water_at: None,
        eyes_at: None,
        video: false,
        nvml: None,
        nvml_tried: false,
        temps: None,
        temp_alert_at: None,
        born: Instant::now(),
        learn: launcher::Learn { usage: launcher::Usage::load(&config::dir().join("lancador.json")), ..Default::default() },
        notice_open: None,
        notice_app: None,
        pending_save: Vec::new(),
        compose: None,
        tour: None,
        launcher: None,
        indexer: launcher_sys::Indexer::default(),
        leitor: launcher_painel::Leitor::default(),
        launcher_key_text: String::new(),
        clips: Vec::new(),
        phone: None,
        obs: None,
        phone_devs: Vec::new(),
        phone_name: String::new(),
        phone_reply: None,
        mixer_keys: Vec::new(),
        mixer_rows: Vec::new(),
        notes: notes::Store::load(),
        note_edit: None,
        active_since: None,
        rain_alerted: None,
        weather_peeked: None,
        net: netspeed::Meter::default(),
        call: None,
        mic_muted: false,
        ac_online: None,
        capture_pending: None,
        capture_tries: 0,
        outside_ticks: 0,
        online: Default::default(),
        updater: None,
        update_notice: None,
        hotkey_text: String::new(),
        autostart: true,
        game: None,
        marquee_start: None,
        marquee_len: 0.0,
        tracking: false,
        hovering: false,
        face: face::Face::new(Instant::now()),
        confete: None,
        festa: None,
        groove: face::Groove::default(),
        hovered: None,
        hits: Vec::new(),
        win_x: 0,
        win_y: 0,
        hidden: false,
        #[cfg(windows)]
        taskbar_created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        #[cfg(target_os = "linux")]
        taskbar_created: 0,
    })
}

/// Primeira arrumação da ilha recém-criada: tamanho, atalhos, serviços opcionais.
pub(crate) fn preparar(a: &mut App) {
    a.layout();
    explorer::set_defaults(a.cfg.own_explorer, a.theme.accent);
    #[cfg(windows)]
    explorer::seletor::ON.store(a.cfg.own_file_dialog, Ordering::Relaxed);
    a.update_hook();
    a.hotkey_text = hotkeys_key(&a.cfg);
    a.refresh_spotify_label();
    a.update_phone();
    a.update_obs();
    unsafe { SetTimer(a.hwnd, T_FACE, 1000, None) };
    if update::is_installed_copy() {
        let h = a.hwnd.0 as isize;
        a.updater = Some(update::start(a.cfg.auto_update, move || platform::post(h, WM_UPDATE, 0, 0)));
    }
    #[cfg(windows)]
    if a.cfg.launcher_clipboard {
        let _ = unsafe { windows::Win32::System::DataExchange::AddClipboardFormatListener(a.hwnd) };
    }
    a.update_hotkey();
    a.power_changed();
    a.update_call();
    a.update_app_accent();
    install::set_autostart(a.cfg.start_with_windows);
    a.paint();
    a.schedule_minute();
    a.check_fullscreen();
    if a.cfg.osd_brightness {
        audio::watch_brightness(a.hwnd);
    }
}

/// Avisos e tour da abertura.
pub(crate) fn boas_vindas() {
    if queda::reaberta() {
        with_app(|a| {
            let tab = a.tab;
            a.show_notice(ui::G_BELL, "A Ilhota fechou por um erro e foi reaberta".into(), "Detalhes em ilhota.log".into(), tab);
        });
    }

    // primeira execução: a ilha abre sozinha mostrando o tour
    if with_app(|a| !a.cfg.tour_feito && !a.hidden).unwrap_or(false) {
        with_app(|a| a.open_tour());
    }
}

#[cfg(windows)]
pub(super) fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    // askpass do ssh.exe: antes de tudo, para a saída padrão continuar sendo o pipe do ssh
    if std::env::var_os("ILHOTA_SSH_ID").is_some() && args.len() == 2 {
        std::process::exit(crate::conexoes::askpass::rodar(&args[1]));
    }
    // a reaberta depois de uma queda é a ilha, não um comando: nada de console
    if args.len() > 1 && args[1] != queda::DEPOIS {
        // comandos (--install, --stats...): mostra as mensagens no console de quem chamou
        unsafe {
            let _ = windows::Win32::System::Console::AttachConsole(windows::Win32::System::Console::ATTACH_PARENT_PROCESS);
        }
    }
    // o motor do papel vem antes do gancho de quedas: ele reabriria a ilha, não o motor
    if args.get(1).is_some_and(|a| a.starts_with("--papel")) {
        std::process::exit(crate::papel::motor::rodar(&args));
    }
    // idem o anfitrião do PC remoto
    if args.get(1).is_some_and(|a| a == "--anfitriao") {
        std::process::exit(crate::remoto::anfitriao::rodar());
    }
    // gancho de quedas o quanto antes; "--depois-da-queda" espera a velha sair e segue
    if queda::comecar(&args) {
        return Ok(());
    }
    if comandos(&args)? {
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--media-test") {
        return media::debug(args.get(2).map(|s| s.as_str()));
    }
    if args.get(1).map(|s| s.as_str()) == Some("--explorer-test") {
        // abre só o explorador, com mensagens no console (para depurar)
        unsafe {
            windows::Win32::System::Ole::OleInitialize(None)?;
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        explorer::toggle(ui::COR_DESTAQUE_PADRAO);
        let start = Instant::now();
        let mut msg = MSG::default();
        unsafe {
            while start.elapsed().as_secs() < 6 {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let h = FindWindowW(w!("IlhotaExplorer"), None).unwrap_or_default();
            println!("janela: {:?} visível={}", h.0, IsWindowVisible(h).as_bool());
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--fps-test") {
        match fps::Fps::start() {
            Ok(f) => {
                std::thread::sleep(std::time::Duration::from_secs(3));
                let pid: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
                println!("sessão de FPS aberta; FPS do processo {pid}: {:?}", f.fps(pid));
            }
            Err(e) => println!("não abriu a sessão de FPS: {e:?}"),
        }
        return Ok(());
    }
    if matches!(args.get(1).map(|s| s.as_str()), Some("--install") | Some("--uninstall") | Some("--icon-png") | Some("--icon-ico")) {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        match args[1].as_str() {
            "--install" => match install::install(!args.iter().any(|a| a == "--no-start")) {
                Ok(log) => println!("{log}\nPronto."),
                Err(e) => {
                    eprintln!("Erro: {e}");
                    std::process::exit(1);
                }
            },
            "--uninstall" => install::tell(&install::uninstall()),
            // gera o packaging/ilhota.ico que o build.rs embute no exe
            "--icon-ico" => {
                let out = std::path::PathBuf::from(args.get(2).cloned().unwrap_or_else(|| "ilhota.ico".into()));
                let tmp = std::env::temp_dir();
                match icon::ico_bytes(&tmp).map(|b| std::fs::write(&out, b)) {
                    Some(Ok(())) => println!("{}", out.display()),
                    _ => std::process::exit(1),
                }
            }
            _ => {
                let out = args.get(2).cloned().unwrap_or_else(|| "ilhota-icone.png".into());
                let _ = icon::save_png(256, std::path::Path::new(&out));
            }
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--explorer-snapshot") {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        }
        let out = args.get(2).cloned().unwrap_or_else(|| "explorador.png".into());
        let folder = args.get(3).filter(|s| !s.is_empty() && *s != "-").map(std::path::PathBuf::from);
        // "3" seleciona o 3º e o 5º (mostra seleção múltipla); "3!" só o 3º
        let single = args.get(4).is_some_and(|s| s.ends_with('!'));
        let sel = args.get(4).and_then(|s| s.trim_end_matches('!').parse().ok());
        let grid = args.get(5).is_some_and(|s| s == "grid");
        return explorer::snapshot(&out, folder, sel, single, grid);
    }
    if args.get(1).map(|s| s.as_str()) == Some("--conexoes-snapshot") {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let dir = args.get(2).cloned().unwrap_or_else(|| ".".into());
        if let Err(e) = conexoes::janela::snapshot(&dir) {
            eprintln!("conexoes-snapshot: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--fps-debug") {
        fps::debug(args.get(2).and_then(|s| s.parse().ok()).unwrap_or(3));
        return Ok(());
    }
    // só a janela das Páginas, sem a ilha (e sem o mutex dela): para testar
    if args.get(1).map(|s| s.as_str()) == Some("--paginas") {
        crate::paginas::janela::rodar();
        return Ok(());
    }
    // só a galeria de papéis de parede, sem a ilha: para testar
    if args.get(1).map(|s| s.as_str()) == Some("--papeis") {
        crate::papel::janela::rodar();
        return Ok(());
    }
    if args.get(1).map(|s| s.as_str()) == Some("--tarefas") {
        crate::tarefas::janela::rodar();
        return Ok(());
    }
    // aberta com dois cliques de fora da instalação (ex.: baixada do GitHub)
    if args.len() == 1 && install::offer_install() {
        return Ok(());
    }
    unsafe {
        let _mutex = CreateMutexW(None, true, w!("Local\\Ilhota.Instancia"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // reaberta: a velha pode seguir presa no WerFault (relatório/dump) depois dos 10 s.
            // Espera o mutex dela: quando ela some ele volta "abandonado" e fica com esta.
            let pegou = queda::reaberta() && {
                let r = WaitForSingleObject(_mutex, 60_000);
                r == windows::Win32::Foundation::WAIT_OBJECT_0 || r == windows::Win32::Foundation::WAIT_ABANDONED
            };
            if !pegou {
                if queda::reaberta() {
                    crate::log("QUEDA: a Ilhota velha não saiu; não reabri");
                }
                return Ok(()); // já está rodando
            }
        }
        queda::marcar_ilha();
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // OLE (STA): arrastar e soltar e a área de transferência do explorador precisam
        windows::Win32::System::Ole::OleInitialize(None)?;

        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        register(w!("IlhotaWindow"), Some(wndproc), hinst)?;
        register(w!("IlhotaShadow"), Some(shadow_proc), hinst)?;
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        // a sombra é transparente ao mouse: cliques nela vão para o que está embaixo
        let shadow_hwnd = CreateWindowExW(ex | WS_EX_TRANSPARENT, w!("IlhotaShadow"), w!("Ilhota sombra"), WS_POPUP, 0, 0, 1, 1, None, None, hinst, None)?;
        let hwnd = CreateWindowExW(ex, w!("IlhotaWindow"), w!("Ilhota"), WS_POPUP, 0, 0, 1, 1, None, None, hinst, None)?;
        HWND_MAIN.with(|h| *h.borrow_mut() = hwnd.0 as isize);
        HOOK_HWND.store(hwnd.0 as isize, Ordering::Relaxed);

        let (cfg, err) = config::load();
        if let Some(e) = err {
            eprintln!("config: {e}");
        }
        let scale = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let r = Renderer::new(1, 1, scale, &cfg.font_family)?;
        let sr = Renderer::new(1, 1, scale, &cfg.font_family)?;
        let cfg_dock = cfg.clone();
        let app = novo_app(hwnd, shadow_hwnd, cfg, r, sr)?;
        APP.with(|a| *a.borrow_mut() = Some(app));
        dock_win::configure(hwnd, &cfg_dock);
        with_app(|a| {
            preparar(a);
        });
        if !with_app(|a| a.hidden).unwrap_or(false) {
            show_windows(hwnd, shadow_hwnd);
        }
        boas_vindas();
        tray::add(hwnd);
        watch_config(hwnd);
        let _hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        let _hook_show = SetWinEventHook(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW, None, Some(on_show), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        let _ = windows::Win32::System::Ole::RegisterDragDrop(hwnd, &shelf::Target::new(hwnd));
        // download que já estava rodando quando a ilha abriu
        let _ = PostMessageW(hwnd, transfer::WM_TRANSFER, WPARAM(0), LPARAM(0));
        // monitor do gerenciador de tarefas, se ficou ligado
        crate::tarefas::monitor::restaurar();
        crate::papel::guarda::iniciar(hwnd.0 as isize);
        let remoto = with_app(|a| a.cfg.remote_host).unwrap_or(false);
        crate::remoto::anfitriao::ilha::aplicar(hwnd.0 as isize, remoto);

        let mut msg = MSG::default();
        loop {
            // 0 = WM_QUIT; -1 = erro (não é mensagem: não despachar)
            let r = GetMessageW(&mut msg, None, 0, 0).0;
            if r <= 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        queda::saindo();
        APP.with(|a| a.borrow_mut().take());
        // sair normal (ExitProcess) caía em ntdll TpReleaseTimer com as threads de fundo
        // ainda vivas (0xC000000D, toda vez ao fechar/atualizar); já salvamos tudo, então encerra direto
        let _ = windows::Win32::System::Threading::TerminateProcess(windows::Win32::System::Threading::GetCurrentProcess(), 0);
    }
    Ok(())
}
