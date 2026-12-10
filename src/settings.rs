//! Painel de configurações dentro da ilha: a tabela de opções, leitura/escrita
//! genérica por chave ("colors.accent", "modules.media") e o desenho do painel.
//!
//! Mudou → aplica na hora (em memória) e salva no config.toml um pouco depois,
//! editando só aquela chave (os comentários do arquivo ficam).

use serde_json::Value;

use crate::config::{self, Config};
use crate::render::{with_alpha, Align, Fill, Rect, Renderer, Shape};
use crate::ui::{Action, Theme};

/// Tamanho do painel aberto (px lógicos).
pub const PANEL_W: f32 = 600.0;
pub const PANEL_H: f32 = 420.0;
const HEADER_H: f32 = 46.0;
const SIDEBAR_W: f32 = 150.0;
const ROW_H: f32 = 38.0;
const PREVIEW_H: f32 = 118.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Toggle,
    Slider { min: f32, max: f32, step: f32 },
    Choice(&'static [(&'static str, &'static str)]), // (valor, rótulo)
    Text { secret: bool },
    Number,
    Color,
    Button(Btn),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Btn {
    Calendar,
    OpenFile,
    Defaults,
    FpsPermission,
    Spotify,
    Tema,
}

pub struct Item {
    pub cat: usize,
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
}

pub const CATS: [&str; 10] = ["Aparência", "Tamanho", "Comportamento", "Música", "Pop-ups", "Módulos", "Clima e agenda", "Dock", "Avançado", "Extensões"];
/// Categoria sem itens fixos: as linhas vêm de `View::extensoes`.
pub const EXT_CAT: usize = 9;
/// Quantas extensões cabem na lista (sem rolagem).
pub const EXT_MAX: usize = 8;

const fn sl(min: f32, max: f32, step: f32) -> Kind {
    Kind::Slider { min, max, step }
}

const MODE: &[(&str, &str)] = &[("island", "Ilha"), ("notch", "Notch")];
const WHEEL: &[(&str, &str)] = &[("app", "App tocando"), ("system", "Windows")];
const FULLSCREEN: &[(&str, &str)] = &[("strip", "Faixa de FPS"), ("hide", "Esconder")];
const STRIP_POS: &[(&str, &str)] = &[("top-left", "↖"), ("top", "↑"), ("top-right", "↗"), ("bottom-left", "↙"), ("bottom", "↓"), ("bottom-right", "↘")];
const DOCK_THEME: &[(&str, &str)] = &[("ilha", "Ilha"), ("escuro", "Escuro"), ("claro", "Claro"), ("vidro", "Vidro"), ("musica", "Cor da música")];
const DOCK_ALIGN: &[(&str, &str)] = &[("left", "Esquerda"), ("center", "Centro"), ("right", "Direita")];
const PROFILE: &[(&str, &str)] = &[("normal", "Normal"), ("trabalho", "Trabalho"), ("jogo", "Jogo")];

pub const ITEMS: &[Item] = &[
    // Aparência
    Item { cat: 0, key: "mode", label: "Formato", kind: Kind::Choice(MODE) },
    Item { cat: 0, key: "", label: "Tema (clique: próximo)", kind: Kind::Button(Btn::Tema) },
    Item { cat: 0, key: "colors.background", label: "Cor de fundo", kind: Kind::Color },
    Item { cat: 0, key: "colors.foreground", label: "Cor do texto", kind: Kind::Color },
    Item { cat: 0, key: "colors.accent", label: "Cor de destaque", kind: Kind::Color },
    Item { cat: 0, key: "accent_from_art", label: "Destaque com a cor da capa", kind: Kind::Toggle },
    Item { cat: 0, key: "art_glow", label: "Brilho da capa no fundo", kind: Kind::Toggle },
    Item { cat: 0, key: "art_glow_strength", label: "Força do brilho", kind: sl(0.0, 1.0, 0.05) },
    Item { cat: 0, key: "shadow", label: "Sombra", kind: Kind::Toggle },
    Item { cat: 0, key: "shadow_size", label: "Tamanho da sombra", kind: sl(0.0, 40.0, 1.0) },
    Item { cat: 0, key: "shadow_opacity", label: "Força da sombra", kind: sl(0.0, 1.0, 0.05) },
    Item { cat: 0, key: "font_family", label: "Fonte", kind: Kind::Text { secret: false } },
    // Tamanho
    Item { cat: 1, key: "collapsed_width", label: "Largura fechada", kind: sl(100.0, 420.0, 2.0) },
    Item { cat: 1, key: "collapsed_media_width", label: "Largura fechada com música", kind: sl(140.0, 520.0, 2.0) },
    Item { cat: 1, key: "fit_text", label: "Fechada do tamanho do texto", kind: Kind::Toggle },
    Item { cat: 1, key: "collapsed_max_width", label: "Largura máxima (fechada)", kind: sl(240.0, 600.0, 10.0) },
    Item { cat: 1, key: "collapsed_height", label: "Altura fechada", kind: sl(22.0, 60.0, 1.0) },
    Item { cat: 1, key: "expanded_width", label: "Largura aberta", kind: sl(380.0, 720.0, 2.0) },
    Item { cat: 1, key: "expanded_height", label: "Altura aberta", kind: sl(170.0, 320.0, 2.0) },
    Item { cat: 1, key: "list_width", label: "Largura aberta (abas com lista)", kind: sl(380.0, 720.0, 2.0) },
    Item { cat: 1, key: "list_height", label: "Altura aberta (abas com lista)", kind: sl(170.0, 400.0, 2.0) },
    Item { cat: 1, key: "tab_button_size", label: "Botões das abas", kind: sl(22.0, 40.0, 1.0) },
    Item { cat: 1, key: "corner_radius", label: "Cantos fechada", kind: sl(0.0, 30.0, 1.0) },
    Item { cat: 1, key: "expanded_corner_radius", label: "Cantos aberta", kind: sl(0.0, 50.0, 1.0) },
    Item { cat: 1, key: "offset_y", label: "Distância do topo (ilha)", kind: sl(0.0, 80.0, 1.0) },
    Item { cat: 1, key: "position_x", label: "Posição na tela", kind: sl(0.0, 1.0, 0.01) },
    Item { cat: 1, key: "lock_position", label: "Travar (não arrastar)", kind: Kind::Toggle },
    Item { cat: 1, key: "notch_ear_radius", label: "Curvas do topo (notch)", kind: sl(0.0, 24.0, 1.0) },
    // Comportamento
    Item { cat: 2, key: "hover_delay_ms", label: "Espera para abrir (ms)", kind: sl(0.0, 1000.0, 10.0) },
    Item { cat: 2, key: "leave_delay_ms", label: "Espera para fechar (ms)", kind: sl(0.0, 2000.0, 10.0) },
    Item { cat: 2, key: "animation_ms", label: "Duração da animação (ms)", kind: sl(80.0, 800.0, 10.0) },
    Item { cat: 2, key: "animations", label: "Animações na ilha fechada", kind: Kind::Toggle },
    Item { cat: 2, key: "face", label: "Rostinho na ilha", kind: Kind::Toggle },
    Item { cat: 2, key: "face_routine", label: "Rostinho com rotina (dorme, comemora)", kind: Kind::Toggle },
    Item { cat: 3, key: "face_music", label: "Rostinho dança com a música", kind: Kind::Toggle },
    Item { cat: 2, key: "face_weather", label: "Rostinho com o clima (chuva, calor, frio)", kind: Kind::Toggle },
    Item { cat: 2, key: "face_sleep_min", label: "Dorme depois de (min parado, 0 = não)", kind: sl(0.0, 60.0, 5.0) },
    Item { cat: 2, key: "app_accent", label: "Cor segue o app em foco", kind: Kind::Toggle },
    Item { cat: 2, key: "fps", label: "Quadros por segundo", kind: sl(30.0, 240.0, 10.0) },
    Item { cat: 2, key: "hide_in_fullscreen", label: "Mudar em tela cheia (jogos)", kind: Kind::Toggle },
    Item { cat: 2, key: "fullscreen_mode", label: "Em tela cheia", kind: Kind::Choice(FULLSCREEN) },
    Item { cat: 2, key: "strip_position", label: "Posição da faixa de FPS", kind: Kind::Choice(STRIP_POS) },
    Item { cat: 2, key: "video_face", label: "Vídeo em tela cheia: só o rostinho", kind: Kind::Toggle },
    Item { cat: 2, key: "not_game_apps", label: "Apps de trabalho em tela cheia (ilha normal)", kind: Kind::Text { secret: false } },
    Item { cat: 2, key: "video_apps", label: "Apps de vídeo", kind: Kind::Text { secret: false } },
    Item { cat: 2, key: "game_summary", label: "Resumo ao sair do jogo", kind: Kind::Toggle },
    Item { cat: 2, key: "strip_low", label: "Faixa: 1% low", kind: Kind::Toggle },
    Item { cat: 2, key: "strip_graph", label: "Faixa: gráfico dos quadros", kind: Kind::Toggle },
    Item { cat: 2, key: "strip_cpu", label: "Faixa: CPU", kind: Kind::Toggle },
    Item { cat: 2, key: "strip_gpu", label: "Faixa: GPU (uso e °C)", kind: Kind::Toggle },
    Item { cat: 2, key: "strip_vram", label: "Faixa: memória de vídeo", kind: Kind::Toggle },
    Item { cat: 2, key: "strip_ram", label: "Faixa: RAM", kind: Kind::Toggle },
    Item { cat: 2, key: "", label: "Leitura de FPS (uma vez)", kind: Kind::Button(Btn::FpsPermission) },
    Item { cat: 2, key: "auto_hide", label: "Esconder até o mouse encostar no topo", kind: Kind::Toggle },
    Item { cat: 2, key: "hide_for_apps", label: "Esconder a ilha com estes apps na frente (ex.: resolve)", kind: Kind::Text { secret: false } },
    Item { cat: 2, key: "marquee", label: "Título rolando", kind: Kind::Toggle },
    Item { cat: 2, key: "marquee_speed", label: "Velocidade do título", kind: sl(10.0, 90.0, 1.0) },
    Item { cat: 2, key: "marquee_loops", label: "Voltas do título", kind: sl(1.0, 6.0, 1.0) },
    // Música
    Item { cat: 3, key: "modules.media", label: "Mostrar música", kind: Kind::Toggle },
    Item { cat: 3, key: "modules.progress", label: "Barra de progresso", kind: Kind::Toggle },
    Item { cat: 3, key: "lyrics", label: "Letras sincronizadas (LRCLIB)", kind: Kind::Toggle },
    Item { cat: 3, key: "spotify_client_id", label: "Spotify: Client ID", kind: Kind::Text { secret: false } },
    Item { cat: 3, key: "", label: "Spotify (curtir, fila)", kind: Kind::Button(Btn::Spotify) },
    Item { cat: 3, key: "lyrics_in_island", label: "Letra na ilha fechada", kind: Kind::Toggle },
    Item { cat: 3, key: "collapsed_lyrics_width", label: "Largura com letra", kind: sl(200.0, 600.0, 2.0) },
    // Pop-ups
    Item { cat: 4, key: "osd_volume", label: "Pop-up de volume", kind: Kind::Toggle },
    Item { cat: 4, key: "osd_brightness", label: "Pop-up de brilho", kind: Kind::Toggle },
    Item { cat: 4, key: "replace_volume_keys", label: "Esconder o pop-up do Windows", kind: Kind::Toggle },
    Item { cat: 4, key: "wheel_volume", label: "Roda do mouse muda o volume", kind: Kind::Toggle },
    Item { cat: 4, key: "wheel_target", label: "Volume da roda", kind: Kind::Choice(WHEEL) },
    Item { cat: 4, key: "osd_ms", label: "Tempo do pop-up (ms)", kind: sl(500.0, 5000.0, 100.0) },
    Item { cat: 4, key: "notice_bluetooth", label: "Aviso de Bluetooth", kind: Kind::Toggle },
    Item { cat: 4, key: "notice_notifications", label: "Aviso de notificação", kind: Kind::Toggle },
    Item { cat: 4, key: "notice_ms", label: "Tempo do aviso (ms)", kind: sl(1000.0, 10000.0, 250.0) },
    Item { cat: 4, key: "claude_notices", label: "Avisos do Claude Code", kind: Kind::Toggle },
    Item { cat: 4, key: "claude_when_focused", label: "Claude: avisar mesmo na frente", kind: Kind::Toggle },
    Item { cat: 4, key: "claude_activity", label: "Mostrar o que o Claude faz", kind: Kind::Toggle },
    Item { cat: 4, key: "notice_privacy", label: "Aviso de câmera e microfone", kind: Kind::Toggle },
    Item { cat: 4, key: "notice_transfers", label: "Aviso de download concluído", kind: Kind::Toggle },
    Item { cat: 4, key: "battery_notices", label: "Aviso de bateria (fone, controle)", kind: Kind::Toggle },
    Item { cat: 5, key: "github_status", label: "Status do GitHub Actions", kind: Kind::Toggle },
    Item { cat: 5, key: "timer_minutes", label: "Timer rápido (min)", kind: sl(1.0, 120.0, 1.0) },
    Item { cat: 5, key: "privacy_dots", label: "Pontinhos de câmera e microfone", kind: Kind::Toggle },
    Item { cat: 5, key: "shelf", label: "Prateleira de arquivos", kind: Kind::Toggle },
    Item { cat: 5, key: "ssh", label: "Aba SSH (conexões salvas)", kind: Kind::Toggle },
    Item { cat: 5, key: "phone", label: "Celular (KDE Connect)", kind: Kind::Toggle },
    Item { cat: 5, key: "ha_url", label: "Home Assistant: endereço (ex.: homeassistant.local:8123)", kind: Kind::Text { secret: false } },
    Item { cat: 5, key: "ha_token", label: "Home Assistant: token de longa duração", kind: Kind::Text { secret: true } },
    Item { cat: 5, key: "ha_entities", label: "Home Assistant: botões (light.sala, switch.tomada)", kind: Kind::Text { secret: false } },
    Item { cat: 5, key: "ha_doorbell", label: "Home Assistant: campainha (binary_sensor ou event)", kind: Kind::Text { secret: false } },
    Item { cat: 5, key: "discord", label: "Aba do Discord (call, mutar)", kind: Kind::Toggle },
    Item { cat: 5, key: "obs", label: "Modo live seguro (OBS)", kind: Kind::Toggle },
    Item { cat: 5, key: "obs_password", label: "OBS: senha do WebSocket (se houver)", kind: Kind::Text { secret: true } },
    Item { cat: 5, key: "discord_client_id", label: "Discord: Client ID do app", kind: Kind::Text { secret: false } },
    Item { cat: 5, key: "discord_client_secret", label: "Discord: Client Secret", kind: Kind::Text { secret: true } },
    Item { cat: 5, key: "phone_notices", label: "Avisos do celular", kind: Kind::Toggle },
    Item { cat: 5, key: "transfers", label: "Progresso de downloads e cópias", kind: Kind::Toggle },
    Item { cat: 5, key: "game_downloads", label: "Downloads da Steam e da Epic", kind: Kind::Toggle },
    // Módulos
    Item { cat: 5, key: "modules.system", label: "CPU e RAM", kind: Kind::Toggle },
    Item { cat: 5, key: "modules.battery", label: "Bateria", kind: Kind::Toggle },
    Item { cat: 5, key: "modules.clock", label: "Relógio", kind: Kind::Toggle },
    Item { cat: 5, key: "modules.today", label: "Aba Hoje (clima e agenda)", kind: Kind::Toggle },
    Item { cat: 5, key: "modules.bluetooth", label: "Bluetooth", kind: Kind::Toggle },
    Item { cat: 5, key: "modules.network", label: "Rede", kind: Kind::Toggle },
    Item { cat: 5, key: "modules.focus", label: "Timer de foco", kind: Kind::Toggle },
    Item { cat: 5, key: "focus_minutes", label: "Minutos de foco", kind: sl(5.0, 120.0, 5.0) },
    Item { cat: 5, key: "pomodoro", label: "Pomodoro (pausas depois do foco)", kind: Kind::Toggle },
    Item { cat: 5, key: "short_break_min", label: "Pausa curta (min)", kind: sl(1.0, 30.0, 1.0) },
    Item { cat: 5, key: "long_break_min", label: "Pausa longa (min)", kind: sl(5.0, 60.0, 5.0) },
    Item { cat: 5, key: "pomodoro_cycles", label: "Ciclos até a pausa longa", kind: sl(2.0, 8.0, 1.0) },
    Item { cat: 5, key: "break_auto_start", label: "Pausa começa sozinha", kind: Kind::Toggle },
    Item { cat: 5, key: "focus_silence", label: "Silenciar avisos durante o foco", kind: Kind::Toggle },
    Item { cat: 5, key: "modules.notifications", label: "Notificações", kind: Kind::Toggle },
    Item { cat: 5, key: "notes", label: "Aba Notas", kind: Kind::Toggle },
    Item { cat: 5, key: "break_reminder", label: "Lembrete de pausa", kind: Kind::Toggle },
    Item { cat: 5, key: "break_minutes", label: "Pausa a cada (min)", kind: sl(15.0, 120.0, 5.0) },
    Item { cat: 5, key: "water_min", label: "Beber água a cada (min, 0 = não)", kind: sl(0.0, 180.0, 15.0) },
    Item { cat: 5, key: "eyes_min", label: "20-20-20 a cada (min, 0 = não)", kind: sl(0.0, 60.0, 5.0) },
    Item { cat: 5, key: "layout_launch", label: "Layout de janelas abre o que falta", kind: Kind::Toggle },
    Item { cat: 5, key: "profile", label: "Perfil", kind: Kind::Choice(PROFILE) },
    Item { cat: 5, key: "quiet_in_games", label: "Sem avisos durante jogos", kind: Kind::Toggle },
    Item { cat: 5, key: "meeting_mode", label: "Modo reunião (tempo e mudo)", kind: Kind::Toggle },
    Item { cat: 5, key: "charge_animation", label: "Animação ao carregar", kind: Kind::Toggle },
    Item { cat: 5, key: "quick_capture", label: "Captura de tela na Prateleira", kind: Kind::Toggle },
    Item { cat: 5, key: "net_speed", label: "Velocidade da rede", kind: Kind::Toggle },
    Item { cat: 5, key: "morning_summary", label: "Resumo da manhã", kind: Kind::Toggle },
    Item { cat: 5, key: "temps", label: "Temperatura da GPU (Controles)", kind: Kind::Toggle },
    Item { cat: 5, key: "temp_alert_c", label: "Avisar GPU acima de (°C, 0 = não)", kind: sl(0.0, 100.0, 5.0) },
    Item { cat: 5, key: "downloads_to_shelf", label: "Downloads prontos na Prateleira", kind: Kind::Toggle },
    Item { cat: 5, key: "currency", label: "Lançador: cotação de moedas", kind: Kind::Toggle },
    Item { cat: 5, key: "translate", label: "Lançador: tradução (MyMemory)", kind: Kind::Toggle },
    // Clima e agenda
    Item { cat: 6, key: "weather_city", label: "Cidade do clima", kind: Kind::Text { secret: false } },
    Item { cat: 6, key: "rain_alert", label: "Avisar quando a chuva estiver chegando", kind: Kind::Toggle },
    Item { cat: 6, key: "quotes", label: "Cotações (USD, EUR, BTC; vazio = não)", kind: Kind::Text { secret: false } },
    Item { cat: 6, key: "quote_badge", label: "Cotação no selo da ilha (ex.: USD)", kind: Kind::Text { secret: false } },
    Item { cat: 6, key: "quote_alerts", label: "Avisar cotação (ex.: USD > 5,80)", kind: Kind::Text { secret: false } },
    Item { cat: 6, key: "football_team", label: "Placar: seu time (vazio = não)", kind: Kind::Text { secret: false } },
    Item { cat: 6, key: "football_leagues", label: "Placar: ligas (ESPN)", kind: Kind::Text { secret: false } },
    Item { cat: 6, key: "countdowns", label: "Contagens (Nome=dd/mm | ...)", kind: Kind::Text { secret: false } },
    Item { cat: 6, key: "countdown_days", label: "Mostrar contagem faltando até (dias)", kind: sl(1.0, 90.0, 1.0) },
    Item { cat: 6, key: "google_client_id", label: "Google: ID do cliente", kind: Kind::Text { secret: false } },
    Item { cat: 6, key: "google_client_secret", label: "Google: chave secreta", kind: Kind::Text { secret: true } },
    Item { cat: 6, key: "calendar_reminder_min", label: "Aviso antes do evento (min)", kind: sl(0.0, 60.0, 5.0) },
    Item { cat: 6, key: "calendar_reminder_repeat_min", label: "Repetir o aviso a cada (min)", kind: sl(0.0, 15.0, 1.0) },
    Item { cat: 6, key: "meeting_join_min", label: "Aviso Entrar na reunião (min antes)", kind: sl(0.0, 15.0, 1.0) },
    Item { cat: 6, key: "event_countdown_min", label: "Contagem na ilha antes do evento (min)", kind: sl(0.0, 60.0, 5.0) },
    Item { cat: 6, key: "", label: "Google Agenda", kind: Kind::Button(Btn::Calendar) },
    // Avançado
    // Dock
    Item { cat: 7, key: "dock", label: "Dock embaixo (apps fixados e abertos)", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_hide_taskbar", label: "Esconder a barra de tarefas do Windows", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_align", label: "Posição", kind: Kind::Choice(DOCK_ALIGN) },
    Item { cat: 7, key: "dock_theme", label: "Tema", kind: Kind::Choice(DOCK_THEME) },
    Item { cat: 7, key: "dock_blur", label: "Desfoque acrílico atrás", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_icon_size", label: "Tamanho dos ícones", kind: sl(32.0, 80.0, 2.0) },
    Item { cat: 7, key: "dock_magnify", label: "Ícone cresce com o mouse em cima", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_magnify_size", label: "Quanto cresce", kind: sl(1.1, 2.2, 0.1) },
    Item { cat: 7, key: "dock_opacity", label: "Opacidade do fundo", kind: sl(0.2, 1.0, 0.05) },
    Item { cat: 7, key: "dock_radius", label: "Cantos arredondados", kind: sl(0.0, 40.0, 1.0) },
    Item { cat: 7, key: "dock_margin", label: "Distância da borda", kind: sl(0.0, 40.0, 1.0) },
    Item { cat: 7, key: "dock_autohide", label: "Esconder sozinha (aparece com o mouse embaixo)", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_reserve", label: "Janelas maximizadas param em cima da dock", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_running", label: "Mostrar apps abertos não fixados", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_labels", label: "Nome do app ao passar o mouse", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_peek", label: "Miniaturas das janelas ao parar o mouse", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_cover", label: "Ícone da música vira a capa girando", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_badges", label: "Número de notificações no ícone", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_progress", label: "Barra de progresso no ícone (downloads, cópias, jogos)", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_hotkeys", label: "Win+1…9 abre o app da dock", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_trash", label: "Lixeira na ponta", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_tray", label: "Botão da bandeja (Wi-Fi, som, ícones do Windows)", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_clock", label: "Relógio na ponta (clique abre o calendário)", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_reflection", label: "Reflexo dos ícones", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_genie", label: "Animação de abrir saindo do ícone", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_desktop", label: "Botão de mostrar a área de trabalho", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_focus_hide", label: "Esconder a dock durante o foco", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_load", label: "Anel nos apps pesando (CPU/memória)", kind: Kind::Toggle },
    Item { cat: 7, key: "music_color", label: "Ilha e dock com a cor da capa tocando", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_groups", label: "Grupos (Nome = caminho, caminho; Outro = ...)", kind: Kind::Text { secret: false } },
    Item { cat: 7, key: "dock_launcher", label: "Botão da Ilhota (lançador) no começo", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_files", label: "Botão do explorador da Ilhota ao lado", kind: Kind::Toggle },
    Item { cat: 7, key: "dock_apps", label: "Fixados (caminhos separados por |)", kind: Kind::Text { secret: false } },
    Item { cat: 8, key: "start_with_windows", label: "Iniciar com o Windows", kind: Kind::Toggle },
    Item { cat: 8, key: "auto_update", label: "Atualizar sozinha", kind: Kind::Toggle },
    Item { cat: 8, key: "explorer_hotkey", label: "Atalho do explorador", kind: Kind::Text { secret: false } },
    Item { cat: 8, key: "own_explorer", label: "Abrir pastas e Win+E no explorador da Ilhota", kind: Kind::Toggle },
    Item { cat: 8, key: "launcher_hotkey", label: "Atalho do lançador", kind: Kind::Text { secret: false } },
    Item { cat: 8, key: "ocr_hotkey", label: "Atalho: texto da tela (OCR)", kind: Kind::Text { secret: false } },
    Item { cat: 8, key: "color_hotkey", label: "Atalho: conta-gotas", kind: Kind::Text { secret: false } },
    Item { cat: 8, key: "audio_out_hotkey", label: "Atalho: trocar saída de som", kind: Kind::Text { secret: false } },
    Item { cat: 8, key: "audio_outputs", label: "Saídas que alternam (vazio = todas)", kind: Kind::Text { secret: false } },
    Item { cat: 8, key: "claude_api_key", label: "Claude: chave da API (? no lançador)", kind: Kind::Text { secret: true } },
    Item { cat: 8, key: "claude_model", label: "Claude: modelo", kind: Kind::Text { secret: false } },
    Item { cat: 8, key: "launcher_clipboard", label: "Histórico do copiar (lançador)", kind: Kind::Toggle },
    Item { cat: 8, key: "launcher_learn", label: "Lançador aprende o que você abre", kind: Kind::Toggle },
    Item { cat: 8, key: "launcher_recent", label: "Lançador: recentes com a busca vazia", kind: Kind::Toggle },
    Item { cat: 8, key: "api_enabled", label: "API local para scripts", kind: Kind::Toggle },
    Item { cat: 8, key: "github_repos", label: "GitHub: repositórios (dono/repo)", kind: Kind::Text { secret: false } },
    Item { cat: 8, key: "github_token", label: "GitHub: token (opcional)", kind: Kind::Text { secret: true } },
    Item { cat: 8, key: "api_port", label: "Porta da API (reinicie)", kind: Kind::Number },
    Item { cat: 8, key: "", label: "Arquivo de configuração", kind: Kind::Button(Btn::OpenFile) },
    Item { cat: 8, key: "", label: "Restaurar o padrão", kind: Kind::Button(Btn::Defaults) },
];

/// Chaves que guardam inteiros (u32/u16) no Config.
fn is_int(key: &str) -> bool {
    key.ends_with("_ms") || matches!(key, "marquee_loops" | "focus_minutes" | "short_break_min" | "long_break_min" | "pomodoro_cycles" | "break_minutes" | "water_min" | "eyes_min" | "countdown_days" | "face_sleep_min" | "event_countdown_min" | "meeting_join_min" | "temp_alert_c" | "calendar_reminder_min" | "calendar_reminder_repeat_min" | "api_port")
}

fn pointer(key: &str) -> String {
    format!("/{}", key.replace('.', "/"))
}

pub fn get(cfg: &Config, key: &str) -> Value {
    serde_json::to_value(cfg).ok().and_then(|v| v.pointer(&pointer(key)).cloned()).unwrap_or(Value::Null)
}

/// Devolve a config com `key` trocada, ou `None` se o valor não serve.
pub fn set(cfg: &Config, key: &str, val: Value) -> Option<Config> {
    let mut v = serde_json::to_value(cfg).ok()?;
    *v.pointer_mut(&pointer(key))? = val;
    serde_json::from_value(v).ok()
}

pub fn slider_value(key: &str, raw: f32, min: f32, max: f32, step: f32) -> Value {
    let v = ((raw.clamp(min, max) - min) / step).round() * step + min;
    let v = v.clamp(min, max);
    if is_int(key) {
        Value::from(v.round() as u64)
    } else {
        Value::from(((v as f64) * 1000.0).round() / 1000.0)
    }
}

/// Valor digitado num campo → JSON do tipo certo.
pub fn text_value(item: &Item, text: &str) -> Option<Value> {
    match item.kind {
        Kind::Number => text.trim().parse::<u64>().ok().map(Value::from),
        Kind::Color => {
            let h = text.trim().trim_start_matches('#');
            (matches!(h.len(), 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit())).then(|| Value::from(format!("#{}", h.to_uppercase())))
        }
        _ => Some(Value::from(text.to_string())),
    }
}

pub fn display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// Grava as chaves mudadas no config.toml, preservando comentários e ordem.
pub fn save(cfg: &Config, keys: &[&str]) -> Result<(), String> {
    save_to(&config::path(), cfg, keys)
}

fn save_to(path: &std::path::Path, cfg: &Config, keys: &[&str]) -> Result<(), String> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|_| config::DEFAULT_FILE.to_string());
    let mut doc = text.parse::<toml_edit::DocumentMut>().map_err(|e| e.to_string())?;
    for key in keys {
        let val = get(cfg, key);
        let tv = match &val {
            Value::Bool(b) => toml_edit::value(*b),
            Value::Number(n) if n.is_u64() || n.is_i64() => toml_edit::value(n.as_i64().unwrap_or(0)),
            Value::Number(n) => {
                let f = n.as_f64().unwrap_or(0.0);
                if f.fract() == 0.0 && !key.contains("opacity") && !key.contains("strength") {
                    toml_edit::value(f as i64)
                } else {
                    toml_edit::value(f)
                }
            }
            Value::String(s) => toml_edit::value(s.clone()),
            Value::Array(a) => toml_edit::value(a.iter().filter_map(|x| x.as_str()).collect::<toml_edit::Array>()),
            _ => continue,
        };
        let parts: Vec<&str> = key.split('.').collect();
        match parts.as_slice() {
            [k] => {
                // preserva o comentário da linha, se houver
                if let Some(old) = doc.get_mut(k).and_then(|i| i.as_value_mut()) {
                    let decor = old.decor().clone();
                    let mut nv = tv.into_value().unwrap();
                    *nv.decor_mut() = decor;
                    *old = nv;
                } else {
                    doc[*k] = tv;
                }
            }
            [t, k] => {
                if !doc.contains_key(t) {
                    doc[*t] = toml_edit::table();
                }
                if let Some(old) = doc[*t].get_mut(k).and_then(|i| i.as_value_mut()) {
                    let decor = old.decor().clone();
                    let mut nv = tv.into_value().unwrap();
                    *nv.decor_mut() = decor;
                    *old = nv;
                } else {
                    doc[*t][*k] = tv;
                }
            }
            _ => {}
        }
    }
    std::fs::write(path, doc.to_string()).map_err(|e| e.to_string())
}

// ---------- estado e desenho ----------

#[derive(Clone, Debug, Default)]
pub struct View {
    pub cat: usize,
    pub scroll: f32,
    /// Campo de texto em edição: (item, texto, cursor em caracteres).
    pub editing: Option<(usize, String, usize)>,
    /// Texto do botão do Google Agenda (depende do estado da conexão).
    pub calendar_label: String,
    pub spotify_label: String,
    /// Extensões por pasta (aba Extensões).
    pub extensoes: Vec<crate::extensoes::Info>,
}

pub fn items_in(cat: usize) -> impl Iterator<Item = (usize, &'static Item)> {
    ITEMS.iter().enumerate().filter(move |(_, it)| it.cat == cat)
}

fn has_preview(cat: usize) -> bool {
    cat <= 1
}

/// Altura total do conteúdo da categoria (para limitar a rolagem).
pub fn content_height(cat: usize) -> f32 {
    let n = if cat == EXT_CAT { EXT_MAX + 1 } else { items_in(cat).count() } as f32;
    n * ROW_H + if has_preview(cat) { PREVIEW_H } else { 0.0 } + 8.0
}

pub fn max_scroll(cat: usize, s: f32) -> f32 {
    ((content_height(cat) - (PANEL_H - HEADER_H - 16.0)) * s).max(0.0)
}

const PRESETS: [&str; 7] = ["#5AC8FA", "#FF6B6B", "#FFD166", "#06D6A0", "#B388FF", "#FF8FAB", "#FFFFFF"];

#[allow(clippy::too_many_arguments)]
pub fn draw(r: &mut Renderer, cfg: &Config, t: &Theme, isl: Rect, alpha: f32, v: &View, hovered: Option<Action>, live: bool) -> Vec<(Rect, Action)> {
    let s = r.scale;
    let a = alpha;
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let track = with_alpha(t.track, a);
    let accent = with_alpha(t.accent, a);
    let mut hits = Vec::new();
    let pad = 18.0 * s;

    // cabeçalho
    let head = Rect::new(isl.x + pad, isl.y + 10.0 * s, isl.w - pad * 2.0, HEADER_H * s - 10.0 * s);
    r.text("Configurações", head, 15.0 * s, fg, Align::Left, true);
    let close = Rect::new(head.x + head.w - 30.0 * s, head.y + (head.h - 30.0 * s) / 2.0, 30.0 * s, 30.0 * s);
    if hovered == Some(Action::SettingsClose) {
        r.circle(close.x + close.w / 2.0, close.y + close.h / 2.0, 15.0 * s, track);
    }
    r.icon('\u{E711}', close, 11.0 * s, fg);
    if live {
        hits.push((close, Action::SettingsClose));
    }

    // barra lateral
    let top = isl.y + HEADER_H * s;
    let side = Rect::new(isl.x + 10.0 * s, top, SIDEBAR_W * s, isl.h - HEADER_H * s - 12.0 * s);
    for (i, name) in CATS.iter().enumerate() {
        let rr = Rect::new(side.x, side.y + i as f32 * 34.0 * s, side.w, 30.0 * s);
        let act = Action::SettingsCat(i as u8);
        if v.cat == i {
            r.round_rect(rr, 10.0 * s, with_alpha(t.track, a * 1.8));
        } else if hovered == Some(act) {
            r.round_rect(rr, 10.0 * s, track);
        }
        r.text(name, Rect::new(rr.x + 12.0 * s, rr.y, rr.w - 16.0 * s, rr.h), 12.5 * s, if v.cat == i { fg } else { dim }, Align::Left, v.cat == i);
        if live {
            hits.push((rr, act));
        }
    }

    // conteúdo (com rolagem e clip)
    let content = Rect::new(side.x + side.w + 14.0 * s, top, isl.x + isl.w - pad - (side.x + side.w + 14.0 * s), isl.h - HEADER_H * s - 12.0 * s);
    r.push_clip(content);
    let mut y = content.y - v.scroll;

    if has_preview(v.cat) {
        preview(r, cfg, t, Rect::new(content.x, y, content.w, PREVIEW_H * s - 10.0 * s), a);
        y += PREVIEW_H * s;
    }

    let ctl_w = 190.0 * s;
    for (idx, it) in items_in(v.cat) {
        let row = Rect::new(content.x, y, content.w, ROW_H * s);
        y += ROW_H * s;
        if row.y + row.h < content.y || row.y > content.y + content.h {
            continue;
        }
        let visible = live && row.y >= content.y - 1.0 && row.y + row.h <= content.y + content.h + 1.0;
        r.text(it.label, Rect::new(row.x, row.y, row.w - ctl_w - 10.0 * s, row.h), 12.5 * s, fg, Align::Left, false);
        let ctl = Rect::new(row.x + row.w - ctl_w, row.y + 5.0 * s, ctl_w, row.h - 10.0 * s);
        let val = if it.key.is_empty() { Value::Null } else { get(cfg, it.key) };
        let id = idx as u16;
        match it.kind {
            Kind::Toggle => {
                let on = val.as_bool().unwrap_or(false);
                let tw = 40.0 * s;
                let th = 22.0 * s;
                let tr = Rect::new(ctl.x + ctl.w - tw, ctl.y + (ctl.h - th) / 2.0, tw, th);
                r.round_rect(tr, th / 2.0, if on { accent } else { with_alpha(t.track, a * 2.0) });
                let kx = if on { tr.x + tr.w - th / 2.0 } else { tr.x + th / 2.0 };
                r.circle(kx, tr.y + th / 2.0, th / 2.0 - 3.0 * s, if on { [0.0, 0.0, 0.0, a] } else { fg });
                if visible {
                    hits.push((row, Action::SettingsItem(id)));
                }
            }
            Kind::Slider { min, max, .. } => {
                let x = val.as_f64().unwrap_or(min as f64) as f32;
                let vw = 46.0 * s;
                let bar = Rect::new(ctl.x, ctl.y, ctl.w - vw - 6.0 * s, ctl.h);
                let bh = 4.0 * s;
                let by = bar.y + (bar.h - bh) / 2.0;
                let frac = ((x - min) / (max - min)).clamp(0.0, 1.0);
                r.round_rect(Rect::new(bar.x, by, bar.w, bh), bh / 2.0, with_alpha(t.track, a * 2.0));
                r.round_rect(Rect::new(bar.x, by, (bar.w * frac).max(bh), bh), bh / 2.0, accent);
                let hot = hovered == Some(Action::SettingsSlider(id));
                r.circle(bar.x + bar.w * frac, by + bh / 2.0, if hot { 8.0 } else { 7.0 } * s, fg);
                let shown = if max <= 1.0 { format!("{:.0}%", x * 100.0) } else { format!("{x:.0}") };
                r.text(&shown, Rect::new(bar.x + bar.w + 6.0 * s, ctl.y, vw, ctl.h), 12.0 * s, dim, Align::Right, false);
                if visible {
                    hits.push((bar.inflate(4.0 * s), Action::SettingsSlider(id)));
                }
            }
            Kind::Choice(opts) => {
                let cur = display(&val);
                let n = opts.len() as f32;
                let gap = 4.0 * s;
                let w = (ctl.w - gap * (n - 1.0)) / n;
                for (j, (value, label)) in opts.iter().enumerate() {
                    let cr = Rect::new(ctl.x + j as f32 * (w + gap), ctl.y, w, ctl.h);
                    let sel = cur == *value;
                    let act = Action::SettingsChoice(id, j as u8);
                    r.round_rect(cr, ctl.h / 2.0, if sel { accent } else { with_alpha(t.track, a * if hovered == Some(act) { 2.2 } else { 1.4 }) });
                    r.text(label, cr, 11.5 * s, if sel { [0.0, 0.0, 0.0, a] } else { fg }, Align::Center, sel);
                    if visible {
                        hits.push((cr, act));
                    }
                }
            }
            Kind::Text { .. } | Kind::Number => {
                let secret = matches!(it.kind, Kind::Text { secret: true });
                text_box(r, t, a, ctl, idx, &val, secret, v, &mut hits, visible, hovered);
            }
            Kind::Color => {
                // amostra + campo hex + cores prontas
                let sw = ctl.h;
                let col = crate::config::parse_color(&display(&val));
                let box_w = 92.0 * s;
                let tb = Rect::new(ctl.x + ctl.w - box_w, ctl.y, box_w, ctl.h);
                text_box(r, t, a, tb, idx, &val, false, v, &mut hits, visible, hovered);
                r.round_rect(Rect::new(tb.x - sw - 6.0 * s, ctl.y, sw, sw), sw / 2.0, with_alpha(col, a));
                if it.key != "colors.background" {
                    let ps = 14.0 * s;
                    let mut px = tb.x - sw - 12.0 * s - PRESETS.len() as f32 * (ps + 4.0 * s);
                    for (j, p) in PRESETS.iter().enumerate() {
                        let pr = Rect::new(px, ctl.y + (ctl.h - ps) / 2.0, ps, ps);
                        r.round_rect(pr, ps / 2.0, with_alpha(crate::config::parse_color(p), a));
                        if visible {
                            hits.push((pr.inflate(2.0 * s), Action::SettingsPreset(id, j as u8)));
                        }
                        px += ps + 4.0 * s;
                    }
                }
            }
            Kind::Button(b) => {
                let tema;
                let label = match b {
                    Btn::Tema => {
                        tema = crate::tema::atual(cfg);
                        tema
                    }
                    Btn::Calendar => v.calendar_label.as_str(),
                    Btn::OpenFile => "Abrir arquivo",
                    Btn::Defaults => "Restaurar",
                    Btn::FpsPermission => "Permitir (admin)",
                    Btn::Spotify => v.spotify_label.as_str(),
                };
                let act = Action::SettingsItem(id);
                r.round_rect(ctl, ctl.h / 2.0, with_alpha(t.track, a * if hovered == Some(act) { 2.4 } else { 1.6 }));
                r.text(label, ctl, 12.0 * s, fg, Align::Center, true);
                if visible {
                    hits.push((ctl, act));
                }
            }
        }
    }
    if v.cat == EXT_CAT {
        if v.extensoes.is_empty() {
            r.text("Nenhuma extensão. Digite \"extensoes\" no lançador para abrir a pasta.", Rect::new(content.x, y, content.w, ROW_H * s), 12.0 * s, dim, Align::Left, false);
        }
        for (i, e) in v.extensoes.iter().take(EXT_MAX).enumerate() {
            let row = Rect::new(content.x, y, content.w, ROW_H * s);
            y += ROW_H * s;
            r.text(&e.nome, Rect::new(row.x, row.y, row.w - 60.0 * s, 20.0 * s), 12.5 * s, fg, Align::Left, false);
            let sub = match &e.comando {
                Some(c) => format!("comando: {c}"),
                None => "sem comando no lançador".to_string(),
            };
            r.text(&sub, Rect::new(row.x, row.y + 18.0 * s, row.w - 60.0 * s, 16.0 * s), 10.5 * s, dim, Align::Left, false);
            let (tw, th) = (40.0 * s, 22.0 * s);
            let tr = Rect::new(row.x + row.w - tw, row.y + (row.h - th) / 2.0, tw, th);
            r.round_rect(tr, th / 2.0, if e.ligada { accent } else { with_alpha(t.track, a * 2.0) });
            let kx = if e.ligada { tr.x + tr.w - th / 2.0 } else { tr.x + th / 2.0 };
            r.circle(kx, tr.y + th / 2.0, th / 2.0 - 3.0 * s, if e.ligada { [0.0, 0.0, 0.0, a] } else { fg });
            if live && row.y >= content.y - 1.0 && row.y + row.h <= content.y + content.h + 1.0 {
                hits.push((row, Action::SettingsExt(i as u8)));
            }
        }
    }
    r.pop_clip();

    // indicador de rolagem
    let ms = max_scroll(v.cat, s);
    if ms > 0.0 {
        let frac = content.h / (content.h + ms);
        let bh = content.h * frac;
        let by = content.y + (content.h - bh) * (v.scroll / ms);
        r.round_rect(Rect::new(isl.x + isl.w - 8.0 * s, by, 3.0 * s, bh), 1.5 * s, track);
    }
    hits
}

#[allow(clippy::too_many_arguments)]
fn text_box(r: &mut Renderer, t: &Theme, a: f32, rect: Rect, idx: usize, val: &Value, secret: bool, v: &View, hits: &mut Vec<(Rect, Action)>, visible: bool, hovered: Option<Action>) {
    let s = r.scale;
    let act = Action::SettingsText(idx as u16);
    let editing = v.editing.as_ref().filter(|(i, _, _)| *i == idx);
    let border = if editing.is_some() { with_alpha(t.accent, a) } else { with_alpha(t.track, a * if hovered == Some(act) { 2.6 } else { 1.8 }) };
    r.round_rect(rect, 8.0 * s, border);
    r.round_rect(rect.inflate(-1.5 * s), 7.0 * s, [0.0, 0.0, 0.0, 0.55 * a]);
    let inner = Rect::new(rect.x + 8.0 * s, rect.y, rect.w - 16.0 * s, rect.h);
    match editing {
        Some((_, text, caret)) => {
            let before: String = text.chars().take(*caret).collect();
            let tw = r.text_width(&before, 12.0 * s, false);
            // rola o texto para o cursor ficar visível
            let shift = (tw - inner.w + 4.0 * s).max(0.0);
            r.push_clip(inner);
            r.text_raw(text, inner.x - shift, inner.y, inner.h, 12.0 * s, with_alpha(t.fg, a), false);
            r.round_rect(Rect::new(inner.x - shift + tw, inner.y + 6.0 * s, 1.5 * s, inner.h - 12.0 * s), 0.0, with_alpha(t.accent, a));
            r.pop_clip();
        }
        None => {
            let mut shown = display(val);
            if secret && !shown.is_empty() {
                shown = "•".repeat(shown.chars().count().min(16));
            }
            if shown.is_empty() {
                r.text("vazio", inner, 12.0 * s, with_alpha(t.dim, a * 0.7), Align::Left, false);
            } else {
                r.text(&shown, inner, 12.0 * s, with_alpha(t.fg, a), Align::Left, false);
            }
        }
    }
    if visible {
        hits.push((rect, act));
    }
}

/// Miniatura da ilha fechada e aberta com a config atual.
fn preview(r: &mut Renderer, cfg: &Config, t: &Theme, area: Rect, a: f32) {
    let s = r.scale;
    r.round_rect(area, 14.0 * s, with_alpha([0.45, 0.5, 0.6, 1.0], 0.35 * a));
    let k = 0.42; // escala da miniatura
    let notch = cfg.mode == crate::config::Mode::Notch;
    let shape = |w: f32, h: f32, rad: f32, cx: f32| {
        let w = w * s * k;
        let h = h * s * k;
        let y = area.y + if notch { 0.0 } else { cfg.offset_y * s * k + 6.0 * s };
        Shape {
            rect: Rect::new(cx - w / 2.0, y, w, h),
            top_r: if notch { 0.0 } else { rad * s * k },
            bottom_r: rad * s * k,
            ear_r: if notch { cfg.notch_ear_radius * s * k } else { 0.0 },
        }
    };
    let bg = with_alpha(t.bg, a);
    let left_c = area.x + area.w * 0.27;
    let right_c = area.x + area.w * 0.70;
    let c1 = shape(cfg.collapsed_media_width, cfg.collapsed_height, cfg.corner_radius, left_c);
    let c2 = shape(cfg.expanded_width, cfg.expanded_height, cfg.expanded_corner_radius, right_c);
    for sh in [&c1, &c2] {
        if cfg.shadow {
            r.shadow(sh, cfg.shadow_size * s * k, cfg.shadow_opacity * a);
        }
        r.fill_shape(sh, &Fill::Solid(bg));
    }
    // um pouco de conteúdo para dar escala
    let fg = with_alpha(t.fg, a);
    let acc = with_alpha(t.accent, a);
    let cr = c1.rect;
    r.round_rect(Rect::new(cr.x + 5.0 * s, cr.y + (cr.h - 9.0 * s) / 2.0, 9.0 * s, 9.0 * s), 2.5 * s, acc);
    r.round_rect(Rect::new(cr.x + 18.0 * s, cr.y + cr.h / 2.0 - 1.5 * s, cr.w * 0.5, 3.0 * s), 1.5 * s, with_alpha(t.fg, a * 0.6));
    let er = c2.rect;
    let art = (er.h * 0.45).min(er.w * 0.3);
    r.round_rect(Rect::new(er.x + 8.0 * s, er.y + 8.0 * s, art, art), 5.0 * s, acc);
    r.round_rect(Rect::new(er.x + 14.0 * s + art, er.y + 10.0 * s, er.w * 0.45, 4.0 * s), 2.0 * s, fg);
    r.round_rect(Rect::new(er.x + 14.0 * s + art, er.y + 18.0 * s, er.w * 0.3, 3.0 * s), 1.5 * s, with_alpha(t.fg, a * 0.5));
    r.text("fechada", Rect::new(left_c - 60.0 * s, area.y + area.h - 20.0 * s, 120.0 * s, 16.0 * s), 10.5 * s, with_alpha(t.dim, a), Align::Center, false);
    r.text("aberta", Rect::new(right_c - 60.0 * s, area.y + area.h - 20.0 * s, 120.0 * s, 16.0 * s), 10.5 * s, with_alpha(t.dim, a), Align::Center, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_set_roundtrip() {
        let c = Config::default();
        assert_eq!(get(&c, "colors.accent"), Value::from("#5AC8FA"));
        let c2 = set(&c, "modules.media", Value::from(false)).unwrap();
        assert!(!c2.modules.media);
        let c3 = set(&c, "hover_delay_ms", slider_value("hover_delay_ms", 333.0, 0.0, 1000.0, 10.0)).unwrap();
        assert_eq!(c3.hover_delay_ms, 330);
        let c4 = set(&c, "mode", Value::from("notch")).unwrap();
        assert_eq!(c4.mode, crate::config::Mode::Notch);
        assert!(set(&c, "mode", Value::from("banana")).is_none());
    }

    #[test]
    fn every_item_key_exists() {
        let c = Config::default();
        for it in ITEMS.iter().filter(|i| !i.key.is_empty()) {
            assert!(!get(&c, it.key).is_null(), "chave sem campo: {}", it.key);
        }
    }

    #[test]
    fn save_keeps_comments() {
        let dir = std::env::temp_dir().join(format!("ilhota-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("config.toml");
        std::fs::write(&p, config::DEFAULT_FILE).unwrap();
        let c = set(&Config::default(), "hover_delay_ms", Value::from(330u64)).unwrap();
        let c = set(&c, "colors.accent", Value::from("#FF6B6B")).unwrap();
        let c = set(&c, "shadow_opacity", Value::from(0.4)).unwrap();
        let c = set(&c, "modules.media", Value::from(false)).unwrap();
        save_to(&p, &c, &["hover_delay_ms", "colors.accent", "shadow_opacity", "modules.media"]).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("# Tempos em milissegundos."), "comentário sumiu");
        assert!(text.contains("# barra de progresso da música"), "comentário de linha sumiu");
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.hover_delay_ms, 330);
        assert_eq!(back.colors.accent, "#FF6B6B");
        assert!((back.shadow_opacity - 0.4).abs() < 1e-6);
        assert!(!back.modules.media);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn color_text() {
        let it = ITEMS.iter().find(|i| i.key == "colors.accent").unwrap();
        assert_eq!(text_value(it, "ff00aa"), Some(Value::from("#FF00AA")));
        assert_eq!(text_value(it, "nope"), None);
    }
}
