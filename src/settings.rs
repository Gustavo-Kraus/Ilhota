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
pub const PANEL_W: f32 = 640.0;
pub const PANEL_H: f32 = 470.0;
const HEADER_H: f32 = 50.0;
const SIDEBAR_W: f32 = 160.0;
const CAT_H: f32 = 31.0;
const ROW_H: f32 = 38.0;
/// Altura a mais de uma linha com explicação embaixo.
const HINT_H: f32 = 13.0;
const SEC_H: f32 = 30.0;
const PREVIEW_H: f32 = 118.0;
/// Índice de `View::editing` reservado para o campo de busca.
pub const SEARCH: usize = u16::MAX as usize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Subtítulo dentro da aba (sem valor).
    Section,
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
    RemotoParear,
    RemotoAparelhos,
}

#[derive(Clone, Copy)]
pub struct Item {
    pub cat: usize,
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// Explicação curta embaixo do rótulo ("" = nenhuma).
    pub hint: &'static str,
    /// Só aparece com esta chave ligada ("chave") ou com este valor ("chave=valor"); "" = sempre.
    pub dep: &'static str,
}

const fn it(cat: usize, key: &'static str, label: &'static str, kind: Kind) -> Item {
    Item { cat, key, label, kind, hint: "", dep: "" }
}

const fn sec(cat: usize, label: &'static str) -> Item {
    it(cat, "", label, Kind::Section)
}

impl Item {
    const fn h(self, hint: &'static str) -> Item {
        Item { hint, ..self }
    }
    const fn se(self, dep: &'static str) -> Item {
        Item { dep, ..self }
    }
}

/// Abas da barra lateral: (nome, ícone Segoe).
pub const CATS: [(&str, char); 13] = [
    ("Aparência", '\u{E790}'),
    ("Tamanho", '\u{E740}'),
    ("Ilha", '\u{E76E}'),
    ("Música", '\u{EC4F}'),
    ("Avisos", '\u{EA8F}'),
    ("Jogos", '\u{E7FC}'),
    ("Foco e saúde", '\u{E916}'),
    ("Hoje", '\u{E787}'),
    ("Dock", '\u{E7C4}'),
    ("Atalhos", '\u{E765}'),
    ("Integrações", '\u{E71B}'),
    ("Sistema", '\u{E770}'),
    ("Extensões", '\u{EA86}'),
];
const APAR: usize = 0;
const TAM: usize = 1;
const ILHA: usize = 2;
const MUS: usize = 3;
const AVI: usize = 4;
const JOGO: usize = 5;
const FOCO: usize = 6;
const HOJE: usize = 7;
pub const DOCK_CAT: usize = 8;
const ATAL: usize = 9;
const INTEG: usize = 10;
const SIST: usize = 11;
/// Categoria sem itens fixos: as linhas vêm de `View::extensoes`.
pub const EXT_CAT: usize = 12;

const fn sl(min: f32, max: f32, step: f32) -> Kind {
    Kind::Slider { min, max, step }
}
const T: Kind = Kind::Toggle;
const TX: Kind = Kind::Text { secret: false };
const PW: Kind = Kind::Text { secret: true };
const DK: usize = DOCK_CAT;

const MODE: &[(&str, &str)] = &[("island", "Ilha"), ("notch", "Notch")];
const WHEEL: &[(&str, &str)] = &[("app", "App tocando"), ("system", crate::platform::por_sistema("Windows", "Sistema"))];
const FULLSCREEN: &[(&str, &str)] = &[("strip", "Faixa de FPS"), ("hide", "Esconder")];
const STRIP_POS: &[(&str, &str)] = &[("top-left", "↖"), ("top", "↑"), ("top-right", "↗"), ("bottom-left", "↙"), ("bottom", "↓"), ("bottom-right", "↘")];
const DOCK_THEME: &[(&str, &str)] = &[("ilha", "Ilha"), ("escuro", "Escuro"), ("claro", "Claro"), ("vidro", "Vidro"), ("musica", "Música")];
const DOCK_ALIGN: &[(&str, &str)] = &[("left", "Esquerda"), ("center", "Centro"), ("right", "Direita")];
const PROFILE: &[(&str, &str)] = &[("normal", "Normal"), ("trabalho", "Trabalho"), ("jogo", "Jogo")];

