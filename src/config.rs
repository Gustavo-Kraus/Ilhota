//! Configuração do usuário em `%APPDATA%\Ilhota\config.toml`.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Preso à borda superior, só os cantos de baixo arredondados.
    Notch,
    /// Flutua um pouco abaixo da borda, todos os cantos arredondados.
    Island,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FullscreenMode {
    /// Vira uma faixa fina com FPS, CPU, GPU e RAM.
    Strip,
    /// Some da tela.
    Hide,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WheelTarget {
    /// Volume do app que está tocando (Spotify, navegador...); cai no do Windows se não achar.
    App,
    /// Volume geral do Windows.
    System,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Colors {
    pub background: String,
    pub foreground: String,
    pub secondary: String,
    pub accent: String,
    pub track: String,
}

impl Default for Colors {
    fn default() -> Self {
        Self {
            background: "#000000F2".into(),
            foreground: "#FFFFFF".into(),
            secondary: "#9A9AA0".into(),
            accent: "#5AC8FA".into(),
            track: "#FFFFFF26".into(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Modules {
    pub media: bool,
    pub system: bool,
    pub clock: bool,
    pub battery: bool,
    /// Barra de progresso da música.
    pub progress: bool,
    pub bluetooth: bool,
    pub network: bool,
    pub notifications: bool,
    /// Aba Hoje: clima e agenda.
    pub today: bool,
    /// Timer de foco (bloco na aba Controles).
    pub focus: bool,
}

impl Default for Modules {
    fn default() -> Self {
        Self { media: true, system: true, clock: true, battery: true, progress: true, bluetooth: true, network: true, notifications: true, today: true, focus: true }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub mode: Mode,
    /// Distância da borda superior no modo ilha (px lógicos).
    pub offset_y: f32,
    /// Onde fica o centro da ilha na largura da tela (0 = esquerda, 0,5 = meio, 1 = direita).
    pub position_x: f32,
    /// Não deixa arrastar a ilha.
    pub lock_position: bool,
    pub collapsed_width: f32,
    /// Largura fechada quando há música (capa + título + barrinhas).
    pub collapsed_media_width: f32,
    /// Ilha fechada do tamanho do texto (música, Claude, download), até `collapsed_max_width`.
    pub fit_text: bool,
    pub collapsed_max_width: f32,
    pub collapsed_height: f32,
    pub expanded_width: f32,
    pub expanded_height: f32,
    /// Abas com lista (Controles, Notificações, Hoje...): a ilha abre maior nelas.
    pub list_width: f32,
    pub list_height: f32,
    /// Quais abas usam o tamanho grande (today, controls, notifs, shelf, activity,
    /// phone, notes, discord, ssh).
    pub list_tabs: Vec<String>,
    /// Botões das abas no rodapé (px).
    pub tab_button_size: f32,
    pub corner_radius: f32,
    pub expanded_corner_radius: f32,
    /// Raio das curvas "para fora" no topo, no modo notch.
    pub notch_ear_radius: f32,
    pub shadow: bool,
    pub shadow_size: f32,
    pub shadow_opacity: f32,
    /// Brilho com a cor da capa no fundo da ilha aberta.
    pub art_glow: bool,
    pub art_glow_strength: f32,
    /// Usa a cor da capa como cor de destaque (barrinhas, progresso).
    pub accent_from_art: bool,
    /// Título rolando na ilha fechada (algumas voltas quando a música muda).
    pub marquee: bool,
    pub marquee_speed: f32,
    pub marquee_loops: u32,
    /// Pop-up de volume na ilha.
    pub osd_volume: bool,
    /// Pop-up de brilho na ilha (monitores com brilho controlado pelo Windows).
    pub osd_brightness: bool,
    /// Captura as teclas de volume para o pop-up do Windows não aparecer.
    pub replace_volume_keys: bool,
    /// Roda do mouse em cima da ilha muda o volume.
    pub wheel_volume: bool,
    pub wheel_target: WheelTarget,
    pub osd_ms: u32,
    pub osd_width: f32,
    /// Aviso na ilha quando um aparelho Bluetooth conecta/desconecta.
    pub notice_bluetooth: bool,
    /// Aviso na ilha quando chega uma notificação.
    pub notice_notifications: bool,
    pub notice_ms: u32,
    /// Avisos do Claude Code (terminou, pede permissão, espera resposta).
    pub claude_notices: bool,
    /// Avisar que o Claude terminou mesmo com a janela dele na frente.
    pub claude_when_focused: bool,
    /// Ilha fechada mostra o que o Claude está fazendo (alternando com a música).
    pub claude_activity: bool,
    /// Pontinhos na ilha quando um app usa a câmera (verde) ou o microfone (laranja).
    pub privacy_dots: bool,
    /// Aviso quando um app começa a usar a câmera ou o microfone.
    pub notice_privacy: bool,
    /// Prateleira de arquivos: solte arquivos na ilha e arraste depois.
    pub shelf: bool,
    /// Aba SSH: lista das conexões salvas; um clique abre o terminal já conectado (só Windows).
    pub ssh: bool,
    /// Celular pelo KDE Connect (notificações, ligações, bateria). Escuta a rede local.
    pub phone: bool,
    /// Aba do Discord (call, quem fala, mutar/ensurdecer) pelo RPC do app.
    pub discord: bool,
    /// Modo live seguro: fala com o OBS (obs-websocket v5, porta 4455) e esconde conteúdo pessoal enquanto você transmite ou grava.
    pub obs: bool,
    /// Senha do obs-websocket (vazia = sem senha).
    pub obs_password: String,
    /// Dock: barra de apps embaixo, no centro (estilo da ilha, lupa no hover).
    pub dock: bool,
    /// Tour da primeira execução já feito. Config antiga sem a chave conta como feito
    /// (o config.default.toml traz `false`, então só quem começa do zero vê o tour).
    #[serde(default = "tour_antigo")]
    pub tour_feito: bool,
    pub dock_icon_size: f32,
    pub dock_magnify: bool,
    /// Quanto o ícone embaixo do mouse cresce (1,6 = 60%).
    pub dock_magnify_size: f32,
    pub dock_radius: f32,
    /// Distância da borda de baixo.
    pub dock_margin: f32,
    pub dock_opacity: f32,
    /// "center", "left" ou "right".
    pub dock_align: String,
    pub dock_autohide: bool,
    /// Reserva o espaço embaixo (janelas maximizadas param em cima da dock).
    pub dock_reserve: bool,
    /// Mostra também os apps abertos que não estão fixados.
    pub dock_running: bool,
    pub dock_labels: bool,
    /// Botão da Ilhota (lançador) no começo da dock.
    pub dock_launcher: bool,
    /// Botão do explorador da Ilhota ao lado do botão da busca.
    pub dock_files: bool,
    /// Apps fixados (caminhos separados por |).
    pub dock_apps: String,
    /// "ilha", "escuro", "claro", "vidro" ou "musica" (cor da capa tocando).
    pub dock_theme: String,
    /// Desfoque acrílico de verdade atrás da dock.
    pub dock_blur: bool,
    /// O ícone do app de música vira a capa, girando enquanto toca.
    pub dock_cover: bool,
    /// Bolinha com o número de notificações em cima do ícone.
    pub dock_badges: bool,
    /// Barrinha de progresso (downloads, cópias, jogos) embaixo do ícone.
    pub dock_progress: bool,
    /// Miniaturas das janelas ao parar o mouse em cima.
    pub dock_peek: bool,
    /// Win+1…9 abre o app na posição N da dock.
    pub dock_hotkeys: bool,
    /// Esconde a barra de tarefas do Windows enquanto a dock está ligada.
    pub dock_hide_taskbar: bool,
    /// Lixeira na ponta da dock (soltar arquivos manda para ela).
    pub dock_trash: bool,
    /// Botão da bandeja (configurações rápidas, notificações, ícones do Windows).
    pub dock_tray: bool,
    pub dock_tasks: bool,
    /// Botão das Páginas, logo depois da lixeira.
    pub dock_paginas: bool,
    /// Botão dos Papéis de parede, ao lado das Páginas.
    pub dock_papeis: bool,
    /// Relógio (e bateria) na ponta; clique abre o calendário.
    pub dock_clock: bool,
    /// Bateria do notebook ao lado do relógio; clique abre os detalhes (Linux).
    pub dock_battery: bool,
    /// Grupos de apps: "Trabalho = C:.exe, C:.exe; Jogos = ...".
    pub dock_groups: String,
    /// Reflexo dos ícones na base.
    pub dock_reflection: bool,
    /// Animação de abrir/minimizar saindo do ícone.
    pub dock_genie: bool,
    /// Botão de mostrar a área de trabalho no fim da dock.
    pub dock_desktop: bool,
    /// Durante o foco do relógio a dock se esconde sozinha.
    pub dock_focus_hide: bool,
    /// Anel nos apps pesando (CPU/memória).
    pub dock_load: bool,
    /// Com música tocando, a ilha e a dock pegam a cor da capa.
    pub music_color: bool,
    /// Home Assistant: endereço, token de longa duração, botões e campainha.
    pub ha_url: String,
    pub ha_token: String,
    pub ha_entities: String,
    pub ha_doorbell: String,
    /// App do Discord criado em discord.com/developers.
    pub discord_client_id: String,
    pub discord_client_secret: String,
    /// Aviso na ilha quando chega notificação ou ligação do celular.
    pub phone_notices: bool,
    /// Downloads e cópias em andamento na ilha fechada.
    pub transfers: bool,
    /// Downloads de jogos da Steam e da Epic como atividades.
    pub game_downloads: bool,
    /// Aviso quando um download ou cópia termina.
    pub notice_transfers: bool,
    /// Aviso de bateria fraca e da bateria ao conectar (fone, mouse, controle).
    pub battery_notices: bool,
    /// Minutos do timer rápido (aba Controles; role o mouse em cima para mudar).
    pub timer_minutes: u32,
    /// Spotify: Client ID do app em developer.spotify.com (curtir, próxima da fila).
    pub spotify_client_id: String,
    /// GitHub Actions na ilha.
    pub github_status: bool,
    /// "dono/repo, dono/outro".
    pub github_repos: String,
    /// Token opcional (repositórios privados e mais consultas).
    pub github_token: String,
    pub notice_width: f32,
    /// Cidade do clima ("Curitiba") ou coordenadas ("-25.43,-49.27"). Vazio = sem clima.
    pub weather_city: String,
    /// Letras sincronizadas (manda título/artista/álbum/duração para o LRCLIB).
    pub lyrics: bool,
    /// Mostra a linha cantada na ilha fechada.
    pub lyrics_in_island: bool,
    pub collapsed_lyrics_width: f32,
    pub focus_minutes: u32,
    /// Pomodoro: depois do foco vem a pausa (curta; a cada N ciclos, longa).
    pub pomodoro: bool,
    pub short_break_min: u32,
    pub long_break_min: u32,
    /// Ciclos de foco até a pausa longa.
    pub pomodoro_cycles: u32,
    /// A pausa começa sozinha quando o foco acaba.
    pub break_auto_start: bool,
    /// Durante o foco, só avisos importantes (chamada, lembrete, agenda, timer).
    pub focus_silence: bool,
    /// Aviso "chuva em ~15 min" (precisa de `weather_city`).
    pub rain_alert: bool,
    /// De hora em hora a ilha fechada mostra o clima por 8 s.
    pub weather_peek: bool,
    /// Aba Notas (lista de tarefas com lembrete).
    pub notes: bool,
    /// Lembrete de pausa depois de tanto tempo usando o PC sem parar.
    pub break_reminder: bool,
    pub break_minutes: u32,
    /// Lembrete de beber água a cada N min de uso (0 = não).
    pub water_min: u32,
    /// 20-20-20: a cada N min, olhar para longe por 20 s (0 = não).
    pub eyes_min: u32,
    /// Contagens regressivas: "Férias=2026-12-20 | Aniversário da mãe=05/12".
    pub countdowns: String,
    /// Mostra a contagem quando faltam até N dias.
    pub countdown_days: u32,
    /// Placar: nome do time (vazio = desligado).
    pub football_team: String,
    /// Cotações em reais ("USD, EUR, BTC"; vazio = desligado).
    pub quotes: String,
    /// Cotação no selo da ilha fechada ("USD"; vazio = não mostra).
    pub quote_badge: String,
    /// Avisos: "USD > 5,80, BTC < 250000".
    pub quote_alerts: String,
    /// Ligas da ESPN onde procurar o time, separadas por vírgula.
    pub football_leagues: String,
    /// Atalho do OCR (recorte vira texto). Vazio = sem atalho.
    pub ocr_hotkey: String,
    /// Atalho do conta-gotas. Vazio = sem atalho.
    pub color_hotkey: String,
    /// Atalho para trocar a saída de som. Vazio = sem atalho.
    pub audio_out_hotkey: String,
    /// Só alterna entre estas saídas (partes do nome, separadas por vírgula). Vazio = todas.
    pub audio_outputs: String,
    /// Layout de janelas: abrir os programas que estiverem fechados.
    pub layout_launch: bool,
    /// Rostinho com rotina: dorme com o PC parado, sono à noite, comemora.
    pub face_routine: bool,
    /// Dorme depois de N min sem mexer no PC (0 = nunca).
    pub face_sleep_min: u32,
    /// Rostinho dança com a música no lugar das barrinhas.
    pub face_music: bool,
    /// Rostinho com o clima (guarda-chuva, suor, cachecol).
    pub face_weather: bool,
    /// Chave da API do Claude (Anthropic) para "? pergunta" no lançador.
    pub claude_api_key: String,
    /// Modelo do Claude para as perguntas.
    pub claude_model: String,
    /// Modo reunião: com o microfone em uso por um app de chamada, a ilha mostra
    /// o tempo da chamada e um botão para mutar o microfone.
    pub meeting_mode: bool,
    /// Animação ao ligar o carregador (raio e barra enchendo).
    pub charge_animation: bool,
    /// Ilha fechada mostra "10 min" quando um evento da agenda começa em até N min (0 = não).
    pub event_countdown_min: u32,
    /// Botão Capturar na Prateleira (recorte do Windows; a imagem fica na Prateleira).
    pub quick_capture: bool,
    /// Velocidade da rede com a ilha aberta (rodapé e bloco de rede).
    pub net_speed: bool,
    /// Resumo da manhã: no primeiro uso do dia, agenda, clima e tarefas.
    pub morning_summary: bool,
    /// Bloco de temperatura (GPU NVIDIA) na aba Controles.
    pub temps: bool,
    /// Aviso quando a GPU passa de N °C (0 = não avisa).
    pub temp_alert_c: u32,
    /// Ao sair do jogo: tempo jogado e média de FPS / 1% low.
    pub game_summary: bool,
    /// Aviso "Entrar" N minutos antes de reuniões com link (Meet, Teams, Zoom). 0 = não.
    pub meeting_join_min: u32,
    /// Download concluído vai também para a Prateleira.
    pub downloads_to_shelf: bool,
    /// Cor de destaque segue o app em foco (lista em `app_colors`).
    pub app_accent: bool,
    /// "app=#RRGGBB" separados por vírgula (nome do .exe, sem .exe).
    pub app_colors: String,
    /// Perfil: "normal", "trabalho" ou "jogo".
    pub profile: String,
    /// Abas do perfil Trabalho (vazio = todas).
    pub profile_work_tabs: Vec<String>,
    /// Abas do perfil Jogo (vazio = todas). No perfil Jogo os avisos ficam quietos.
    pub profile_game_tabs: Vec<String>,
    /// Sem avisos enquanto um jogo está em tela cheia (chamadas ainda aparecem).
    pub quiet_in_games: bool,
    /// Lançador: converter moedas ("100 usd") com cotação do dia (open.er-api.com).
    pub currency: bool,
    /// Lançador: traduzir ("en: bom dia") pelo MyMemory. O texto vai para o serviço.
    pub translate: bool,
    pub google_client_id: String,
    pub google_client_secret: String,
    /// Aviso na ilha N minutos antes de um evento (0 = sem aviso).
    pub calendar_reminder_min: u32,
    /// Repetir o aviso a cada N minutos até o evento começar (0 = não repete).
    /// Vale para eventos sem lembrete próprio escolhido na Ilhota.
    pub calendar_reminder_repeat_min: u32,
    /// Liga a API local em 127.0.0.1:api_port para scripts e extensões.
    pub api_enabled: bool,
    /// Extensões por pasta ligadas, como "pasta:sha256" (ver extensoes.rs; mexa pelo painel).
    pub extensoes_ligadas: Vec<String>,
    pub api_port: u16,
    /// Atalho do explorador de arquivos ("Alt+X", "Ctrl+Shift+E", "Win+E"...). Vazio = sem atalho.
    pub explorer_hotkey: String,
    /// Pastas (dock, lançador, Win+E) abrem no explorador da Ilhota em vez do Windows.
    pub own_explorer: bool,
    /// Abrir/Salvar de outros programas e "Mostrar na pasta" usam o explorador da Ilhota.
    pub own_file_dialog: bool,
    /// Outro PC com a Ilhota (Linux), já pareado, pode ver e controlar este. Só Windows.
    pub remote_host: bool,
    /// Lançador (busca de programas, arquivos, contas...). Vazio = sem atalho.
    pub launcher_hotkey: String,
    /// Guarda (só na memória) os últimos textos copiados para o lançador.
    pub launcher_clipboard: bool,
    /// Lançador aprende: o que você mais abre sobe na busca (fica em `lancador.json`).
    pub launcher_learn: bool,
    /// Com a busca vazia: mais usados e arquivos recentes do Windows.
    pub launcher_recent: bool,
    /// Favoritos do lançador (Ctrl+D fixa/solta): caminhos separados por "|".
    pub launcher_pins: String,
    /// Busca na web do lançador; `{q}` vira o texto.
    pub launcher_search_url: String,
    /// Abre sozinha quando o Windows inicia.
    pub start_with_windows: bool,
    /// Procura versão nova nos Releases do GitHub a cada 12 h.
    pub auto_update: bool,
    /// Esconde a ilha quando um destes apps está na frente ("vlc.exe, obs64").
    pub hide_for_apps: String,
    /// Tempo com o ponteiro parado em cima antes de abrir (ms).
    pub hover_delay_ms: u32,
    /// Tempo depois que o ponteiro sai antes de fechar (ms).
    pub leave_delay_ms: u32,
    pub animation_ms: u32,
    /// Ilha fechada viva: equalizador no ritmo do som, Claude pulsando, transições.
    pub animations: bool,
    /// Rostinho na ilha fechada (pisca, olha e reage).
    pub face: bool,
    /// Quadros por segundo das animações (limitado à taxa do monitor).
    pub fps: u32,
    pub hide_in_fullscreen: bool,
    /// Vídeo em tela cheia (navegador, player): a ilha fica só o rostinho e só
    /// cresce para avisos (Claude terminou, download pronto...).
    pub video_face: bool,
    /// Apps de vídeo (nome do .exe, sem .exe, separados por vírgula).
    pub video_apps: String,
    /// Programas de trabalho em tela cheia (DaVinci, acesso remoto...): a ilha fica normal, sem modo jogo e sem esconder.
    pub not_game_apps: String,
    /// O que fazer em tela cheia (com `hide_in_fullscreen` ligado).
    pub fullscreen_mode: FullscreenMode,
    /// Onde fica a faixa de FPS: "top-left", "top", "top-right",
    /// "bottom-left", "bottom" ou "bottom-right".
    pub strip_position: String,
    /// O que a faixa do jogo mostra.
    pub strip_cpu: bool,
    /// Uso e temperatura da placa de vídeo.
    pub strip_gpu: bool,
    pub strip_ram: bool,
    /// Memória de vídeo (NVIDIA).
    pub strip_vram: bool,
    /// 1% low: média dos piores quadros (mostra engasgos).
    pub strip_low: bool,
    /// Gráfico do tempo de cada quadro.
    pub strip_graph: bool,
    /// Só aparece quando o ponteiro encosta na borda superior.
    pub auto_hide: bool,
    pub font_family: String,
    pub colors: Colors,
    pub modules: Modules,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Notch,
            offset_y: 8.0,
            position_x: 0.5,
            lock_position: false,
            collapsed_width: 200.0,
            collapsed_media_width: 300.0,
            fit_text: true,
            collapsed_max_width: 420.0,
            collapsed_height: 34.0,
            expanded_width: 440.0,
            expanded_height: 184.0,
            list_width: 500.0,
            list_height: 290.0,
            list_tabs: ["today", "controls", "notifs", "shelf", "activity", "phone", "notes", "discord", "ssh"].iter().map(|s| s.to_string()).collect(),
            tab_button_size: 30.0,
            corner_radius: 17.0,
            expanded_corner_radius: 30.0,
            notch_ear_radius: 10.0,
            shadow: true,
            shadow_size: 22.0,
            shadow_opacity: 0.55,
            art_glow: true,
            art_glow_strength: 0.5,
            accent_from_art: true,
            marquee: true,
            marquee_speed: 30.0,
            marquee_loops: 2,
            osd_volume: true,
            osd_brightness: true,
            replace_volume_keys: true,
            wheel_volume: true,
            wheel_target: WheelTarget::App,
            osd_ms: 1500,
            osd_width: 250.0,
            notice_bluetooth: true,
            notice_notifications: true,
            notice_ms: 4000,
            claude_notices: true,
            claude_when_focused: false,
            claude_activity: true,
            privacy_dots: true,
            notice_privacy: true,
            shelf: true,
            ssh: true,
            phone: false,
            discord: false,
            obs: false,
            obs_password: String::new(),
            dock: true,
            tour_feito: false,
            dock_icon_size: 42.0,
            dock_magnify: true,
            dock_magnify_size: 1.6,
            dock_radius: 20.0,
            dock_margin: 8.0,
            dock_opacity: 0.72,
            dock_align: "center".into(),
            dock_autohide: false,
            dock_reserve: true,
            dock_running: true,
            dock_labels: true,
            dock_launcher: true,
            dock_files: true,
            dock_apps: String::new(),
            dock_theme: "vidro".into(),
            dock_blur: true,
            dock_cover: true,
            dock_badges: true,
            dock_progress: true,
            dock_peek: true,
            dock_hotkeys: true,
            dock_hide_taskbar: true,
            dock_trash: true,
            dock_tray: true,
            dock_tasks: true,
            dock_paginas: true,
            dock_papeis: true,
            dock_clock: true,
            dock_battery: true,
            dock_groups: String::new(),
            dock_reflection: true,
            dock_genie: true,
            dock_desktop: true,
            dock_focus_hide: true,
            dock_load: true,
            music_color: true,
            ha_url: String::new(),
            ha_token: String::new(),
            ha_entities: String::new(),
            ha_doorbell: String::new(),
            discord_client_id: String::new(),
            discord_client_secret: String::new(),
            phone_notices: true,
            transfers: true,
            game_downloads: true,
            notice_transfers: true,
            battery_notices: true,
            timer_minutes: 5,
            spotify_client_id: String::new(),
            github_status: true,
            github_repos: String::new(),
            github_token: String::new(),
            notice_width: 360.0,
            weather_city: String::new(),
            lyrics: true,
            lyrics_in_island: true,
            collapsed_lyrics_width: 380.0,
            focus_minutes: 25,
            pomodoro: true,
            short_break_min: 5,
            long_break_min: 15,
            pomodoro_cycles: 4,
            break_auto_start: true,
            focus_silence: true,
            rain_alert: true,
            weather_peek: true,
            notes: true,
            break_reminder: true,
            break_minutes: 50,
            water_min: 60,
            eyes_min: 20,
            countdowns: String::new(),
            countdown_days: 30,
            football_team: String::new(),
            quotes: "USD, EUR, BTC".into(),
            quote_badge: String::new(),
            quote_alerts: String::new(),
            football_leagues: "bra.1, bra.2, bra.copa_do_brazil, conmebol.libertadores, conmebol.sudamericana".into(),
            ocr_hotkey: "Alt+Shift+T".into(),
            color_hotkey: "Alt+Shift+C".into(),
            audio_out_hotkey: String::new(),
            audio_outputs: String::new(),
            layout_launch: true,
            face_routine: true,
            face_sleep_min: 10,
            face_music: true,
            face_weather: true,
            claude_api_key: String::new(),
            claude_model: "claude-opus-5-5".into(),
            meeting_mode: true,
            meeting_join_min: 2,
            morning_summary: true,
            temps: true,
            temp_alert_c: 85,
            game_summary: true,
            downloads_to_shelf: false,
            charge_animation: true,
            event_countdown_min: 15,
            quick_capture: true,
            net_speed: true,
            app_accent: false,
            app_colors: "spotify=#1DB954, discord=#5865F2, code=#3B9EFF, teams=#7B83EB, ms-teams=#7B83EB, zoom=#2D8CFF, chrome=#FBBC04, firefox=#FF7139, msedge=#2FB5E9, steam=#66C0F4, whatsapp=#25D366, slack=#E01E5A, obsidian=#A88BFA, figma=#F24E1E, telegram=#2AABEE".into(),
            profile: "normal".into(),
            profile_work_tabs: ["media", "today", "controls", "notifs", "shelf", "notes", "ssh"].iter().map(|s| s.to_string()).collect(),
            profile_game_tabs: ["media", "controls", "phone"].iter().map(|s| s.to_string()).collect(),
            quiet_in_games: true,
            currency: true,
            translate: true,
            google_client_id: String::new(),
            google_client_secret: String::new(),
            calendar_reminder_min: 10,
            calendar_reminder_repeat_min: 0,
            api_enabled: true,
            extensoes_ligadas: Vec::new(),
            api_port: 47821,
            explorer_hotkey: "Alt+X".into(),
            own_explorer: true,
            own_file_dialog: false,
            remote_host: false,
            launcher_hotkey: "Alt+Space".into(),
            launcher_clipboard: true,
            launcher_learn: true,
            launcher_recent: true,
            launcher_pins: String::new(),
            launcher_search_url: "https://www.google.com/search?q={q}".into(),
            start_with_windows: true,
            auto_update: true,
            hide_for_apps: "resolve".into(),
            hover_delay_ms: 120,
            leave_delay_ms: 250,
            animation_ms: 260,
            animations: true,
            face: true,
            fps: 60,
            hide_in_fullscreen: true,
            video_face: true,
            not_game_apps: "resolve, mstsc, msrdc, vmconnect, vmware, vmware-vmx, virtualboxvm, anydesk, teamviewer, rustdesk, parsecd, wfica32, cdviewer, remoting_host, blender, photoshop, afterfx, obs64, unrealeditor, unity".into(),
            video_apps: "chrome, msedge, firefox, brave, opera, vivaldi, vlc, mpc-hc64, mpc-be64, potplayermini64, mpv, wmplayer, video.ui, microsoft.media.player, netflix, primevideo, disneyplus, stremio, plex, kodi".into(),
            fullscreen_mode: FullscreenMode::Strip,
            strip_position: "top-left".into(),
            strip_cpu: true,
            strip_gpu: true,
            strip_ram: true,
            strip_vram: true,
            strip_low: true,
            strip_graph: true,
            auto_hide: false,
            font_family: "Segoe UI Variable Text".into(),
            colors: Colors::default(),
            modules: Modules::default(),
        }
    }
}

fn tour_antigo() -> bool {
    true
}

pub const DEFAULT_FILE: &str = include_str!("../config.default.toml");

pub fn dir() -> PathBuf {
    crate::platform::config_dir()
}

pub fn path() -> PathBuf {
    dir().join("config.toml")
}

/// Carrega a config; cria o arquivo padrão na primeira execução.
/// Erros de sintaxe caem no padrão (e são devolvidos para mostrar ao usuário).
pub fn load() -> (Config, Option<String>) {
    let p = path();
    if !p.exists() {
        let _ = std::fs::create_dir_all(dir());
        let _ = std::fs::write(&p, DEFAULT_FILE);
    }
    match std::fs::read_to_string(&p) {
        Ok(text) => match toml::from_str::<Config>(&text) {
            Ok(mut c) => {
                corrige(&mut c, &text);
                (c, None)
            }
            Err(e) => (Config::default(), Some(e.to_string())),
        },
        Err(e) => (Config::default(), Some(e.to_string())),
    }
}

/// Avisa no log de chave desconhecida (erro de digitação) e volta a valor padrão
/// nas opções de texto que o código não reconhece. Só log: erro aqui não pode
/// impedir o recarregamento, senão nenhuma correção de digitação chegaria.
fn corrige(c: &mut Config, text: &str) {
    if let (Ok(t), Ok(v)) = (text.parse::<toml::Table>(), serde_json::to_value(&*c)) {
        for k in t.keys() {
            if v.get(k).is_none() {
                eprintln!("config: chave desconhecida '{k}' (ignorada)");
            }
        }
    }
    let d = Config::default();
    let checa = |campo: &mut String, opcoes: &[&str], nome: &str, padrao: &String| {
        if !opcoes.contains(&campo.as_str()) {
            eprintln!("config: {nome} = {campo:?} não existe, usando {padrao:?}");
            *campo = padrao.clone();
        }
    };
    checa(&mut c.dock_theme, &["ilha", "escuro", "claro", "vidro", "musica"], "dock_theme", &d.dock_theme);
    checa(&mut c.dock_align, &["left", "center", "right"], "dock_align", &d.dock_align);
    checa(&mut c.profile, &["normal", "trabalho", "jogo"], "profile", &d.profile);
    checa(&mut c.strip_position, &["top-left", "top", "top-right", "bottom-left", "bottom", "bottom-right"], "strip_position", &d.strip_position);
    // cor fora de #RRGGBB/#RRGGBBAA cairia em magenta sem aviso
    let dc = Colors::default();
    let cor = |campo: &mut String, padrao: &String, nome: &str| {
        let h = campo.trim().trim_start_matches('#');
        if !((h.len() == 6 || h.len() == 8) && h.chars().all(|x| x.is_ascii_hexdigit())) {
            eprintln!("config: colors.{nome} = {campo:?} não é cor, usando {padrao:?}");
            *campo = padrao.clone();
        }
    };
    cor(&mut c.colors.background, &dc.background, "background");
    cor(&mut c.colors.foreground, &dc.foreground, "foreground");
    cor(&mut c.colors.secondary, &dc.secondary, "secondary");
    cor(&mut c.colors.accent, &dc.accent, "accent");
    cor(&mut c.colors.track, &dc.track, "track");
}

/// `#RRGGBB` ou `#RRGGBBAA` → (r, g, b, a) em 0..1.
pub fn parse_color(s: &str) -> [f32; 4] {
    let h = s.trim().trim_start_matches('#');
    let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("ff"), 16).unwrap_or(255) as f32 / 255.0;
    match h.len() {
        6 => [byte(0), byte(2), byte(4), 1.0],
        8 => [byte(0), byte(2), byte(4), byte(6)],
        _ => [1.0, 0.0, 1.0, 1.0],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_file_parses() {
        let c: Config = toml::from_str(DEFAULT_FILE).expect("config padrão válida");
        assert_eq!(c.mode, Mode::Notch);
    }

    #[test]
    fn default_file_igual_ao_padrao_do_codigo() {
        // o arquivo que o usuário recebe tem que ser o mesmo que o código usa sem a chave
        let do_arquivo = serde_json::to_value(toml::from_str::<Config>(DEFAULT_FILE).unwrap()).unwrap();
        let do_codigo = serde_json::to_value(Config::default()).unwrap();
        assert_eq!(do_arquivo, do_codigo);
    }

    #[test]
    fn tour_so_para_config_nova() {
        // arquivo criado agora (padrão): ainda não fez o tour
        assert!(!toml::from_str::<Config>(DEFAULT_FILE).unwrap().tour_feito);
        // config antiga, sem a chave: conta como feito
        assert!(toml::from_str::<Config>("mode = \"notch\"").unwrap().tour_feito);
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#FF0000"), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(parse_color("#00000000")[3], 0.0);
    }
}
