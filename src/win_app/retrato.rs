//! Imagens de teste: `--snapshot` e `--strip-snapshot` desenham estados em PNG, sem janela.

use super::*;

/// `ilhota --snapshot <pasta>`: desenha alguns estados em PNG, sem janela.
pub(super) fn snapshot(dir: &str) -> Result<()> {
    #[cfg(windows)]
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let _ = std::fs::create_dir_all(dir);
    let s = 1.5;
    let art = std::fs::read(format!("{dir}/capa.jpg")).ok().map(std::sync::Arc::new);
    let song = NowPlaying {
        title: "Uma música com um nome bem comprido para testar o corte".into(),
        artist: "Artista Exemplo".into(),
        album: "Álbum".into(),
        app: "Spotify.exe".into(),
        playing: true,
        art_id: art.is_some() as u64,
        art,
        position: 83.0,
        duration: 225.0,
        anchor: None,
    };
    let mut st = stats::Snapshot { cpu: 0.23, ram: 0.61, ..Default::default() };
    st.battery = Some(stats::Battery { percent: 82, charging: false });

    let island = Config { mode: config::Mode::Island, ..Config::default() };
    let mut notch = Config::default();
    notch.mode = config::Mode::Notch;
    let mut sys_st = sys::State { bt: Some(true), wifi: None, notif_access: true, ..Default::default() };
    sys_st.bt_devices.push(("1".into(), "MX Master 3S".into()));
    sys_st.net = sys::Net { connected: true, internet: true, wlan: false, name: "Ethernet".into(), bars: None };
    let now_ft = platform::filetime_now();
    for (i, (app, title, body)) in [("WhatsApp", "Maria", "Chego em 10 minutos, pode descer"), ("Segurança do Windows", "Resumo do Microsoft Defender", "Nenhuma ameaça encontrada"), ("Outlook", "Reunião às 15h", "Sala 3 · Planejamento")].iter().enumerate() {
        sys_st.notifs.push(sys::Notif { id: i as u32, app: app.to_string(), title: title.to_string(), body: body.to_string(), time: now_ft - (i as i64 * 7 + 2) * 600_000_000 });
    }
    let wx = weather::Weather { place: "São Paulo".into(), temp: 27.0, code: 2, is_day: true, max: 28.0, min: 20.0, rain_in: Some(15), feels: Some(29.0), humidity: Some(70), wind: Some(12.0), rain_prob: Some(60), uv: Some(6.0), sunrise: "05:11".into(), sunset: "18:50".into(), days: [(6, 0, 30.0, 21.0, 10), (0, 3, 26.0, 19.0, 30), (1, 63, 22.0, 17.0, 80), (2, 95, 24.0, 18.0, 70), (3, 2, 28.0, 20.0, 5)].map(|(weekday, code, max, min, p)| weather::Day { weekday, code, max, min, rain_prob: Some(p) }).to_vec() };
    let mut cal_st = gcal::CalState { configured: true, connected: true, ..Default::default() };
    for (t, title, day) in [("15:00", "Reunião de planejamento", ""), ("18:30", "Academia", ""), ("09:00", "Dentista", "amanhã")] {
        cal_st.events.push(gcal::Event { id: title.into(), title: title.into(), time: t.into(), day: day.into(), start: 0, end: 0, meet: false, link: String::new() });
    }
    let ly = lyrics::Lyrics { key: String::new(), lines: vec![(60.0, "Primeira linha da música".into()), (70.0, "Segunda linha".into()), (80.0, "Esta é a linha cantada agora".into()), (90.0, "Próxima linha".into()), (100.0, "Mais uma".into())] };
    let set_a = settings::View { cat: 1, ..Default::default() };
    let fonte = settings::ITEMS.iter().position(|i| i.key == "font_family").unwrap_or(0);
    let set_b = settings::View { cat: 0, editing: Some((fonte, "Segoe UI Varia".into(), 14)), calendar_label: "Conectar".into(), ..Default::default() };
    let set_busca = settings::View { cat: 0, editing: Some((settings::SEARCH, "dock".into(), 4)), ..Default::default() };
    let set_jogos = settings::View { cat: 5, ..Default::default() };
    let (cy, cm, cd) = gcal::date_after(2);
    let compose_demo = ui::Compose { title: "Call com o time".into(), caret: 15, editing: true, year: cy, month: cm, day: cd, view_year: cy, view_month: cm, start_min: 15 * 60 + 30, dur: 60, before: 30, every: 5, meet: true, busy: false, ..Default::default() };
    let island_phone = Config { phone: true, ..island.clone() };
    let island_discord = Config { discord: true, ..island.clone() };
    let home_demo = vec![
        home::Entity { id: "light.sala".into(), name: "Luz da sala".into(), on: Some(true) },
        home::Entity { id: "light.quarto".into(), name: "Quarto".into(), on: Some(false) },
        home::Entity { id: "switch.tomada_pc".into(), name: "Tomada do PC".into(), on: Some(true) },
        home::Entity { id: "fan.ventilador".into(), name: "Ventilador".into(), on: None },
    ];
    let discord_demo = {
        let m = |id: &str, name: &str, speaking: bool, muted: bool, deaf: bool| discord::Member { id: id.into(), name: name.into(), speaking, muted, deaf };
        discord::State {
            phase: discord::Phase::Ready,
            me: "1".into(),
            user: "Gustavo".into(),
            channel_id: Some("c1".into()),
            channel: "Geral".into(),
            guild: "Amigos do CS".into(),
            members: vec![m("1", "Gustavo", false, true, false), m("2", "Ana Clara", true, false, false), m("3", "bia", false, false, false), m("4", "Rafa_07", true, false, false), m("5", "João", false, true, true)],
            mute: true,
            deaf: false,
            error: None,
        }
    };
    // vídeo em tela cheia: só o rostinho (o que a ilha usa no lugar do config)
    let video_cfg = Config { collapsed_width: 64.0, modules: config::Modules { clock: false, ..island.modules.clone() }, ..island.clone() };
    let mixer_demo = vec![
        ui::MixerRow { name: "Sistema".into(), volume: 0.64, muted: false },
        ui::MixerRow { name: "Spotify".into(), volume: 0.8, muted: false },
        ui::MixerRow { name: "Discord".into(), volume: 0.45, muted: false },
        ui::MixerRow { name: "Chrome".into(), volume: 1.0, muted: true },
    ];
    let notes_demo = {
        let mut st = notes::Store::default();
        st.add("Pagar a conta de luz");
        st.add("Responder o e-mail do cliente");
        st.add("Comprar café");
        st.items[1].remind_at = Some(15 * 60);
        st.toggle(2);
        st.items
    };
    let cases: [(&str, &Config, f32, bool, Option<f32>); 66] = [
        ("1-fechada-relogio", &island, 0.0, false, None),
        ("2-fechada-musica", &island, 0.0, true, None),
        ("3-fechada-rolando", &island, 0.0, true, Some(120.0)),
        ("4-meio", &island, 0.5, true, None),
        ("5-aberta-musica", &island, 1.0, true, None),
        ("6-aberta-relogio", &island, 1.0, false, None),
        ("7-notch-aberto", &notch, 1.0, true, None),
        ("8-volume", &island, 0.0, true, None),
        ("9-controles", &island, 1.0, true, None),
        ("10-notificacoes", &island, 1.0, true, None),
        ("11-aviso", &island, 0.0, true, None),
        ("77-clima-fechada", &island, 0.0, false, None),
        ("12-fechada-letra", &island, 0.0, true, None),
        ("13-fechada-foco", &island, 0.0, true, None),
        ("14-hoje", &island, 1.0, true, None),
        ("15-letra", &island, 1.0, true, None),
        ("16-config-tamanho", &island, 1.0, true, None),
        ("17-config-aparencia", &island, 1.0, true, None),
        ("18-novo-evento", &island, 1.0, true, None),
        ("19-claude", &island, 0.0, true, None),
        ("20-claude-sem-musica", &island, 0.0, false, None),
        ("21-download", &island, 0.0, true, None),
        ("22-copia-sem-musica", &island, 0.0, false, None),
        ("23-prateleira", &island, 1.0, true, None),
        ("24-prateleira-soltando", &island, 1.0, true, None),
        ("25-github", &island, 0.0, true, None),
        ("26-timer-sem-musica", &island, 0.0, false, None),
        ("27-atividade", &island, 0.0, true, None),
        ("28-atividades", &island, 1.0, true, None),
        ("29-lancador", &island, 1.0, true, None),
        ("29b-lancador-painel", &island, 1.0, false, None),
        ("29c-lancador-arquivo", &notch, 1.0, false, None),
        ("30-celular", &island_phone, 1.0, true, None),
        ("31-rosto", &island, 0.0, false, None),
        ("32-rosto-feliz", &island, 0.0, false, None),
        ("33-rosto-surpreso", &island, 0.0, false, None),
        ("34-rosto-sono", &island, 0.0, false, None),
        ("35-controles-mixer", &island, 1.0, true, None),
        ("36-notas", &island, 1.0, false, None),
        ("72-ssh", &island, 1.0, false, None),
        ("78-bateria", &island, 1.0, false, None),
        ("37-reuniao-fechada", &island, 0.0, false, None),
        ("38-reuniao-aberta", &island, 1.0, true, None),
        ("39-evento-chegando", &island, 0.0, true, None),
        ("40-carregando", &island, 0.0, false, None),
        ("41-rede", &island, 1.0, true, None),
        ("42-editar-evento", &island, 1.0, true, None),
        ("43-entrar-reuniao", &island, 1.0, true, None),
        ("44-video-rostinho", &video_cfg, 0.0, false, None),
        ("45-conta-gotas", &island, 0.0, true, None),
        ("46-pergunta-claude", &island, 1.0, true, None),
        ("47-hoje-placar", &island, 1.0, true, None),
        ("48-rosto-dormindo", &island, 0.0, false, None),
        ("49-rosto-festa", &island, 0.0, false, None),
        ("50-placar-fechada", &island, 0.0, false, None),
        ("51-discord", &island_discord, 1.0, true, None),
        ("52-rosto-dancando", &island, 0.0, true, None),
        ("53-hoje-cotacoes", &island, 1.0, true, None),
        ("54-rosto-chuva", &island, 0.0, false, None),
        ("55-rosto-calor", &island, 0.0, false, None),
        ("56-rosto-frio", &island, 0.0, false, None),
        ("57-controles-casa", &island, 1.0, true, None),
        ("73-confete", &island, 0.0, false, None),
        ("74-tour", &island, 1.0, true, None),
        ("75-config-busca", &island, 1.0, true, None),
        ("76-config-jogos", &island, 1.0, true, None),
    ];
    let compose_edit = {
        let mut c = compose_demo.clone();
        c.edit_id = Some("x".into());
        c.title = "Reunião de equipe".into();
        c.confirm_delete = true;
        c
    };
    let phone_demo = vec![phone::Device {
        id: "x".into(),
        name: "Galaxy S23".into(),
        connected: true,
        paired: true,
        battery: Some((76, false)),
        pairing: None,
        ringing: None,
        notifs: vec![
            phone::Notif { id: "1".into(), app: "WhatsApp".into(), title: "Mãe".into(), text: "Vem jantar hoje?".into(), reply_id: Some("r".into()), clearable: true },
            phone::Notif { id: "2".into(), app: "Gmail".into(), title: "Fatura de dezembro".into(), text: "Sua fatura chegou".into(), reply_id: None, clearable: true },
            phone::Notif { id: "3".into(), app: "Instagram".into(), title: "joao.silva".into(), text: "curtiu sua foto".into(), reply_id: None, clearable: true },
        ],
    }];
    let painel_demo = {
        let app = |t: &str, sub: &str| launcher::Item { kind: launcher::Kind::App, title: t.into(), sub: sub.into(), target: format!("demo:{t}") };
        launcher_painel::Painel {
            lado: Some(launcher_painel::Lado::Direita),
            aprende: true,
            usados: ["Visual Studio Code", "Navegador", "Spotify", "Discord", "Terminal", "Steam"].map(|t| app(t, "")).to_vec(),
            sugeridos: vec![app("OBS Studio", "ontem"), app("Calculadora", "esta semana"), app("Speedtest", "semana passada")],
            detalhe: launcher_painel::Detalhe { target: "x".into(), fatos: vec![("Aberto por aqui".into(), "41 vezes".into()), ("Última vez".into(), "hoje".into())], ..Default::default() },
            ..Default::default()
        }
    };
    let launch_demo = {
        let idx = launcher::Index { apps: vec![launcher::Entry::new("Spotify".into(), "x".into(), false), launcher::Entry::new("Speedtest".into(), "y".into(), false)], files: vec![launcher::Entry::new("specs-ilhota.pdf".into(), "C:/Users/voce/Documents/specs-ilhota.pdf".into(), false)] };
        let q = "sp".to_string();
        launcher::State { results: launcher::search(&q, &idx, &[]), caret: 2, query: q, sel: 0, answer: None, armed: None, painel: painel_demo.clone() }
    };
    let launch_vazio = launcher::State {
        results: vec![
            launcher::Item { kind: launcher::Kind::Folder, title: "Projetos".into(), sub: "Favorito".into(), target: "C:/Users/voce/Projetos".into() },
            launcher::Item { kind: launcher::Kind::File, title: "specs-ilhota.pdf".into(), sub: "Recente".into(), target: "C:/Users/voce/Documents/specs-ilhota.pdf".into() },
        ],
        painel: launcher_painel::Painel { foco: Some(1), ..painel_demo.clone() },
        ..Default::default()
    };
    let launch_arquivo = launcher::State {
        query: "notas".into(),
        caret: 5,
        results: vec![launcher::Item { kind: launcher::Kind::File, title: "notas.md".into(), sub: "Documents".into(), target: "C:/Users/voce/Documents/notas.md".into() }],
        painel: launcher_painel::Painel {
            detalhe: launcher_painel::Detalhe {
                target: "C:/Users/voce/Documents/notas.md".into(),
                onde: "C:/Users/voce/Documents".into(),
                fatos: vec![("Tamanho".into(), "2,1 KB".into()), ("Modificado".into(), "28/12/2026 17:20".into())],
                linhas: ["# Reunião de quinta", "", "- levar a planilha de custos", "- cronograma novo", "- fechar a lista de convidados do evento", "", "Sala 2, às 15h"].map(String::from).to_vec(),
            },
            ..painel_demo.clone()
        },
        ..Default::default()
    };
    let ask_demo = launcher::State {
        query: "? como faço uma média móvel no DAX".into(),
        caret: 34,
        answer: Some(launcher::Answer {
            question: "como faço uma média móvel no DAX".into(),
            text: Some("Use AVERAGEX com DATESINPERIOD:
1. Média 7d = AVERAGEX(DATESINPERIOD(Calendario[Data], MAX(Calendario[Data]), -7, DAY), [Vendas])
2. Coloque a medida num visual com a data no eixo.".into()),
            error: false,
        }),
        ..Default::default()
    };
    let act_demo = {
        let mut st = activity::Store::default();
        for j in [
            serde_json::json!({"id": "r", "title": "Render · video-final.mp4", "progress": 62, "detail": "1080p · 3 min restando", "icon": "render", "buttons": [{"id": "stop", "label": "Parar"}]}),
            serde_json::json!({"id": "b", "title": "cargo build --release", "detail": "Compiling ilhota v0.1.0", "icon": "code"}),
            serde_json::json!({"id": "d", "title": "Deploy · produção", "progress": 0.3, "icon": "deploy", "buttons": [{"label": "Abrir", "open": "https://example.com"}]}),
        ] {
            st.apply(activity::Update::from_json(&j).unwrap());
        }
        // cronômetro parado em 0:00 (elapsed de um instante no futuro dá zero),
        // senão a imagem muda conforme a máquina demora para chegar neste caso
        let later = std::time::Instant::now() + std::time::Duration::from_secs(86_400);
        for a in st.list.iter_mut() {
            a.started = later;
        }
        st.list
    };
    let energia_demo = crate::bateria::exemplo();
    let bat_demo = vec![battery::Dev { name: "MX Master 3S".into(), pct: 50, kind: battery::Kind::Mouse }, battery::Dev { name: "HS80".into(), pct: 43, kind: battery::Kind::Headset }];
    let shelf_demo: Vec<std::path::PathBuf> = ["README.md", "Cargo.toml", "src", "config.default.toml", "docs"].iter().map(std::path::PathBuf::from).filter(|p| p.exists()).map(|p| std::env::current_dir().map(|d| d.join(&p)).unwrap_or(p)).collect();
    for (name, cfg, p, with_song, marquee) in cases {
        // a aba Hoje com a previsão só cresce com uma cidade na config
        let com_cidade;
        let cfg = if name.starts_with("14-") || name.starts_with("47-") || name.starts_with("53-") {
            com_cidade = Config { weather_city: "São Paulo".into(), ..cfg.clone() };
            &com_cidade
        } else {
            cfg
        };
        let theme = Theme::from(cfg);
        let big = name.starts_with("16-") || name.starts_with("17-") || name.starts_with("18-") || name.starts_with("29") || name.starts_with("42-") || name.starts_with("46-") || name.starts_with("74-") || name.starts_with("75-") || name.starts_with("76-");
        let (w, h) = window_size(cfg, s, big);
        let w = if name.starts_with("29") { w + (launcher_painel::EXTRA * s).round() as i32 * 2 } else { w };
        let mut sr = Renderer::new(w, h, s, &cfg.font_family)?;
        let media = if with_song { Some(&song) } else { None };
        let mut shelf_items = Vec::new();
        if name.starts_with("23-") || name.starts_with("24-") {
            for p in &shelf_demo {
                let key = format!("shelf:{}", p.display());
                #[cfg(target_os = "linux")]
                launcher_sys::poe_icone(&mut sr, &key, &p.to_string_lossy(), (48.0 * s) as u32);
                #[cfg(windows)]
                if let (Some(h), _) = explorer::shell::icon_and_type(p, p.is_dir(), true) {
                    sr.add_hicon(&key, h);
                    explorer::shell::destroy_icon(h);
                }
                shelf_items.push(ui::ShelfItem { name: p.file_name().unwrap_or_default().to_string_lossy().to_string(), key });
            }
        }
        let ssh_demo: Vec<ui::SshItem> = if name.starts_with("72-") {
            let it = |n: &str, d: &str, q: &str| ui::SshItem { nome: n.into(), detalhe: d.into(), quando: q.into() };
            vec![it("servidor web", "deploy@10.0.0.12", "há 2 h"), it("banco de dados", "admin@10.0.0.20:2222", "há 3 d"), it("Cliente Fafa · matriz", "fafa@14.141.0.10", "há 45 d"), it("laboratório", "root@lab.local", "")]
        } else {
            Vec::new()
        };
        let frame = ui::Frame {
            cfg,
            theme: &theme,
            progress: p,
            media_mix: if with_song || name.starts_with("20-") || name.starts_with("22-") { 1.0 } else { 0.0 },
            media_w: 0.0,
            peek_only: false,
            media,
            stats: &st,
            sys: &sys_st,
            tab: if name.starts_with("41-") { Tab::Controls } else if name.starts_with("30-") { Tab::Phone } else if name.starts_with("57-") { Tab::Controls } else if name.starts_with("51-") { Tab::Discord } else if name.starts_with("28-") { Tab::Activity } else if name.starts_with("18-") { Tab::Today } else if name.starts_with("9-") || name.starts_with("35-") { Tab::Controls } else if name.starts_with("36-") { Tab::Notes } else if name.starts_with("72-") { Tab::Ssh } else if name.starts_with("78-") { Tab::Battery } else if name.starts_with("10-") { Tab::Notifs } else if name.starts_with("14-") || name.starts_with("43-") || name.starts_with("47-") || name.starts_with("53-") { Tab::Today } else if name.starts_with("15-") { Tab::Lyrics } else if name.starts_with("23-") || name.starts_with("24-") { Tab::Shelf } else { Tab::Media },
            notif_scroll: 0,
            now_ft,
            clock: (14, 37, 2, 12, 3),
            hovered: if p == 1.0 { Some(Action::TogglePlay) } else { None },
            marquee,
            osd: if name.starts_with("8-") || name.starts_with("11-") || name.starts_with("40-") || name.starts_with("45-") || name.starts_with("77-") { 1.0 } else { 0.0 },
            osd_kind: if name.starts_with("11-") || name.starts_with("45-") || name.starts_with("77-") { OsdKind::Notice } else if name.starts_with("40-") { OsdKind::Charge } else { OsdKind::Volume },
            osd_value: 0.64,
            osd_muted: false,
            osd_glyph: if name.starts_with("77-") { ui::weather_glyph(&wx) } else if name.starts_with("45-") { ui::G_COLOR } else { ui::G_BT },
            osd_title: if name.starts_with("77-") { "27° · Parcialmente nublado" } else if name.starts_with("45-") { "#3B9EFF" } else { "MX Master 3S" },
            osd_sub: if name.starts_with("77-") { "São Paulo · 28° / 20° · chuva 60%" } else if name.starts_with("45-") { "rgb(59, 158, 255) · clique copia · Esc sai" } else { "Conectado" },
            weather: Some(&wx),
            cal: &cal_st,
            lyrics: Some(&ly),
            lyrics_mix: if name.starts_with("12-") { 1.0 } else { 0.0 },
            focus: if name.starts_with("13-") { ui::Focus { left: 17 * 60 + 42, running: true, active: true, ..Default::default() } } else { ui::Focus { left: 25 * 60, running: false, active: false, ..Default::default() } },
            settings_mix: if big { 1.0 } else { 0.0 },
            settings: if name.starts_with("17-") { &set_b } else if name.starts_with("75-") { &set_busca } else if name.starts_with("76-") { &set_jogos } else { &set_a },
            compose: if name.starts_with("18-") { Some(&compose_demo) } else if name.starts_with("42-") { Some(&compose_edit) } else { None },
            launcher: if name.starts_with("29-") { Some(&launch_demo) } else if name.starts_with("29b") { Some(&launch_vazio) } else if name.starts_with("29c") { Some(&launch_arquivo) } else if name.starts_with("46-") { Some(&ask_demo) } else { None },
            tour: name.starts_with("74-").then_some(1),
            phone: name.starts_with("30-").then(|| ui::PhoneView { devices: &phone_demo, my_name: "PC-do-Gustavo", reply: None }),
            claude: (name.starts_with("19-") || name.starts_with("20-")).then_some(ui::ClaudeView { project: "ilhota", text: "Editando main.rs", waiting: false, others: if name.starts_with("20-") { 1 } else { 0 } }),
            claude_mix: if name.starts_with("19-") || name.starts_with("20-") || name.starts_with("21-") || name.starts_with("22-") || name.starts_with("25-") || name.starts_with("27-") { 1.0 } else { 0.0 },
            live: Some(ui::Live { t: 0.45, eq: [0.55, 0.9, 0.35] }),
            transfer: if name.starts_with("21-") {
                Some(ui::TransferView { glyph: ui::G_DOWNLOAD, name: "Baixando relatorio-final.pdf", pct: None, detail: "18 MB · 4,2 MB/s", others: 0 })
            } else if name.starts_with("22-") {
                Some(ui::TransferView { glyph: ui::G_COPY, name: "Copiando arquivos", pct: Some(0.62), detail: "62%", others: 0 })
            } else if name.starts_with("25-") {
                Some(ui::TransferView { glyph: ui::G_CODE, name: "Ilhota · CI", pct: None, detail: "1:42", others: 0 })
            } else if name.starts_with("27-") {
                Some(ui::TransferView { glyph: ui::G_RENDER, name: "Render · video-final.mp4", pct: Some(0.62), detail: "62%", others: 2 })
            } else {
                None
            },
            remoto: false,
            privacy: if name.starts_with("21-") { (false, true) } else if name.starts_with("22-") { (true, true) } else { (false, false) },
            shelf: &shelf_items,
            ssh: &ssh_demo,
            shelf_hover: name.starts_with("24-"),
            pill_timer: if name.starts_with("26-") { ui::Focus { left: 272, running: true, active: true, ..Default::default() } } else { ui::Focus::default() },
            quick: if name.starts_with("9-") { ui::Quick { timer: Some((true, 272)), timer_min: 5, sw: Some((false, 83)) } } else { ui::Quick { timer: None, timer_min: 5, sw: None } },
            batteries: &bat_demo,
            bateria: Some(&energia_demo),
            activities: if name.starts_with("28-") { &act_demo } else { &[] },
            spotify: if name.starts_with("5-") { Some(ui::SpotView { liked: Some(true), next: Some(("Outra música", "Artista")) }) } else { None },
            confetti: name.starts_with("73-").then_some(0.5),
            face: match &name[..3] {
                "31-" => Some(face::Mood::Neutral),
                "32-" => Some(face::Mood::Happy),
                "33-" => Some(face::Mood::Surprised),
                "34-" => Some(face::Mood::Sleepy),
                "44-" => Some(face::Mood::Neutral),
                "48-" => Some(face::Mood::Asleep),
                "49-" | "52-" | "73-" => Some(face::Mood::Party),
                "54-" | "56-" => Some(face::Mood::Neutral),
                "55-" => Some(face::Mood::Worried),
                _ => None,
            }
            .map(|m| face::View { p: face::Params::of(m), blink: 0.0, look: if m == face::Mood::Neutral { 0.5 } else if name.starts_with("52-") { -0.35 } else { 0.0 }, bob: if name.starts_with("52-") { 0.7 } else { 0.0 }, sky: match &name[..3] { "54-" => face::Sky::Rain, "55-" => face::Sky::Hot, "56-" => face::Sky::Cold, _ => face::Sky::Clear } }),
            discord: name.starts_with("51-").then_some(&discord_demo),
            size_mix: 0.0,
            mixer: &mixer_demo,
            notes: name.starts_with("36-").then(|| ui::NotesView { items: &notes_demo, input: None, now: 0 }),
            badge: if name.starts_with("37-") || name.starts_with("38-") { Some(ui::Badge { glyph: ui::G_MIC, text: "12:34", hot: true }) } else if name.starts_with("39-") { Some(ui::Badge { glyph: ui::G_TODAY_PUB, text: "10 min", hot: false }) } else if name.starts_with("50-") { Some(ui::Badge { glyph: ui::G_BALL, text: "FLA 1×0 PAL", hot: false }) } else { None },
            join: name.starts_with("43-").then_some(0),
            temps: name.starts_with("9-").then_some(ui::Temps { gpu_c: Some(54), gpu_util: Some(0.31), vram: Some((2_470_000_000, 8_589_934_592)) }),
            call: (name.starts_with("37-") || name.starts_with("38-")).then_some(ui::CallView { app: "Teams", secs: 754, mic_muted: false, cam: true }),
            net: (name.starts_with("41-") || name.starts_with("9-")).then_some((1.3 * 1024.0 * 1024.0, 48.0 * 1024.0)),
            swatch: name.starts_with("45-").then_some([0.231, 0.62, 1.0, 1.0]),
            countdown: name.starts_with("47-").then_some("Férias em 16 dias"),
            home: if name.starts_with("57-") { &home_demo } else { &[] },
            quotes: name.starts_with("53-").then_some("US$ 5,70  ▲0,8%
€ 6,18  ▲0,9%
BTC 275,5 mil  ▼7,9%"),
            football: name.starts_with("47-").then_some("FLA 1 × 0 PAL · 67'"),
        };
        let mut frame = frame;
        frame.size_mix = ui::size_target(cfg, frame.tab, frame.weather);
        {
            let (mw, sw) = ui::fit_widths(&mut sr, cfg, frame.media, false, frame.claude, frame.transfer);
            frame.media_w = if frame.media.is_some() { mw + (sw - mw) * frame.claude_mix } else { sw };
        }
        // fundo de "papel de parede" + sombra + ilha, tudo no mesmo PNG
        sr.begin();
        sr.round_rect(render::Rect::new(0.0, 0.0, w as f32, h as f32), 0.0, [0.55, 0.6, 0.68, 1.0]);
        if cfg.shadow {
            let shape = ui::island_shape(cfg, s, w as f32, p, frame.media_mix, frame.media_w, frame.osd, frame.osd_kind == OsdKind::Notice, frame.lyrics_mix, frame.settings_mix, frame.size_mix);
            sr.shadow(&shape, cfg.shadow_size * s, cfg.shadow_opacity);
            if let Some(lado) = frame.launcher.and_then(|l| l.painel_lado()) {
                sr.shadow(&launcher_painel::forma(&shape, lado, s), cfg.shadow_size * s, cfg.shadow_opacity);
            }
        }
        ui::draw(&mut sr, &frame);
        sr.save_png(&format!("{dir}/{name}.png"))?;
    }
    // dock: parada, lupa, capa girando no tema da música, arrastando para fora no tema claro
    {
        let cfg = Config::default();
        let theme = Theme::from(&cfg);
        let m = dock::Metrics::from(&cfg, s);
        // uma "capa" de mentira: gradiente com círculos
        let art: Vec<u8> = {
            let mut ar = Renderer::new(160, 160, 1.0, &cfg.font_family)?;
            ar.begin();
            ar.round_rect(render::Rect::new(0.0, 0.0, 160.0, 160.0), 0.0, [0.86, 0.32, 0.22, 1.0]);
            ar.round_rect(render::Rect::new(0.0, 80.0, 160.0, 80.0), 0.0, [0.98, 0.72, 0.25, 1.0]);
            ar.circle(52.0, 60.0, 30.0, [0.20, 0.12, 0.35, 1.0]);
            ar.round_rect(render::Rect::new(100.0, 20.0, 40.0, 120.0), 8.0, [0.15, 0.55, 0.65, 1.0]);
            let tmp = format!("{dir}/_capa.png");
            ar.save_png(&tmp)?;
            let b = std::fs::read(&tmp).unwrap_or_default();
            let _ = std::fs::remove_file(&tmp);
            b
        };
        let it = |kind: dock::Kind, name: &str, open: usize| {
            let mut v = dock::ViewItem::new(kind, name, None);
            v.open = open;
            v
        };
        let base = || {
            let mut items = vec![
                it(dock::Kind::Start, "", 0),
                it(dock::Kind::Files, "Explorador de arquivos", 0),
                it(dock::Kind::App, "Explorador de Arquivos", 1),
                it(dock::Kind::App, "Google Chrome", 2),
                it(dock::Kind::App, "Visual Studio Code", 1),
                it(dock::Kind::App, "Spotify", 1),
                it(dock::Kind::App, "Downloads", 0),
                it(dock::Kind::Sep, "", 0),
                it(dock::Kind::App, "Discord", 1),
                it(dock::Kind::App, "Steam", 1),
                it(dock::Kind::App, "Notas", 1),
            ];
            items[3].focused = true;
            items[7].badge = 3;
            items[2].badge = 12;
            items[8].progress = Some(Some(0.62));
            items[1].progress = Some(Some(0.3));
            items
        };
        let (w, h) = (1400.0f32, m.window_h() + 20.0 * s);
        for name in ["58-dock", "59-dock-lupa", "60-dock-musica", "61-dock-claro-arrastando", "62-dock-extras", "62b-dock-vidro", "63-dock-indicadores"] {
            let mut items = base();
            let mut hover = None;
            let mut drag = None;
            let mut player = None;
            let (mut bg, mut fg, mut opacity, mut highlight) = dock::theme_colors("ilha", theme.bg, theme.fg, cfg.dock_opacity, None);
            match name {
                "59-dock-lupa" => hover = Some(3usize),
                "60-dock-musica" => {
                    items[4].cover = Some(0.7);
                    items[5].progress = Some(None);
                    // a última entrando (meio caminho)
                    items[9].appear = 0.5;
                    let col = {
                        let mut tr = Renderer::new(8, 8, 1.0, &cfg.font_family)?;
                        tr.art_color(7, &art)
                    };
                    (bg, fg, opacity, highlight) = dock::theme_colors("musica", theme.bg, theme.fg, cfg.dock_opacity, col);
                }
                "61-dock-claro-arrastando" => {
                    (bg, fg, opacity, highlight) = dock::theme_colors("claro", theme.bg, theme.fg, cfg.dock_opacity, None);
                    drag = Some((5usize, 0.0, 0.0, true));
                }
                "63-dock-indicadores" => {
                    // travado, pesando, câmera+mic, espaçador, timer no relógio e área de trabalho
                    items[2].hung = true;
                    items[3].load = 0.62;
                    items[7].privacy = 3;
                    items.insert(4, it(dock::Kind::Space, "", 0));
                    items.push(it(dock::Kind::Sep, "", 0));
                    let mut c = it(dock::Kind::Clock, "", 0);
                    c.text = "18:24\nfoco".into();
                    c.progress = Some(Some(0.27));
                    items.push(c);
                    items.push(it(dock::Kind::Desktop, "Mostrar a área de trabalho", 0));
                    hover = Some(4usize);
                }
                "62-dock-extras" | "62b-dock-vidro" => {
                    // grupo, disco com mini player, lixeira, Páginas, papéis, bandeja e relógio
                    items[1].minis = vec!["a".into(), "Steam".into(), "Code".into()];
                    items[4].cover = Some(0.7);
                    items.push(it(dock::Kind::Sep, "", 0));
                    items.push(it(dock::Kind::Trash, "Lixeira", 0));
                    items.push(it(dock::Kind::Paginas, "Páginas", 0));
                    items.push(it(dock::Kind::Papeis, "Papéis de parede", 0));
                    items.push(it(dock::Kind::Tasks, "Gerenciador de tarefas", 0));
                    items.push(it(dock::Kind::Tray, "Bandeja e atalhos", 0));
                    let mut c = it(dock::Kind::Clock, "", 0);
                    c.text = dock_win::clock_text(18, 42, 4, 4, 12, None);
                    items.push(c);
                    hover = Some(4usize);
                    player = Some((4usize, true, "Blinding Lights"));
                    let col = {
                        let mut tr = Renderer::new(8, 8, 1.0, &cfg.font_family)?;
                        tr.art_color(7, &art)
                    };
                    let tema = if name == "62b-dock-vidro" { "vidro" } else { "musica" };
                    (bg, fg, opacity, highlight) = dock::theme_colors(tema, theme.bg, theme.fg, cfg.dock_opacity, col);
                }
                _ => {}
            }
            let kinds: Vec<dock::Kind> = items.iter().map(|i| i.kind).collect();
            let mut dr = Renderer::new(w as i32, h as i32, s, &cfg.font_family)?;
            let center = w / 2.0;
            let flat = vec![1.0; kinds.len()];
            let (r0, _) = dock::layout(&kinds, &flat, &m, center, h - m.margin);
            let mx = hover.map(|i| r0[i].x + r0[i].w * 0.62);
            let scales: Vec<f32> = dock::targets(&kinds, &m, center, mx).iter().zip(&items).map(|(t, i)| t * i.appear).collect();
            if let Some(d) = drag.as_mut() {
                // arrastado para cima, fora da dock
                d.1 = r0[5].x + r0[5].w / 2.0 + 30.0 * s;
                d.2 = r0[5].y - m.icon * 1.2;
            }
            let p = dock::Paint { items: &items, scales: &scales, hover, pressed: None, bg, fg, accent: theme.accent, opacity, highlight, labels: true, drop: 0.0, art: Some((7, &art)), drag, file_over: None, phase: 0.3, reflect: true, player };
            dr.begin();
            dr.round_rect(render::Rect::new(0.0, 0.0, w, h), 0.0, [0.55, 0.6, 0.68, 1.0]);
            dock::draw(&mut dr, &m, &p, w, h, center);
            dr.save_png(&format!("{dir}/{name}.png"))?;
        }
    }
    // janela "Conexões" (dados falsos): 70-conexoes.png e 71-conexao-editar.png
    conexoes::janela::snapshot(dir).map_err(erro)?;
    // gerenciador de tarefas (dados falsos): 80 a 89
    tarefas::janela::snapshot(dir).map_err(erro)?;
    // Páginas (dados falsos): 90 e 91
    paginas::desenho::snapshot(dir).map_err(erro)?;
    paginas::quadro_desenho::snapshot(dir).map_err(erro)?;
    // galeria de papéis de parede (dados falsos): 95 a 98
    #[cfg(windows)]
    crate::papel::desenho::snapshot(dir).map_err(erro)?;
    Ok(())
}

/// `ilhota --strip-snapshot <png>`: a faixa de FPS sobre um fundo.
pub(super) fn strip_snapshot(out: &str) -> Result<()> {
    #[cfg(windows)]
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let cfg = Config::default();
    let theme = Theme::from(&cfg);
    let mut r = Renderer::new(1300, 60, 1.5, &cfg.font_family)?;
    let st = stats::Snapshot { cpu: 0.41, ram: 0.63, gpu: Some(0.93), ..Default::default() };
    r.begin();
    r.round_rect(render::Rect::new(0.0, 0.0, 1300.0, 60.0), 0.0, [0.25, 0.32, 0.22, 1.0]);
    let frames: Vec<f32> = (0..40).map(|i| if i % 13 == 7 { 19.0 } else { 6.9 + (i % 5) as f32 * 0.3 }).collect();
    let ex = ui::StripExtra { gpu_temp: Some(71), cpu_temp: Some(68), voice: Some(true), low: vec![("HS80".into(), 12)], msg: Some("Build terminou · 2:13".into()), gpu_util: None, vram: Some((6_550_000_000, 12_884_901_888)), low1: Some(58.0), frames, ping: Some(crate::ping::Medida { ms: 38, jitter: 4, perda: 0 }) };
    ui::draw_strip(&mut r, &cfg, &theme, Some("144 FPS"), &st, &ex);
    r.save_png(out)
}

#[cfg(windows)]
fn erro(e: String) -> windows::core::Error {
    windows::core::Error::new(windows::core::HRESULT(-2147467259), e)
}
#[cfg(target_os = "linux")]
fn erro(e: String) -> String {
    e
}