pub const ITEMS: &[Item] = &[
    // ---------- Aparência ----------
    it(APAR, "mode", "Formato", Kind::Choice(MODE)).h("Ilha flutuando ou colada no topo, como um notch"),
    it(APAR, "", "Tema", Kind::Button(Btn::Tema)).h("Clique para o próximo; \"tema copiar\" no lançador compartilha o seu"),
    sec(APAR, "Cores"),
    it(APAR, "colors.background", "Fundo", Kind::Color),
    it(APAR, "colors.foreground", "Texto", Kind::Color),
    it(APAR, "colors.accent", "Destaque", Kind::Color),
    it(APAR, "colors.secondary", "Texto secundário", Kind::Color),
    it(APAR, "colors.track", "Trilhos e botões", Kind::Color).h("Fundo das barras, botões e campos"),
    it(APAR, "accent_from_art", "Destaque com a cor da capa", T).h("Usa a cor do álbum que está tocando"),
    it(APAR, "music_color", "Ilha e dock com a cor da capa", T).h("O fundo puxa a cor do álbum que está tocando"),
    it(APAR, "app_accent", "Destaque segue o app em foco", T).h("Muda para a cor do programa que está na frente"),
    it(APAR, "art_glow", "Brilho da capa no fundo", T),
    it(APAR, "art_glow_strength", "Força do brilho", sl(0.0, 1.0, 0.05)).se("art_glow"),
    sec(APAR, "Sombra e fonte"),
    it(APAR, "shadow", "Sombra", T),
    it(APAR, "shadow_size", "Tamanho da sombra", sl(0.0, 40.0, 1.0)).se("shadow"),
    it(APAR, "shadow_opacity", "Força da sombra", sl(0.0, 1.0, 0.05)).se("shadow"),
    it(APAR, "font_family", "Fonte", TX).h("Nome de uma fonte instalada, ex.: Segoe UI Variable"),
    // ---------- Tamanho ----------
    sec(TAM, "Fechada"),
    it(TAM, "collapsed_width", "Largura", sl(100.0, 420.0, 2.0)),
    it(TAM, "collapsed_media_width", "Largura com música", sl(140.0, 520.0, 2.0)),
    it(TAM, "fit_text", "Crescer até caber o texto", T).h("A ilha fechada se ajusta ao título, até a largura máxima"),
    it(TAM, "collapsed_max_width", "Largura máxima", sl(240.0, 600.0, 10.0)).se("fit_text"),
    it(TAM, "collapsed_height", "Altura", sl(22.0, 60.0, 1.0)),
    it(TAM, "corner_radius", "Cantos arredondados", sl(0.0, 30.0, 1.0)),
    sec(TAM, "Aberta"),
    it(TAM, "expanded_width", "Largura", sl(380.0, 720.0, 2.0)),
    it(TAM, "expanded_height", "Altura", sl(170.0, 320.0, 2.0)),
    it(TAM, "list_width", "Largura com lista", sl(380.0, 720.0, 2.0)).h("Abas com lista, como Notificações e Celular"),
    it(TAM, "list_height", "Altura com lista", sl(170.0, 400.0, 2.0)),
    it(TAM, "expanded_corner_radius", "Cantos arredondados", sl(0.0, 50.0, 1.0)),
    it(TAM, "tab_button_size", "Botões das abas", sl(22.0, 40.0, 1.0)),
    sec(TAM, "Avisos"),
    it(TAM, "osd_width", "Largura do pop-up de volume", sl(180.0, 400.0, 2.0)),
    it(TAM, "notice_width", "Largura do aviso", sl(240.0, 560.0, 2.0)),
    sec(TAM, "Posição"),
    it(TAM, "position_x", "Posição na tela", sl(0.0, 1.0, 0.01)).h("0% = esquerda, 50% = centro, 100% = direita"),
    it(TAM, "offset_y", "Distância do topo", sl(0.0, 80.0, 1.0)).se("mode=island"),
    it(TAM, "notch_ear_radius", "Curvas do topo", sl(0.0, 24.0, 1.0)).se("mode=notch"),
    it(TAM, "lock_position", "Travar (não arrastar)", T),
    // ---------- Ilha ----------
    sec(ILHA, "Abrir e fechar"),
    it(ILHA, "hover_delay_ms", "Espera para abrir (ms)", sl(0.0, 1000.0, 10.0)),
    it(ILHA, "leave_delay_ms", "Espera para fechar (ms)", sl(0.0, 2000.0, 10.0)),
    it(ILHA, "animation_ms", "Duração da animação (ms)", sl(80.0, 800.0, 10.0)),
    it(ILHA, "fps", "Quadros por segundo", sl(30.0, 240.0, 10.0)).h("Animação mais suave; menos gasta menos CPU"),
    it(ILHA, "auto_hide", "Esconder até o mouse encostar no topo", T),
    it(ILHA, "hide_for_apps", "Esconder com estes apps na frente", TX).h("Nomes dos programas, separados por vírgula (ex.: resolve)"),
    sec(ILHA, "Ilha fechada"),
    it(ILHA, "animations", "Animações", T),
    it(ILHA, "marquee", "Título rolando", T).h("Títulos compridos passam devagar"),
    it(ILHA, "marquee_speed", "Velocidade do título", sl(10.0, 90.0, 1.0)).se("marquee"),
    it(ILHA, "marquee_loops", "Voltas do título", sl(1.0, 6.0, 1.0)).se("marquee"),
    it(ILHA, "charge_animation", "Animação ao ligar o carregador", T),
    it(ILHA, "transfers", "Progresso de downloads e cópias", T),
    sec(ILHA, "Rostinho"),
    it(ILHA, "face", "Rostinho na ilha", T),
    it(ILHA, "face_routine", "Com rotina (dorme, comemora)", T).se("face"),
    it(ILHA, "face_music", "Dança com a música", T).se("face"),
    it(ILHA, "face_weather", "Reage ao clima (chuva, calor, frio)", T).se("face"),
    it(ILHA, "face_sleep_min", "Dorme depois de (min parado)", sl(0.0, 60.0, 5.0)).se("face").h("0 = nunca dorme"),
    sec(ILHA, "O que aparece"),
    it(ILHA, "modules.clock", "Relógio", T),
    it(ILHA, "modules.system", "CPU e RAM", T),
    it(ILHA, "modules.battery", "Bateria", T),
    it(ILHA, "modules.network", "Rede", T),
    it(ILHA, "net_speed", "Velocidade da rede", T).se("modules.network"),
    it(ILHA, "modules.bluetooth", "Bluetooth", T),
    it(ILHA, "privacy_dots", "Pontinhos de câmera e microfone", T).h("Verde = câmera em uso, laranja = microfone"),
    sec(ILHA, "Abas"),
    it(ILHA, "modules.notifications", "Notificações", T),
    it(ILHA, "notes", "Notas", T),
    it(ILHA, "shelf", "Prateleira de arquivos", T).h("Solte arquivos na ilha para guardar por um tempo"),
    it(ILHA, "quick_capture", "Captura de tela vai para a Prateleira", T).se("shelf"),
    it(ILHA, "downloads_to_shelf", "Downloads prontos vão para a Prateleira", T).se("shelf"),
    // ---------- Música ----------
    it(MUS, "modules.media", "Mostrar música", T),
    it(MUS, "modules.progress", "Barra de progresso", T).se("modules.media"),
    sec(MUS, "Letra"),
    it(MUS, "lyrics", "Letras sincronizadas", T).h("Busca a letra no LRCLIB"),
    it(MUS, "lyrics_in_island", "Letra na ilha fechada", T).se("lyrics"),
    it(MUS, "collapsed_lyrics_width", "Largura com letra", sl(200.0, 600.0, 2.0)).se("lyrics_in_island"),
    sec(MUS, "Spotify"),
    it(MUS, "spotify_client_id", "Client ID", TX).h("Crie um app em developer.spotify.com e cole o Client ID"),
    it(MUS, "", "Conta do Spotify", Kind::Button(Btn::Spotify)).h("Para curtir e ver a fila"),
    // ---------- Avisos ----------
    sec(AVI, "Volume e brilho"),
    it(AVI, "osd_volume", "Pop-up de volume", T),
    it(AVI, "osd_brightness", "Pop-up de brilho", T),
    it(AVI, "replace_volume_keys", crate::platform::por_sistema("Esconder o pop-up do Windows", "Esconder o pop-up do sistema"), T).h("Ao mudar o volume pelo teclado, aparece só o da ilha"),
    it(AVI, "osd_ms", "Tempo do pop-up (ms)", sl(500.0, 5000.0, 100.0)),
    it(AVI, "wheel_volume", "Roda do mouse muda o volume", T).h("Girando a roda com o mouse em cima da ilha"),
    it(AVI, "wheel_target", "Volume de", Kind::Choice(WHEEL)).se("wheel_volume"),
    sec(AVI, "Avisos na ilha"),
    it(AVI, "notice_ms", "Tempo do aviso (ms)", sl(1000.0, 10000.0, 250.0)),
    it(AVI, "notice_notifications", crate::platform::por_sistema("Notificações do Windows", "Notificações do sistema"), T),
    it(AVI, "notice_bluetooth", "Bluetooth conectou ou saiu", T),
    it(AVI, "notice_privacy", "Câmera e microfone em uso", T),
    it(AVI, "battery_notices", "Bateria do fone e do controle", T),
    it(AVI, "notice_transfers", "Download concluído", T),
    // ---------- Jogos ----------
    sec(JOGO, "Tela cheia"),
    it(JOGO, "hide_in_fullscreen", "Trocar a ilha em tela cheia", T).h("Em jogos, a ilha vira a faixa de FPS ou some"),
    it(JOGO, "fullscreen_mode", "Trocar por", Kind::Choice(FULLSCREEN)).se("hide_in_fullscreen"),
    it(JOGO, "strip_position", "Posição da faixa", Kind::Choice(STRIP_POS)).se("fullscreen_mode=strip"),
    it(JOGO, "not_game_apps", "Apps de trabalho", TX).h("Tela cheia que não é jogo: a ilha fica normal (vírgula separa)"),
    it(JOGO, "video_face", "Vídeo em tela cheia: só o rostinho", T),
    it(JOGO, "video_apps", "Apps de vídeo", TX).se("video_face"),
    sec(JOGO, "Faixa de FPS"),
    it(JOGO, "strip_low", "1% low", T).se("fullscreen_mode=strip").h("Média dos piores quadros; mostra os travamentos"),
    it(JOGO, "strip_graph", "Gráfico dos quadros", T).se("fullscreen_mode=strip"),
    it(JOGO, "strip_cpu", "CPU (uso e °C)", T).se("fullscreen_mode=strip").h("°C só se o PC informar; senão, com o Core Temp aberto"),
    it(JOGO, "strip_gpu", "GPU (uso e °C)", T).se("fullscreen_mode=strip"),
    it(JOGO, "strip_vram", "Memória de vídeo", T).se("fullscreen_mode=strip"),
    it(JOGO, "strip_ram", "RAM", T).se("fullscreen_mode=strip"),
    it(JOGO, "", "Permissão para ler o FPS", Kind::Button(Btn::FpsPermission)).h("Pede uma vez como administrador"),
    sec(JOGO, "Durante e depois"),
    it(JOGO, "quiet_in_games", "Sem avisos durante jogos", T),
    it(JOGO, "game_summary", "Resumo ao sair do jogo", T).h("Tempo jogado, FPS médio e 1% low"),
    it(JOGO, "game_downloads", "Downloads da Steam e da Epic", T),
    it(JOGO, "temps", "Temperatura da GPU", T).h("GPU NVIDIA, na aba Controles"),
    it(JOGO, "temp_alert_c", "Avisar GPU acima de (°C)", sl(0.0, 100.0, 5.0)).se("temps").h("0 = não avisa"),
    // ---------- Foco e saúde ----------
    sec(FOCO, "Foco"),
    it(FOCO, "modules.focus", "Timer de foco", T),
    it(FOCO, "focus_minutes", "Minutos de foco", sl(5.0, 120.0, 5.0)).se("modules.focus"),
    it(FOCO, "focus_silence", "Silenciar avisos durante o foco", T).se("modules.focus"),
    it(FOCO, "timer_minutes", "Timer rápido (min)", sl(1.0, 120.0, 1.0)),
    sec(FOCO, "Pomodoro"),
    it(FOCO, "pomodoro", "Pomodoro", T).h("Pausas automáticas depois de cada foco"),
    it(FOCO, "short_break_min", "Pausa curta (min)", sl(1.0, 30.0, 1.0)).se("pomodoro"),
    it(FOCO, "long_break_min", "Pausa longa (min)", sl(5.0, 60.0, 5.0)).se("pomodoro"),
    it(FOCO, "pomodoro_cycles", "Ciclos até a pausa longa", sl(2.0, 8.0, 1.0)).se("pomodoro"),
    it(FOCO, "break_auto_start", "Pausa começa sozinha", T).se("pomodoro"),
    sec(FOCO, "Lembretes"),
    it(FOCO, "break_reminder", "Lembrete de pausa", T),
    it(FOCO, "break_minutes", "Pausa a cada (min)", sl(15.0, 120.0, 5.0)).se("break_reminder"),
    it(FOCO, "water_min", "Beber água a cada (min)", sl(0.0, 180.0, 15.0)).h("0 = não lembra"),
    it(FOCO, "eyes_min", "Descanso dos olhos a cada (min)", sl(0.0, 60.0, 5.0)).h("20-20-20: olhe 20 s para longe; 0 = não lembra"),
    sec(FOCO, "Reuniões"),
    it(FOCO, "meeting_mode", "Modo reunião", T).h("Mostra o tempo da chamada e o botão de mudo"),
    // ---------- Hoje ----------
    it(HOJE, "modules.today", "Aba Hoje", T),
    it(HOJE, "morning_summary", "Resumo da manhã", T).h("No primeiro uso do dia: agenda, clima e tarefas"),
    sec(HOJE, "Clima"),
    it(HOJE, "weather_city", "Cidade", TX),
    it(HOJE, "rain_alert", "Avisar quando a chuva estiver chegando", T),
    it(HOJE, "weather_peek", "Mostrar o clima de hora em hora", T),
    sec(HOJE, "Google Agenda"),
    it(HOJE, "google_client_id", "ID do cliente", TX),
    it(HOJE, "google_client_secret", "Chave secreta", PW),
    it(HOJE, "", "Google Agenda", Kind::Button(Btn::Calendar)),
    it(HOJE, "calendar_reminder_min", "Avisar antes do evento (min)", sl(0.0, 60.0, 5.0)),
    it(HOJE, "calendar_reminder_repeat_min", "Repetir o aviso a cada (min)", sl(0.0, 15.0, 1.0)),
    it(HOJE, "meeting_join_min", "Botão Entrar na reunião (min antes)", sl(0.0, 15.0, 1.0)),
    it(HOJE, "event_countdown_min", "Contagem na ilha antes do evento (min)", sl(0.0, 60.0, 5.0)),
    sec(HOJE, "Cotações na ilha"),
    it(HOJE, "quotes", "Moedas", TX).h("Ex.: USD, EUR, BTC; vazio = desligado"),
    it(HOJE, "quote_badge", "Cotação na ilha fechada", TX).h("Ex.: USD"),
    it(HOJE, "quote_alerts", "Avisar cotação", TX).h("Ex.: USD > 5,80"),
    sec(HOJE, "Futebol"),
    it(HOJE, "football_team", "Seu time", TX).h("Vazio = sem placar"),
    it(HOJE, "football_leagues", "Ligas (ESPN)", TX),
    sec(HOJE, "Contagens"),
    it(HOJE, "countdowns", "Datas", TX).h("Nome=dd/mm, separadas por | (ex.: Férias=20/12)"),
    it(HOJE, "countdown_days", "Mostrar quando faltar até (dias)", sl(1.0, 90.0, 1.0)),
    // ---------- Dock ----------
    it(DK, "dock", "Dock embaixo", T).h("Apps fixados e abertos, no lugar da barra de tarefas"),
    sec(DK, "Aparência"),
    it(DK, "dock_theme", "Tema da dock", Kind::Choice(DOCK_THEME)).se("dock"),
    it(DK, "dock_align", "Posição", Kind::Choice(DOCK_ALIGN)).se("dock"),
    it(DK, "dock_icon_size", "Tamanho dos ícones", sl(32.0, 80.0, 2.0)).se("dock"),
    it(DK, "dock_magnify", "Ícone cresce com o mouse em cima", T).se("dock"),
    it(DK, "dock_magnify_size", "Quanto cresce", sl(1.1, 2.2, 0.1)).se("dock_magnify"),
    it(DK, "dock_opacity", "Opacidade do fundo", sl(0.2, 1.0, 0.05)).se("dock"),
    it(DK, "dock_radius", "Cantos arredondados", sl(0.0, 40.0, 1.0)).se("dock"),
    it(DK, "dock_margin", "Distância da borda", sl(0.0, 40.0, 1.0)).se("dock"),
    it(DK, "dock_blur", "Desfoque acrílico atrás", T).se("dock"),
    it(DK, "dock_reflection", "Reflexo dos ícones", T).se("dock"),
    it(DK, "dock_cover", "Ícone da música vira a capa girando", T).se("dock"),
    it(DK, "dock_genie", "Animação de abrir saindo do ícone", T).se("dock"),
    it(DK, "dock_load", "Anel nos apps pesando", T).se("dock").h("Mostra quem está usando muita CPU ou memória"),
    sec(DK, "Comportamento"),
    it(DK, "dock_hide_taskbar", "Esconder a barra de tarefas do Windows", T).se("dock"),
    it(DK, "dock_autohide", "Esconder sozinha", T).se("dock").h("Aparece quando o mouse encosta embaixo"),
    it(DK, "dock_focus_hide", "Esconder durante o timer de foco", T).se("dock"),
    it(DK, "dock_reserve", "Janelas maximizadas param em cima da dock", T).se("dock"),
    it(DK, "dock_running", "Mostrar apps abertos não fixados", T).se("dock"),
    it(DK, "dock_labels", "Nome do app ao passar o mouse", T).se("dock"),
    it(DK, "dock_peek", crate::platform::por_sistema("Miniaturas das janelas ao parar o mouse", "Lista das janelas ao parar o mouse"), T).se("dock"),
    it(DK, "dock_badges", "Número de notificações no ícone", T).se("dock"),
    it(DK, "dock_progress", "Barra de progresso no ícone", T).se("dock").h("Downloads, cópias e jogos baixando"),
    it(DK, "dock_hotkeys", "Win+1…9 abre o app da dock", T).se("dock"),
    sec(DK, "Botões"),
    it(DK, "dock_launcher", "Lançador da Ilhota no começo", T).se("dock"),
    it(DK, "dock_files", "Explorador da Ilhota ao lado", T).se("dock"),
    it(DK, "dock_tray", "Bandeja (Wi-Fi, som, ícones do sistema)", T).se("dock"),
    it(DK, "dock_tasks", "Botão do gerenciador de tarefas", T).se("dock"),
    it(DK, "dock_clock", "Relógio (clique abre o calendário)", T).se("dock"),
    it(DK, "dock_battery", "Bateria do notebook (clique abre os detalhes)", T).se("dock"),
    it(DK, "dock_desktop", "Mostrar a área de trabalho", T).se("dock"),
    it(DK, "dock_trash", "Lixeira na ponta", T).se("dock"),
    it(DK, "dock_paginas", "Botão das Páginas", T).se("dock"),
    it(DK, "dock_papeis", "Botão dos Papéis de parede", T).se("dock"),
    sec(DK, "Apps"),
    it(DK, "dock_groups", "Grupos", TX).se("dock").h("Nome = caminho, caminho; Outro = ..."),
    it(DK, "dock_apps", "Fixados", TX).se("dock").h("Caminhos separados por |; mais fácil arrastar para a dock"),
    // ---------- Atalhos ----------
    sec(ATAL, "Teclas"),
    it(ATAL, "launcher_hotkey", "Lançador", TX).h("Ex.: Alt+Space, Ctrl+Shift+K"),
    it(ATAL, "explorer_hotkey", "Explorador", TX),
    it(ATAL, "ocr_hotkey", "Copiar texto da tela (OCR)", TX),
    it(ATAL, "color_hotkey", "Conta-gotas", TX),
    it(ATAL, "audio_out_hotkey", "Trocar saída de som", TX),
    it(ATAL, "audio_outputs", "Saídas que alternam", TX).h("Nomes separados por vírgula; vazio = todas"),
    sec(ATAL, "Lançador"),
    it(ATAL, "launcher_clipboard", "Histórico do copiar", T),
    it(ATAL, "launcher_learn", "Aprende o que você abre", T).h("O que você mais usa sobe na lista"),
    it(ATAL, "launcher_recent", "Recentes com a busca vazia", T),
    it(ATAL, "currency", "Conversão de moedas", T).h("Ex.: 10 usd"),
    it(ATAL, "translate", "Tradução (MyMemory)", T),
    it(ATAL, "launcher_search_url", "Busca na web", TX).h("{q} vira o texto digitado"),
    sec(ATAL, "Explorador"),
    it(ATAL, "own_explorer", "Abrir pastas e Win+E no explorador da Ilhota", T),
    it(ATAL, "own_file_dialog", "Usar o explorador da Ilhota para escolher arquivos", T),
    // ---------- Integrações ----------
    sec(INTEG, "Celular"),
    it(INTEG, "phone", "Celular (KDE Connect)", T).h("Notificações, ligações e bateria do celular"),
    it(INTEG, "phone_notices", "Avisos do celular", T).se("phone"),
    sec(INTEG, "Discord"),
    it(INTEG, "discord", "Aba do Discord", T).h("Ver a call, mutar e ensurdecer"),
    it(INTEG, "discord_client_id", "Client ID do app", TX).se("discord"),
    it(INTEG, "discord_client_secret", "Client Secret", PW).se("discord"),
    sec(INTEG, "OBS"),
    it(INTEG, "obs", "Modo live seguro", T).h("Ao vivo: esconde mensagens e o histórico do copiar"),
    it(INTEG, "obs_password", "Senha do WebSocket", PW).se("obs").h("Vazio se o OBS não pede senha"),
    sec(INTEG, "GitHub"),
    it(INTEG, "github_status", "Status do GitHub Actions", T),
    it(INTEG, "github_repos", "Repositórios", TX).h("dono/repo, separados por vírgula"),
    it(INTEG, "github_token", "Token", PW).h("Opcional; precisa para repositórios privados"),
    sec(INTEG, "Home Assistant"),
    it(INTEG, "ha_url", "Endereço", TX).h("Ex.: homeassistant.local:8123"),
    it(INTEG, "ha_token", "Token de longa duração", PW),
    it(INTEG, "ha_entities", "Botões", TX).h("Ex.: light.sala, switch.tomada"),
    it(INTEG, "ha_doorbell", "Campainha", TX).h("binary_sensor ou event"),
    sec(INTEG, "Claude"),
    it(INTEG, "claude_notices", "Avisos do Claude Code", T).h("Quando ele termina ou pede sua permissão"),
    it(INTEG, "claude_when_focused", "Avisar mesmo com o terminal na frente", T).se("claude_notices"),
    it(INTEG, "claude_activity", "Mostrar o que o Claude está fazendo", T),
    it(INTEG, "claude_api_key", "Chave da API", PW).h("Pergunte digitando ? no lançador"),
    it(INTEG, "claude_model", "Modelo", TX),
    sec(INTEG, "SSH e RDP"),
    it(INTEG, "ssh", "Aba de conexões salvas", T),
    sec(INTEG, "Acesso remoto"),
    it(INTEG, "remote_host", "Permitir controlar este PC", T).h("Pela Ilhota de um computador com Linux que você parear"),
    it(INTEG, "", "Parear um computador", Kind::Button(Btn::RemotoParear)).h("Mostra um código que vale por 2 minutos").se("remote_host"),
    it(INTEG, "", "Computadores pareados", Kind::Button(Btn::RemotoAparelhos)).h("Desconectar ou remover").se("remote_host"),
    sec(INTEG, "API local"),
    it(INTEG, "api_enabled", "API local para scripts", T).h("Scripts e extensões mostram avisos na ilha · desligar vale ao reiniciar"),
    it(INTEG, "api_port", "Porta (reinicie a Ilhota)", Kind::Number).se("api_enabled"),
    // ---------- Sistema ----------
    it(SIST, "start_with_windows", crate::platform::por_sistema("Iniciar com o Windows", "Iniciar com o sistema"), T),
    it(SIST, "auto_update", "Atualizar sozinha", T),
    it(SIST, "profile", "Perfil", Kind::Choice(PROFILE)).h("Trabalho e Jogo mostram só as abas escolhidas no arquivo"),
    it(SIST, "layout_launch", "Layout de janelas abre o que falta", T),
    sec(SIST, "Arquivo"),
    it(SIST, "", "Arquivo de configuração", Kind::Button(Btn::OpenFile)),
    it(SIST, "", "Restaurar o padrão", Kind::Button(Btn::Defaults)).h("Volta tudo ao original; guarda uma cópia em config.toml.bak"),
];

/// Chaves que guardam inteiros (u32/u16) no Config: o próprio padrão diz o tipo.
fn is_int(key: &str) -> bool {
    at(&json(&Config::default()), key).is_u64()
}

fn pointer(key: &str) -> String {
    format!("/{}", key.replace('.', "/"))
}

pub fn get(cfg: &Config, key: &str) -> Value {
    at(&json(cfg), key)
}

/// A config inteira em JSON, para ler várias chaves sem serializar de novo.
pub(crate) fn json(cfg: &Config) -> Value {
    serde_json::to_value(cfg).unwrap_or(Value::Null)
}

pub(crate) fn at(j: &Value, key: &str) -> Value {
    j.pointer(&pointer(key)).cloned().unwrap_or(Value::Null)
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
        Kind::Number => text.trim().parse::<u64>().ok().filter(|n| (1..=65535).contains(n)).map(Value::from),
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
            // f32 → texto curto (0.4, não 0.4000000059604645)
            Value::Number(n) => toml_edit::value(format!("{}", n.as_f64().unwrap_or(0.0) as f32).parse::<f64>().unwrap_or(0.0)),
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
    write_atomic(path, &doc.to_string())
}

/// Grava num .tmp ao lado e troca de uma vez: queda no meio não deixa o arquivo pela metade.
pub fn write_atomic(path: &std::path::Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| e.to_string())
}

// ---------- estado e desenho ----------

#[derive(Clone, Debug, Default)]
pub struct View {
    pub cat: usize,
    pub scroll: f32,
    /// Campo de texto em edição: (item, texto, cursor em caracteres). `SEARCH` = busca.
    pub editing: Option<(usize, String, usize)>,
    /// Busca confirmada (Enter); vazia = mostra a aba `cat`.
    pub search: String,
    /// Texto do botão do Google Agenda (depende do estado da conexão).
    pub calendar_label: String,
    pub spotify_label: String,
    /// Extensões por pasta (aba Extensões).
    pub extensoes: Vec<crate::extensoes::Info>,
    /// "Restaurar o padrão" clicado uma vez: o próximo clique confirma.
    pub defaults_armed: bool,
}

impl View {
    /// O que está escrito na busca agora (digitando ou já confirmado).
    pub fn query(&self) -> &str {
        match &self.editing {
            Some((SEARCH, t, _)) => t,
            _ => &self.search,
        }
    }
}

pub fn items_in(cat: usize) -> impl Iterator<Item = (usize, &'static Item)> {
    ITEMS.iter().enumerate().filter(move |(_, it)| it.cat == cat && !de_outro_sistema(it))
}

/// Linha do conteúdo: subtítulo, nome da aba (nos resultados da busca) ou opção.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Row {
    Sec(&'static str),
    Cat(usize),
    Item(usize),
}

impl Row {
    fn h(self) -> f32 {
        match self {
            Row::Sec(_) | Row::Cat(_) => SEC_H,
            Row::Item(i) => ROW_H + if ITEMS[i].hint.is_empty() { 0.0 } else { HINT_H },
        }
    }
}

fn dep_ok(j: &Value, dep: &str) -> bool {
    match dep.split_once('=') {
        _ if dep.is_empty() => true,
        Some((k, v)) => display(&at(j, k)) == v,
        None => at(j, dep).as_bool().unwrap_or(false),
    }
}

/// Minúsculas e sem acento, para a busca achar "musica" em "Música".
pub(crate) fn dobra(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Opções de um sistema só. No Windows a bateria da dock segue no relógio; no Linux o
/// Wayland não deixa ler o FPS dos outros nem esconder o aviso de volume e o painel do Plasma.
fn de_outro_sistema(it: &Item) -> bool {
    if cfg!(windows) {
        return it.key == "dock_battery";
    }
    ["replace_volume_keys", "dock_hide_taskbar", "dock_papeis", "own_file_dialog", "remote_host"].contains(&it.key)
        || (it.kind == Kind::Section && it.label == "Acesso remoto")
        || matches!(it.kind, Kind::Button(Btn::FpsPermission | Btn::RemotoParear | Btn::RemotoAparelhos))
}

/// O que aparece no conteúdo: a aba atual (sem as opções que dependem de outra
/// desligada) ou, com busca, as opções de todas as abas que batem com o texto.
fn rows(j: &Value, v: &View) -> Vec<Row> {
    let q = dobra(v.query().trim());
    let mut out = Vec::new();
    let cats: Vec<usize> = if q.is_empty() { vec![v.cat] } else { (0..CATS.len()).collect() };
    for c in cats {
        let mut pending = if q.is_empty() { None } else { Some(Row::Cat(c)) };
        let mut sec_label = "";
        for (i, it) in items_in(c) {
            if it.kind == Kind::Section {
                sec_label = it.label;
                if q.is_empty() {
                    pending = Some(Row::Sec(it.label));
                }
                continue;
            }
            if !dep_ok(j, it.dep) || de_outro_sistema(it) {
                continue;
            }
            if !q.is_empty() {
                let hay = dobra(&format!("{} {sec_label} {} {} {}", CATS[c].0, it.label, it.hint, it.key));
                if !q.split_whitespace().all(|w| hay.contains(w)) {
                    continue;
                }
            }
            out.extend(pending.take());
            out.push(Row::Item(i));
        }
    }
    out
}

fn has_preview(v: &View) -> bool {
    v.cat <= TAM && v.query().trim().is_empty()
}

fn content_height(j: &Value, v: &View) -> f32 {
    let ext = if v.cat == EXT_CAT && v.query().trim().is_empty() { v.extensoes.len().max(1) as f32 * ROW_H } else { 0.0 };
    rows(j, v).iter().map(|r| r.h()).sum::<f32>() + ext + if has_preview(v) { PREVIEW_H } else { 0.0 } + 8.0
}

/// Quanto o conteúdo rola (px físicos), para limitar a roda do mouse.
pub fn max_scroll(cfg: &Config, v: &View, s: f32) -> f32 {
    ((content_height(&json(cfg), v) - (PANEL_H - HEADER_H - 16.0)) * s).max(0.0)
}

pub const PRESETS: [&str; 7] = ["#5AC8FA", "#FF6B6B", "#FFD166", "#06D6A0", "#B388FF", "#FF8FAB", "#FFFFFF"];

fn toggle(r: &mut Renderer, t: &Theme, a: f32, tr: Rect, on: bool, fg: [f32; 4]) {
    let th = tr.h;
    r.round_rect(tr, th / 2.0, if on { with_alpha(t.accent, a) } else { with_alpha(t.track, a * 2.0) });
    let kx = if on { tr.x + tr.w - th / 2.0 } else { tr.x + th / 2.0 };
    r.circle(kx, tr.y + th / 2.0, th / 2.0 - 3.0 * r.scale, if on { [0.0, 0.0, 0.0, a] } else { fg });
}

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
    let j = json(cfg);
    let query = v.query().trim();

    // cabeçalho: título, busca e fechar
    let head = Rect::new(isl.x + pad, isl.y + 10.0 * s, isl.w - pad * 2.0, HEADER_H * s - 10.0 * s);
    r.text("Configurações", head, 15.0 * s, fg, Align::Left, true);
    let close = Rect::new(head.x + head.w - 30.0 * s, head.y + (head.h - 30.0 * s) / 2.0, 30.0 * s, 30.0 * s);
    if hovered == Some(Action::SettingsClose) {
        r.circle(close.x + close.w / 2.0, close.y + close.h / 2.0, 15.0 * s, track);
    }
    r.icon(crate::ui::G_CLOSE, close, 11.0 * s, fg);
    if live {
        hits.push((close, Action::SettingsClose));
    }
    let sb = Rect::new(isl.x + 10.0 * s + SIDEBAR_W * s + 14.0 * s, head.y + (head.h - 30.0 * s) / 2.0, 250.0 * s, 30.0 * s);
    let field = Rect::new(sb.x + 26.0 * s, sb.y, sb.w - 26.0 * s, sb.h);
    r.round_rect(sb, 9.0 * s, with_alpha(t.track, a * if hovered == Some(Action::SettingsText(SEARCH as u16)) { 1.6 } else { 0.9 }));
    r.icon('\u{E721}', Rect::new(sb.x + 6.0 * s, sb.y, 20.0 * s, sb.h), 11.0 * s, dim);
    text_box(r, t, a, field, SEARCH, &Value::from(v.search.clone()), false, v, &mut hits, false, hovered, "Buscar opção", false);
    if live {
        hits.push((sb, Action::SettingsText(SEARCH as u16)));
    }

    // barra lateral
    let top = isl.y + HEADER_H * s;
    let side = Rect::new(isl.x + 10.0 * s, top, SIDEBAR_W * s, isl.h - HEADER_H * s - 12.0 * s);
    for (i, (name, glyph)) in CATS.iter().enumerate() {
        let rr = Rect::new(side.x, side.y + i as f32 * CAT_H * s, side.w, (CAT_H - 4.0) * s);
        let act = Action::SettingsCat(i as u8);
        let sel = v.cat == i && query.is_empty();
        if sel {
            r.round_rect(rr, 9.0 * s, with_alpha(t.track, a * 1.8));
        } else if hovered == Some(act) {
            r.round_rect(rr, 9.0 * s, track);
        }
        r.icon(*glyph, Rect::new(rr.x + 8.0 * s, rr.y, 20.0 * s, rr.h), 12.0 * s, if sel { accent } else { dim });
        r.text(name, Rect::new(rr.x + 34.0 * s, rr.y, rr.w - 38.0 * s, rr.h), 12.5 * s, if sel { fg } else { dim }, Align::Left, sel);
        if live {
            hits.push((rr, act));
        }
    }

    // conteúdo (com rolagem e clip)
    let content = Rect::new(side.x + side.w + 14.0 * s, top, isl.x + isl.w - pad - (side.x + side.w + 14.0 * s), isl.h - HEADER_H * s - 12.0 * s);
    r.push_clip(content);
    let mut y = content.y - v.scroll;

    if has_preview(v) {
        preview(r, cfg, t, Rect::new(content.x, y, content.w, PREVIEW_H * s - 10.0 * s), a);
        y += PREVIEW_H * s;
    }

    let list = rows(&j, v);
    if !query.is_empty() && list.is_empty() {
        r.text(&format!("Nada encontrado para \u{201C}{query}\u{201D}"), Rect::new(content.x, y, content.w, ROW_H * s), 12.5 * s, dim, Align::Left, false);
    }
    let ctl_w = 190.0 * s;
    for row in list {
        let rh = row.h() * s;
        let rect = Rect::new(content.x, y, content.w, rh);
        y += rh;
        if rect.y + rect.h < content.y || rect.y > content.y + content.h {
            continue;
        }
        let idx = match row {
            Row::Sec(label) => {
                r.text(label, Rect::new(rect.x, rect.y + 10.0 * s, rect.w, rect.h - 10.0 * s), 11.5 * s, accent, Align::Left, true);
                continue;
            }
            Row::Cat(c) => {
                let (name, glyph) = CATS[c];
                r.icon(glyph, Rect::new(rect.x, rect.y + 10.0 * s, 16.0 * s, rect.h - 10.0 * s), 11.0 * s, accent);
                r.text(name, Rect::new(rect.x + 22.0 * s, rect.y + 10.0 * s, rect.w, rect.h - 10.0 * s), 11.5 * s, accent, Align::Left, true);
                continue;
            }
            Row::Item(i) => i,
        };
        let it = &ITEMS[idx];
        let visible = live && rect.y >= content.y - 1.0 && rect.y + rect.h <= content.y + content.h + 1.0;
        let row = Rect::new(rect.x, rect.y, rect.w, ROW_H * s);
        r.text(it.label, Rect::new(row.x, row.y, row.w - ctl_w - 10.0 * s, row.h), 12.5 * s, fg, Align::Left, false);
        if !it.hint.is_empty() {
            r.text(it.hint, Rect::new(row.x, row.y + row.h - 9.0 * s, rect.w, 16.0 * s), 10.5 * s, dim, Align::Left, false);
        }
        let ctl = Rect::new(row.x + row.w - ctl_w, row.y + 5.0 * s, ctl_w, row.h - 10.0 * s);
        let val = if it.key.is_empty() { Value::Null } else { at(&j, it.key) };
        let id = idx as u16;
        match it.kind {
            Kind::Section => {}
            Kind::Toggle => {
                let (tw, th) = (40.0 * s, 22.0 * s);
                toggle(r, t, a, Rect::new(ctl.x + ctl.w - tw, ctl.y + (ctl.h - th) / 2.0, tw, th), val.as_bool().unwrap_or(false), fg);
                if visible {
                    hits.push((rect, Action::SettingsItem(id)));
                }
            }
            Kind::Slider { min, max, step } => {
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
                let shown = if max <= 1.0 { format!("{:.0}%", x * 100.0) } else if step < 1.0 { format!("{x:.1}") } else { format!("{x:.0}") };
                r.text(&shown, Rect::new(bar.x + bar.w + 6.0 * s, ctl.y, vw, ctl.h), 12.0 * s, dim, Align::Right, false);
                if visible {
                    hits.push((bar.inflate(4.0 * s), Action::SettingsSlider(id)));
                }
            }
            Kind::Choice(opts) => {
                let cur = display(&val);
                let n = opts.len() as f32;
                let gap = 4.0 * s;
                // cresce para a esquerda quando os nomes não cabem
                let widest = opts.iter().map(|(_, l)| r.text_width(l, 11.5 * s, true)).fold(0.0, f32::max) + 20.0 * s;
                let cw = (widest * n + gap * (n - 1.0)).min(row.w * 0.6).max(ctl.w);
                let ctl = Rect::new(ctl.x + ctl.w - cw, ctl.y, cw, ctl.h);
                let w = (ctl.w - gap * (n - 1.0)) / n;
                for (k, (value, label)) in opts.iter().enumerate() {
                    let cr = Rect::new(ctl.x + k as f32 * (w + gap), ctl.y, w, ctl.h);
                    let sel = cur == *value;
                    let act = Action::SettingsChoice(id, k as u8);
                    r.round_rect(cr, ctl.h / 2.0, if sel { accent } else { with_alpha(t.track, a * if hovered == Some(act) { 2.2 } else { 1.4 }) });
                    r.text(label, cr, 11.5 * s, if sel { [0.0, 0.0, 0.0, a] } else { fg }, Align::Center, sel);
                    if visible {
                        hits.push((cr, act));
                    }
                }
            }
            Kind::Text { .. } | Kind::Number => {
                let secret = matches!(it.kind, Kind::Text { secret: true });
                text_box(r, t, a, ctl, idx, &val, secret, v, &mut hits, visible, hovered, "vazio", true);
            }
            Kind::Color => {
                // amostra + campo hex + cores prontas
                let sw = ctl.h;
                let col = crate::config::parse_color(&display(&val));
                let box_w = 92.0 * s;
                let tb = Rect::new(ctl.x + ctl.w - box_w, ctl.y, box_w, ctl.h);
                text_box(r, t, a, tb, idx, &val, false, v, &mut hits, visible, hovered, "vazio", true);
                r.round_rect(Rect::new(tb.x - sw - 6.0 * s, ctl.y, sw, sw), sw / 2.0, with_alpha(col, a));
                if it.key != "colors.background" {
                    let ps = 14.0 * s;
                    let mut px = tb.x - sw - 12.0 * s - PRESETS.len() as f32 * (ps + 4.0 * s);
                    for (k, p) in PRESETS.iter().enumerate() {
                        let pr = Rect::new(px, ctl.y + (ctl.h - ps) / 2.0, ps, ps);
                        r.round_rect(pr, ps / 2.0, with_alpha(crate::config::parse_color(p), a));
                        if visible {
                            hits.push((pr.inflate(2.0 * s), Action::SettingsPreset(id, k as u8)));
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
                    Btn::RemotoParear => "Mostrar código",
                    Btn::RemotoAparelhos => "Ver lista",
                    Btn::OpenFile => "Abrir arquivo",
                    Btn::Defaults if v.defaults_armed => "Clique de novo",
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
    if v.cat == EXT_CAT && query.is_empty() {
        if v.extensoes.is_empty() {
            r.text("Nenhuma extensão. Digite \"extensoes\" no lançador para abrir a pasta.", Rect::new(content.x, y, content.w, ROW_H * s), 12.0 * s, dim, Align::Left, false);
        }
        for (i, e) in v.extensoes.iter().enumerate() {
            let row = Rect::new(content.x, y, content.w, ROW_H * s);
            y += ROW_H * s;
            r.text(&e.nome, Rect::new(row.x, row.y, row.w - 60.0 * s, 20.0 * s), 12.5 * s, fg, Align::Left, false);
            let sub = match &e.comando {
                Some(c) => format!("comando: {c}"),
                None => "sem comando no lançador".to_string(),
            };
            r.text(&sub, Rect::new(row.x, row.y + 18.0 * s, row.w - 60.0 * s, 16.0 * s), 10.5 * s, dim, Align::Left, false);
            let (tw, th) = (40.0 * s, 22.0 * s);
            toggle(r, t, a, Rect::new(row.x + row.w - tw, row.y + (row.h - th) / 2.0, tw, th), e.ligada, fg);
            if live && row.y >= content.y - 1.0 && row.y + row.h <= content.y + content.h + 1.0 {
                hits.push((row, Action::SettingsExt(i as u8)));
            }
        }
    }
    r.pop_clip();

    // indicador de rolagem
    let ms = ((content_height(&j, v) - (PANEL_H - HEADER_H - 16.0)) * s).max(0.0);
    if ms > 0.0 {
        let frac = content.h / (content.h + ms);
        let bh = content.h * frac;
        let by = content.y + (content.h - bh) * (v.scroll / ms).min(1.0);
        r.round_rect(Rect::new(isl.x + isl.w - 8.0 * s, by, 3.0 * s, bh), 1.5 * s, track);
    }
    hits
}

#[allow(clippy::too_many_arguments)]
fn text_box(r: &mut Renderer, t: &Theme, a: f32, rect: Rect, idx: usize, val: &Value, secret: bool, v: &View, hits: &mut Vec<(Rect, Action)>, visible: bool, hovered: Option<Action>, placeholder: &str, frame: bool) {
    let s = r.scale;
    let act = Action::SettingsText(idx as u16);
    let editing = v.editing.as_ref().filter(|(i, _, _)| *i == idx);
    if frame {
        let border = if editing.is_some() { with_alpha(t.accent, a) } else { with_alpha(t.track, a * if hovered == Some(act) { 2.6 } else { 1.8 }) };
        r.round_rect(rect, 8.0 * s, border);
        r.round_rect(rect.inflate(-1.5 * s), 7.0 * s, [0.0, 0.0, 0.0, 0.55 * a]);
    }
    let inner = Rect::new(rect.x + 8.0 * s, rect.y, rect.w - 16.0 * s, rect.h);
    match editing {
        Some((_, text, caret)) => {
            let masked;
            let text = if secret {
                masked = "•".repeat(text.chars().count());
                &masked
            } else {
                text
            };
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
                r.text(placeholder, inner, 12.0 * s, with_alpha(t.dim, a * 0.7), Align::Left, false);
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

    /// Ao fechar, a página ainda é desenhada enquanto o painel encolhe.
    #[cfg(target_os = "linux")]
    #[test]
    fn desenha_em_painel_estreito() {
        let cfg = Config::default();
        let mut r = Renderer::new(1000, 700, 1.25, "").unwrap();
        let t = Theme::from(&cfg);
        for cat in 0..CATS.len() {
            let v = View { cat, ..Default::default() };
            for w in (100..1000).step_by(20) {
                draw(&mut r, &cfg, &t, Rect::new(0.0, 0.0, w as f32, 690.0), 1.0, &v, None, true);
            }
        }
    }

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
    fn tabela_coerente() {
        let c = json(&Config::default());
        let mut vistas = std::collections::HashSet::new();
        for it in ITEMS {
            assert!(it.cat < CATS.len() && it.cat != EXT_CAT, "aba errada: {}", it.label);
            if !it.key.is_empty() {
                assert!(vistas.insert(it.key), "chave repetida: {}", it.key);
            }
            if !it.dep.is_empty() {
                let k = it.dep.split('=').next().unwrap();
                assert!(!at(&c, k).is_null(), "dependência sem campo: {}", it.dep);
            }
        }
        for cat in (0..CATS.len()).filter(|c| *c != EXT_CAT) {
            assert!(rows(&c, &View { cat, ..Default::default() }).iter().any(|r| matches!(r, Row::Item(_))), "aba vazia: {}", CATS[cat].0);
        }
    }

    #[test]
    fn todo_slider_grava() {
        let c = Config::default();
        for it in ITEMS {
            if let Kind::Slider { min, max, step } = it.kind {
                for raw in [min, (min + max) / 2.0, max] {
                    assert!(set(&c, it.key, slider_value(it.key, raw, min, max, step)).is_some(), "slider não grava: {}", it.key);
                }
            }
        }
    }

    #[test]
    fn dependencias_e_busca() {
        let mut cfg = Config::default();
        cfg.shadow = false;
        let v = View { cat: APAR, ..Default::default() };
        let tem = |cfg: &Config, v: &View, key: &str| rows(&json(cfg), v).iter().any(|r| matches!(r, Row::Item(i) if ITEMS[*i].key == key));
        assert!(!tem(&cfg, &v, "shadow_size"), "dependente aparece com o pai desligado");
        cfg.shadow = true;
        assert!(tem(&cfg, &v, "shadow_size"));
        // busca ignora acento e maiúscula, e olha todas as abas
        let b = View { cat: APAR, search: "MUSICA".into(), ..Default::default() };
        assert!(tem(&cfg, &b, "modules.media"));
        assert!(!tem(&cfg, &b, "shadow"));
        let r = rows(&json(&cfg), &b);
        assert!(matches!(r.first(), Some(Row::Cat(_))), "resultado sem o nome da aba");
        let nada = View { search: "xyzzy".into(), ..Default::default() };
        assert!(rows(&json(&cfg), &nada).is_empty());
    }

    #[test]
    fn color_text() {
        let it = ITEMS.iter().find(|i| i.key == "colors.accent").unwrap();
        assert_eq!(text_value(it, "ff00aa"), Some(Value::from("#FF00AA")));
        assert_eq!(text_value(it, "nope"), None);
    }
}
