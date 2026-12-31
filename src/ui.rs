//! Layout e desenho da ilha. Tudo em pixels físicos (lógico × escala).

use crate::config::{parse_color, Config, Mode};
use crate::media::NowPlaying;
use crate::render::{with_alpha, Align, Color, Fill, Rect, Renderer, Shape};
use crate::gcal::CalState;
use crate::lyrics::Lyrics;
use crate::stats::Snapshot;
use crate::sys;
use crate::weather::Weather;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Media,
    Lyrics,
    Today,
    Controls,
    Notifs,
    /// Prateleira de arquivos.
    Shelf,
    /// Atividades ao vivo (API local, `--run`).
    Activity,
    /// Celular (KDE Connect).
    Phone,
    /// Notas e tarefas rápidas.
    Notes,
    /// Call do Discord: quem está, quem fala, mutar/ensurdecer.
    Discord,
    /// Conexões SSH salvas (um clique conecta).
    Ssh,
    /// Detalhes da bateria do notebook (clique na bateria do rodapé; não tem botão próprio).
    Battery,
    Settings,
}

impl Tab {
    /// Nome no config (`list_tabs`).
    pub fn key(self) -> &'static str {
        match self {
            Tab::Media => "media",
            Tab::Lyrics => "lyrics",
            Tab::Today => "today",
            Tab::Controls => "controls",
            Tab::Notifs => "notifs",
            Tab::Shelf => "shelf",
            Tab::Activity => "activity",
            Tab::Phone => "phone",
            Tab::Notes => "notes",
            Tab::Discord => "discord",
            Tab::Ssh => "ssh",
            Tab::Battery => "battery",
            Tab::Settings => "settings",
        }
    }
}

/// A aba abre no tamanho grande (lista)?
pub fn is_list_tab(cfg: &Config, tab: Tab) -> bool {
    matches!(tab, Tab::Ssh | Tab::Battery) || cfg.list_tabs.iter().any(|n| n.trim().eq_ignore_ascii_case(tab.key()))
}

/// Quanto a aba Hoje cresce para a fileira dos próximos dias.
pub const FORECAST_H: f32 = 112.0;
/// Largura mínima da aba Hoje com a previsão.
const FORECAST_W: f32 = 620.0;

fn forecast_size(cfg: &Config) -> (f32, f32) {
    (cfg.list_width.max(FORECAST_W), cfg.list_height + FORECAST_H)
}

/// Para onde `size_mix` vai: 0 = compacta, 1 = lista, 2 = Hoje com a previsão.
pub fn size_target(cfg: &Config, tab: Tab, wx: Option<&Weather>) -> f32 {
    if tab == Tab::Today && !cfg.weather_city.trim().is_empty() && wx.is_some_and(|w| !w.days.is_empty()) {
        2.0
    } else if is_list_tab(cfg, tab) {
        1.0
    } else {
        0.0
    }
}

/// Tamanho da ilha aberta: 0 = compacta (música), 1 = grande (abas com lista), 2 = previsão.
pub fn open_size(cfg: &Config, size_mix: f32) -> (f32, f32) {
    let m = size_mix.clamp(0.0, 1.0);
    let (w, h) = (lerp(cfg.expanded_width, cfg.list_width, m), lerp(cfg.expanded_height, cfg.list_height, m));
    let f = (size_mix - 1.0).clamp(0.0, 1.0);
    let (fw, fh) = forecast_size(cfg);
    (lerp(w, fw, f), lerp(h, fh, f))
}

/// Maior tamanho aberto possível (para o tamanho da janela).
pub fn max_open_size(cfg: &Config) -> (f32, f32) {
    let (w, h) = (cfg.expanded_width.max(cfg.list_width), cfg.expanded_height.max(cfg.list_height));
    if !cfg.modules.today || cfg.weather_city.trim().is_empty() {
        return (w, h);
    }
    let (fw, fh) = forecast_size(cfg);
    (w.max(fw), h.max(fh))
}

/// Altura do rodapé (cresce com os botões das abas).
pub fn footer_h(cfg: &Config) -> f32 {
    (tab_btn(cfg) + 8.0).max(30.0)
}

fn tab_btn(cfg: &Config) -> f32 {
    cfg.tab_button_size.clamp(18.0, 48.0)
}

/// Lado do botão de aba: o tamanho da config em todas as abas, qualquer que seja a largura
/// (só encolhe se os botões não couberem em 82% do rodapé).
fn tab_size(cfg: &Config, s: f32, body_w: f32, n: usize) -> f32 {
    let fit = (body_w * 0.82 - (n as f32 - 1.0) * 3.0 * s) / n as f32;
    (tab_btn(cfg) * s).min(fit).max(20.0 * s)
}

#[cfg(test)]
mod tests_tab_size {
    use super::*;

    #[test]
    fn mesmo_botao_em_todas_as_larguras() {
        let cfg = Config::default();
        // compacta (música), lista e Hoje com a previsão
        let sizes: Vec<f32> = [440.0, 500.0, 620.0].iter().map(|w| tab_size(&cfg, 1.0, w - 36.0, 9)).collect();
        assert_eq!(sizes, [cfg.tab_button_size; 3]);
    }
}

/// Formulário "novo evento" na aba Hoje.
#[derive(Clone, Debug, Default)]
pub struct Compose {
    pub title: String,
    pub caret: usize,
    pub editing: bool,
    /// Data escolhida.
    pub year: i64,
    pub month: u32,
    pub day: u32,
    /// Mês mostrado no calendário.
    pub view_year: i64,
    pub view_month: u32,
    /// Minutos desde a meia-noite.
    pub start_min: u32,
    pub dur: u32,
    /// Primeiro aviso, minutos antes (0 = sem aviso).
    pub before: u32,
    /// Repetir o aviso a cada N minutos (0 = não).
    pub every: u32,
    pub meet: bool,
    pub busy: bool,
    /// Editando um evento que já existe (id no Google); `None` = novo.
    pub edit_id: Option<String>,
    /// O evento já tinha Meet (não cria outro).
    pub had_meet: bool,
    /// Clicou em Apagar uma vez: o próximo clique apaga.
    pub confirm_delete: bool,
}

/// Placa de vídeo fora do jogo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Temps {
    pub gpu_c: Option<u32>,
    pub gpu_util: Option<f32>,
    /// (usada, total) em bytes.
    pub vram: Option<(u64, u64)>,
}

/// Estado do timer de foco para desenhar.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Focus {
    pub left: u32,
    pub running: bool,
    /// Começou (rodando ou pausado).
    pub active: bool,
    /// É a pausa do Pomodoro (verde).
    pub brk: bool,
    /// Ciclos de foco já feitos.
    pub done: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    PhonePair,
    PhoneAccept,
    PhoneReject,
    PhoneUnpair,
    PhoneMute,
    PhoneFind,
    PhoneReply(u8),
    PhoneDismiss(u8),
    PhoneSend,
    /// Resultado do lançador.
    LaunchItem(u8),
    /// App do painel do lançador (mais usados e, depois, sugeridos).
    LaunchApp(u8),
    /// Botão da prévia do lançador: 0 abre, 1 mostra na pasta, 2 favorito.
    LaunchDo(u8),
    /// Botão de uma atividade: (atividade, botão).
    ActButton(u16, u8),
    ActDismiss(u16),
    QuickTimer,
    Stopwatch,
    SpotLike,
    ShelfOpen(u16),
    ShelfRemove(u16),
    ShelfClear,
    /// Alça para arrastar tudo de uma vez.
    ShelfAll,
    /// Conexão SSH da lista (índice).
    SshOpen(u16),
    /// Abre a janela de gerenciar conexões.
    SshManage,
    Prev,
    TogglePlay,
    Next,
    /// Clique na barra de progresso; a posição vem do x do clique.
    Seek,
    Tab(Tab),
    ToggleBt,
    ToggleWifi,
    /// Bloco de rede sem Wi-Fi: abre as configurações de rede.
    OpenNet,
    NotifRemove(u32),
    NotifClear,
    OpenNotifSettings,
    ToggleFocus,
    ConnectCalendar,
    OpenConfig,
    /// Clique numa linha da letra: pula para ela.
    LyricSeek(u32),
    SettingsClose,
    SettingsCat(u8),
    /// Liga/desliga ou botão.
    SettingsItem(u16),
    SettingsSlider(u16),
    SettingsChoice(u16, u8),
    SettingsText(u16),
    SettingsPreset(u16, u8),
    /// Liga/desliga a extensão N da lista.
    SettingsExt(u8),
    CalNew,
    /// Clique num evento da aba Hoje: abre para editar.
    CalEdit(u8),
    /// Entrar na reunião do evento N (abre o link).
    CalJoin(u8),
    ComposeDelete,
    CalMeetNow,
    ComposeTitle,
    /// Dia do mês mostrado no calendário.
    ComposeDay(u8),
    /// −1 / +1 mês.
    ComposeMonth(i8),
    /// Minutos a somar no horário (−60, −15, +15, +60).
    ComposeTime(i16),
    ComposeDur(u8),
    ComposeBefore(u8),
    ComposeEvery(u8),
    ComposeMeet,
    ComposeCancel,
    ComposeCreate,
    TourNext,
    TourTry,
    TourSkip,
    /// Mixer: posição do clique na barra vira o volume do app (índice da linha).
    MixerSet(u8),
    MixerMute(u8),
    /// Notas: campo de nova nota, marcar, lembrete, apagar.
    NoteNew,
    NoteToggle(u8),
    NoteRemind(u8),
    NoteRemove(u8),
    NoteClearDone,
    /// Barra da chamada: liga/desliga o microfone.
    MicMute,
    /// Prateleira: captura de tela (recorte do Windows).
    Capture,
    /// Bloco da GPU: abre o Gerenciador de Tarefas.
    OpenTaskMgr,
    /// Discord: conectar (autorizar no app), mutar, ensurdecer, abrir o portal, desconectar.
    DiscordConnect,
    DiscordMute,
    DiscordDeaf,
    DiscordPortal,
    DiscordForget,
    /// Liga/desliga a entidade N do Home Assistant.
    HomeToggle(u8),
    /// Painel da bateria: faixa de tempo ou coluna do gráfico.
    Battery(crate::bateria::Alvo),
}

impl Action {
    /// Página das Configurações do Windows para o clique com o botão direito.
    pub fn settings_page(&self) -> Option<&'static str> {
        use crate::platform::por_sistema;
        match self {
            Action::ToggleBt => Some(por_sistema("ms-settings:bluetooth", "systemsettings:kcm_bluetooth")),
            Action::ToggleWifi | Action::OpenNet => Some(por_sistema("ms-settings:network-status", "systemsettings:kcm_networkmanagement")),
            Action::Tab(Tab::Notifs) | Action::OpenNotifSettings | Action::NotifRemove(_) | Action::NotifClear => Some(por_sistema("ms-settings:notifications", "systemsettings:kcm_notifications")),
            _ => None,
        }
    }
}

pub struct Theme {
    pub bg: Color,
    pub fg: Color,
    pub dim: Color,
    pub accent: Color,
    pub track: Color,
}

impl Theme {
    pub fn from(cfg: &Config) -> Self {
        Self {
            bg: parse_color(&cfg.colors.background),
            fg: parse_color(&cfg.colors.foreground),
            dim: parse_color(&cfg.colors.secondary),
            accent: parse_color(&cfg.colors.accent),
            track: parse_color(&cfg.colors.track),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OsdKind {
    Volume,
    /// Volume do app que está tocando.
    AppVolume,
    Brightness,
    /// Aviso com texto: aparelho conectou, notificação nova.
    Notice,
    /// Carregador ligado: raio e barra enchendo até a porcentagem.
    Charge,
}

pub struct Frame<'a> {
    pub cfg: &'a Config,
    pub theme: &'a Theme,
    /// 0 = fechada, 1 = aberta (pode passar um pouco de 1 no efeito de mola).
    pub progress: f32,
    /// 0 = largura sem música, 1 = largura com música (animado).
    pub media_mix: f32,
    /// Largura da ilha fechada com conteúdo (px lógicos; animada, segue o texto).
    pub media_w: f32,
    /// Modo auto-ocultar e ponteiro longe: desenha só a faixa invisível de toque.
    pub peek_only: bool,
    pub media: Option<&'a NowPlaying>,
    pub stats: &'a Snapshot,
    pub sys: &'a sys::State,
    pub tab: Tab,
    pub notif_scroll: usize,
    /// Agora, em 100 ns desde 1601 (para "há 5 min").
    pub now_ft: i64,
    pub clock: (u16, u16, u16, u16, u16), // hora, minuto, dia, mês, dia da semana
    pub hovered: Option<Action>,
    /// Deslocamento do título rolando (px); `None` = parado com reticências.
    pub marquee: Option<f32>,
    /// Pop-up: 0 = oculto, 1 = visível (animado).
    pub osd: f32,
    pub osd_kind: OsdKind,
    pub osd_value: f32,
    pub osd_muted: bool,
    pub osd_glyph: char,
    pub osd_title: &'a str,
    pub osd_sub: &'a str,
    pub weather: Option<&'a Weather>,
    pub cal: &'a CalState,
    pub lyrics: Option<&'a Lyrics>,
    /// 0..1: ilha fechada mostrando a linha da letra (mais larga).
    pub lyrics_mix: f32,
    pub focus: Focus,
    /// 0..1: a ilha virou o painel de configurações.
    pub settings_mix: f32,
    pub settings: &'a crate::settings::View,
    pub compose: Option<&'a Compose>,
    /// Cartão do tour de boas-vindas (índice), se estiver aberto.
    pub tour: Option<usize>,
    /// Claude trabalhando (conversa mais recente).
    pub claude: Option<ClaudeView<'a>>,
    /// 0..1: a ilha fechada mostra o Claude em vez da música / relógio.
    pub claude_mix: f32,
    /// Animações vivas: segundos corridos e nível de cada barrinha (0..1).
    pub live: Option<Live>,
    /// Download/cópia em andamento (o primeiro; `others` diz quantos mais).
    pub transfer: Option<TransferView<'a>>,
    /// (câmera, microfone) em uso agora.
    pub privacy: (bool, bool),
    /// Alguém está usando este PC pelo acesso remoto.
    pub remoto: bool,
    pub shelf: &'a [ShelfItem],
    /// Conexões SSH (aba SSH), mais usadas primeiro.
    pub ssh: &'a [SshItem],
    /// Arrastando arquivos por cima da ilha.
    pub shelf_hover: bool,
    /// Relógio da ilha fechada: foco, timer rápido ou cronômetro (o que estiver ativo).
    pub pill_timer: Focus,
    pub quick: Quick,
    /// Bateria dos aparelhos (fone, mouse, controle).
    pub batteries: &'a [crate::battery::Dev],
    /// Histórico da bateria do notebook (só com a aba dela aberta).
    pub bateria: Option<&'a crate::bateria::Dados>,
    pub spotify: Option<SpotView<'a>>,
    pub activities: &'a [crate::activity::Activity],
    pub launcher: Option<&'a crate::launcher::State>,
    pub phone: Option<PhoneView<'a>>,
    /// Aba do Discord (`None` = desligada).
    pub discord: Option<&'a crate::discord::State>,
    /// Rostinho da ilha fechada (`None` = desligado).
    pub face: Option<crate::face::View>,
    /// Confete rolando: segundos desde o estouro (`None` = sem confete).
    pub confetti: Option<f32>,
    /// 0 = ilha aberta compacta, 1 = grande (aba com lista); animado.
    pub size_mix: f32,
    /// Mixer de volume (aba Controles): sistema primeiro, depois os apps com som.
    pub mixer: &'a [MixerRow],
    pub notes: Option<NotesView<'a>>,
    /// Selo da ilha fechada: reunião em andamento ou evento chegando.
    pub badge: Option<Badge<'a>>,
    /// Evento da agenda (índice) que já dá para entrar: botão "Entrar".
    pub join: Option<u8>,
    /// Temperatura e uso da placa de vídeo (aba Controles).
    pub temps: Option<Temps>,
    /// Chamada em andamento (microfone em uso por app de reunião).
    pub call: Option<CallView<'a>>,
    /// Velocidade da rede (bytes/s: baixando, enviando); medida só com a ilha aberta.
    pub net: Option<(f64, f64)>,
    /// Conta-gotas: a cor no ícone do aviso.
    pub swatch: Option<Color>,
    /// "Férias em 12 dias" (aba Hoje).
    pub countdown: Option<&'a str>,
    /// "FLA 1 × 0 PAL · 67'" (aba Hoje).
    pub football: Option<&'a str>,
    /// Botões do Home Assistant (aba Controles).
    pub home: &'a [crate::home::Entity],
    /// Linha das cotações (aba Hoje).
    pub quotes: Option<&'a str>,
}

/// Selo da ilha fechada: ícone e texto curto ("12:34", "10 min").
#[derive(Clone, Copy, Debug)]
pub struct Badge<'a> {
    pub glyph: char,
    pub text: &'a str,
    /// Vermelho (chamada) em vez da cor de destaque.
    pub hot: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct CallView<'a> {
    pub app: &'a str,
    pub secs: u32,
    pub mic_muted: bool,
    pub cam: bool,
}

const RED: Color = [1.0, 0.36, 0.33, 1.0];
/// Vermelho dos avisos de temperatura e carga (um tom mais claro que RED).
const VERMELHO_ALERTA: Color = [1.0, 0.42, 0.38, 1.0];
/// Limiares de alerta: GPU quente (°C), GPU crítica, carga alta e carga crítica.
const GPU_QUENTE_C: u32 = 80;
const GPU_CRITICA_C: u32 = 83;
/// Processador aguenta mais que a placa; em notebook, 90 °C jogando é comum.
const CPU_CRITICA_C: u32 = 95;
const CARGA_ALTA: f32 = 0.85;
const CARGA_CRITICA: f32 = 0.9;
/// Cor de destaque quando o tema ainda não tem uma.
pub const COR_DESTAQUE_PADRAO: Color = [0.35, 0.78, 0.98, 1.0];
const GREEN: Color = [0.19, 0.82, 0.35, 1.0];
pub const G_MIC_OFF: char = '\u{EC54}';
pub const G_CAPTURE: char = '\u{E7A8}';
/// Placa de vídeo (monitor).
pub const G_GPU: char = '\u{E7F4}';
/// Controle de jogo.
pub const G_GAME: char = '\u{E7FC}';
/// Bola (globo): placar do time.
pub const G_BALL: char = '\u{E909}';
pub const G_HEADSET: char = '\u{E95B}';
/// Alto-falante cortado (ensurdecido).
pub const G_DEAF: char = '\u{E74F}';
pub const G_COLOR: char = '\u{E790}';
pub const G_SPEAKER: char = '\u{E7F5}';
pub const G_WINDOWS: char = '\u{E737}';

/// Curto para o rodapé: "1,2M", "40K".
fn rate_short(b: f64) -> String {
    if b >= 1024.0 * 1024.0 {
        format!("{:.1}M", b / 1024.0 / 1024.0).replace('.', ",")
    } else {
        format!("{:.0}K", b / 1024.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MixerRow {
    pub name: String,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone, Copy)]
pub struct NotesView<'a> {
    pub items: &'a [crate::notes::Note],
    /// Escrevendo uma nota nova: (texto, cursor).
    pub input: Option<(&'a str, usize)>,
    /// Agora (segundos Unix), para "em 15 min".
    pub now: i64,
}

/// Aba Celular.
#[derive(Clone, Copy)]
pub struct PhoneView<'a> {
    pub devices: &'a [crate::phone::Device],
    pub my_name: &'a str,
    /// Respondendo: (índice da notificação, texto, cursor).
    pub reply: Option<(usize, &'a str, usize)>,
}

#[derive(Clone, Copy, Default)]
pub struct Quick {
    /// Timer: (rodando, segundos restando); `None` = parado no começo.
    pub timer: Option<(bool, u32)>,
    pub timer_min: u32,
    /// Cronômetro: (rodando, segundos); `None` = zerado.
    pub sw: Option<(bool, u32)>,
}

#[derive(Clone, Copy)]
pub struct SpotView<'a> {
    pub liked: Option<bool>,
    pub next: Option<(&'a str, &'a str)>,
}

#[derive(Clone, Copy)]
pub struct TransferView<'a> {
    pub glyph: char,
    /// Texto inteiro ("Baixando x.pdf", "Copiando arquivos", "Ilhota · CI").
    pub name: &'a str,
    pub pct: Option<f32>,
    /// "45%" ou "120 MB · 3 MB/s".
    pub detail: &'a str,
    pub others: usize,
}

pub struct SshItem {
    pub nome: String,
    /// usuário@host.
    pub detalhe: String,
    /// "há 2 h", ou vazio se nunca usada.
    pub quando: String,
}

pub struct ShelfItem {
    pub name: String,
    /// Chave do ícone já carregado no renderizador.
    pub key: String,
}

#[derive(Clone, Copy, Default)]
pub struct Live {
    pub t: f32,
    pub eq: [f32; 3],
}

#[derive(Clone, Copy)]
pub struct ClaudeView<'a> {
    pub project: &'a str,
    pub text: &'a str,
    /// Pedindo permissão.
    pub waiting: bool,
    /// Outras conversas trabalhando ao mesmo tempo.
    pub others: usize,
}

/// Cor do selo do Claude na ilha.
pub const CLAUDE_COLOR: Color = [0.85, 0.47, 0.34, 1.0];

impl Frame<'_> {
    /// Linha da letra que está sendo cantada agora.
    pub fn lyric_line(&self) -> Option<(usize, &str)> {
        let l = self.lyrics?;
        let m = self.media?;
        let i = l.current(m.position_now())?;
        let text = l.lines[i].1.trim();
        (!text.is_empty()).then_some((i, text))
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn has_media(cfg: &Config, m: Option<&NowPlaying>) -> bool {
    cfg.modules.media && m.is_some_and(|m| !m.title.is_empty() || m.art.is_some())
}

pub const NOTICE_HEIGHT: f32 = 52.0;

/// Forma da ilha dentro da janela, para o progresso dado.
#[allow(clippy::too_many_arguments)]
/// `media_w`: largura da ilha fechada com conteúdo (música/Claude/download), em px lógicos.
pub fn island_shape(cfg: &Config, s: f32, win_w: f32, p: f32, media_mix: f32, media_w: f32, osd: f32, notice: bool, lyrics_mix: f32, settings_mix: f32, size_mix: f32) -> Shape {
    let osd = osd.clamp(0.0, 1.0);
    let cw = lerp(cfg.collapsed_width, media_w, media_mix);
    let cw = lerp(cw, cfg.collapsed_lyrics_width.max(cw), lyrics_mix.clamp(0.0, 1.0));
    let (ow, oh) = if notice { (cfg.notice_width, NOTICE_HEIGHT) } else { (cfg.osd_width, cfg.collapsed_height) };
    let cw = lerp(cw, ow.max(cw), osd);
    let ch = lerp(cfg.collapsed_height, oh.max(cfg.collapsed_height), osd);
    let sm = settings_mix.clamp(0.0, 1.0);
    let (ew, eh) = open_size(cfg, size_mix);
    let w = lerp(lerp(cw, ew, p), crate::settings::PANEL_W, sm) * s;
    let h = lerp(lerp(ch, eh, p), crate::settings::PANEL_H, sm) * s;
    let cr = lerp(cfg.corner_radius, if notice { 22.0 } else { cfg.corner_radius }, osd);
    let r = lerp(lerp(cr, cfg.expanded_corner_radius, p.clamp(0.0, 1.0)), 26.0, sm) * s;
    let notch = cfg.mode == Mode::Notch;
    let y = if notch { 0.0 } else { cfg.offset_y * s };
    Shape {
        rect: Rect::new(((win_w - w) / 2.0).round(), y, w.round(), h.round()),
        top_r: if notch { 0.0 } else { r },
        bottom_r: r,
        ear_r: if notch { cfg.notch_ear_radius * s } else { 0.0 },
    }
}

/// Larguras (px lógicos) que cabem o conteúdo da ilha fechada: (música, Claude/download).
/// Espelha o desenho de cada pílula; respeita o mínimo e o máximo do config.
pub fn fit_widths(r: &mut Renderer, cfg: &Config, media: Option<&NowPlaying>, timer: bool, claude: Option<ClaudeView>, transfer: Option<TransferView>) -> (f32, f32) {
    if !cfg.fit_text {
        return (cfg.collapsed_media_width, cfg.collapsed_media_width);
    }
    let s = r.scale;
    let size = COLLAPSED_TITLE_SIZE * s;
    let pad = (cfg.collapsed_height - 22.0) / 2.0;
    let tw = |r: &mut Renderer, t: &str, sz: f32| r.text_width(t, sz, true) / s;
    let lo = cfg.collapsed_width.min(cfg.collapsed_media_width).max(120.0);
    let hi = cfg.collapsed_max_width.max(lo);
    let clamp = |w: f32| w.ceil().clamp(lo, hi);
    let music = match media.filter(|m| has_media(cfg, Some(m))) {
        Some(m) => {
            let label = if m.artist.is_empty() { m.title.clone() } else { format!("{} · {}", m.title, m.artist) };
            clamp(pad * 2.0 + 22.0 + 10.0 + tw(r, &label, size) + 4.0 + if timer { 46.0 } else { 15.0 } + 12.0)
        }
        None => cfg.collapsed_width,
    };
    let slot = match (claude, transfer) {
        (Some(c), Some(tv)) if !c.waiting => transfer_w(r, &tv, pad, size, s),
        (Some(c), _) => {
            let proj = if c.project.is_empty() { 0.0 } else { tw(r, c.project, size) + 2.0 + 6.0 };
            let text = if c.text.is_empty() { "Trabalhando" } else { c.text };
            pad * 2.0 + 22.0 + 10.0 + proj + tw(r, text, size) + 4.0 + 8.0 + if c.others > 0 { 26.0 } else { 22.0 }
        }
        (None, Some(tv)) => transfer_w(r, &tv, pad, size, s),
        (None, None) => music,
    };
    (music, clamp(slot))
}

fn transfer_w(r: &mut Renderer, tv: &TransferView, pad: f32, size: f32, s: f32) -> f32 {
    let detail = if tv.others > 0 { format!("{}  +{}", tv.detail, tv.others) } else { tv.detail.to_string() };
    let lw = r.text_width(tv.name, size, true) / s;
    let dw = r.text_width(&detail, 11.5 * s, true) / s + 4.0;
    pad * 2.0 + 22.0 + 8.0 + lw + 2.0 + 8.0 + dw + 4.0
}

/// Área do título na ilha fechada com música. `timer`: o lado direito mostra o
/// tempo do foco em vez das barrinhas (precisa de mais espaço).
pub fn collapsed_title_box(isl: Rect, s: f32, timer: bool) -> Rect {
    let pad = (isl.h - 22.0 * s) / 2.0;
    let left = isl.x + pad + 22.0 * s + 10.0 * s;
    let right = isl.x + isl.w - pad - if timer { 46.0 } else { 15.0 } * s - 12.0 * s;
    Rect::new(left, isl.y, (right - left).max(0.0), isl.h)
}

/// Ilha fechada mostrando o Claude: selo, projeto, o que está fazendo.
fn draw_claude_pill(r: &mut Renderer, t: &Theme, isl: Rect, s: f32, a: f32, c: &ClaudeView, live: Option<f32>) {
    let h = isl.h;
    let pad = (h - 22.0 * s) / 2.0;
    let ic = 22.0 * s;
    let icr = Rect::new(isl.x + pad, isl.y + pad, ic, ic);
    let col = if c.waiting { t.accent } else { CLAUDE_COLOR };
    // selo respirando; o sino balança de vez em quando
    let (pulse, wiggle) = match live {
        Some(lt) if c.waiting => (1.0, if (lt % 2.0) < 0.5 { (lt * 40.0).sin() * 1.5 * s } else { 0.0 }),
        Some(lt) => (1.0 + 0.07 * (lt * 3.0).sin(), 0.0),
        None => (1.0, 0.0),
    };
    let (cx, cy) = (icr.x + ic / 2.0, icr.y + ic / 2.0);
    if c.waiting {
        // esperando você: selo com o sino
        r.circle(cx, cy, ic / 2.0, with_alpha(col, a));
        r.icon(G_BELL, Rect::new(icr.x + wiggle, icr.y, icr.w, icr.h), 11.0 * s, with_alpha([0.0, 0.0, 0.0, 1.0], a));
    } else {
        // trabalhando: a faísca do Claude girando devagar e respirando
        let rot = live.map(|lt| lt * 0.9).unwrap_or(0.0);
        if let Some(lt) = live {
            let k = 0.5 + 0.5 * (lt * 3.0).sin();
            r.circle(cx, cy, ic / 2.0 + 1.5 * s * k, with_alpha(col, a * 0.14 * k));
        }
        r.spark(cx, cy, ic / 2.0 * 0.92 * pulse, rot, with_alpha(col, a));
    }
    // direita: "+N" com outras conversas, senão três pontinhos
    let right_w = if c.others > 0 { 26.0 * s } else { 22.0 * s };
    let rr = Rect::new(isl.x + isl.w - pad - right_w, isl.y, right_w, h);
    if c.others > 0 {
        r.text(&format!("+{}", c.others), rr, 11.5 * s, with_alpha(t.dim, a), Align::Right, true);
    } else {
        for i in 0..3 {
            let d = 3.0 * s;
            // onda passando pelos pontinhos (da esquerda para a direita)
            let (k, lift) = match live {
                Some(lt) => {
                    let w = ((lt * 5.0 - (2 - i) as f32 * 0.8).sin() * 0.5 + 0.5).powf(2.0);
                    (0.35 + 0.65 * w, w * 2.5 * s)
                }
                None => (0.45 + 0.25 * i as f32, 0.0),
            };
            r.circle(rr.x + rr.w - (i as f32) * (d * 2.4) - d, isl.y + h / 2.0 - lift, d / 2.0 + 0.4 * s, with_alpha(col, a * k));
        }
    }
    let x = icr.x + ic + 10.0 * s;
    let tw = (rr.x - 8.0 * s - x).max(0.0);
    let size = COLLAPSED_TITLE_SIZE * s;
    let mut tx = x;
    if !c.project.is_empty() {
        let pw = (r.text_width(c.project, size, true) + 2.0 * s).min(tw * 0.45);
        r.text(c.project, Rect::new(tx, isl.y, pw, h), size, with_alpha(t.dim, a), Align::Left, true);
        tx += pw + 6.0 * s;
    }
    let rest = (x + tw - tx).max(0.0);
    if rest > 8.0 * s {
        let text = if c.text.is_empty() { "Trabalhando" } else { c.text };
        r.text(text, Rect::new(tx, isl.y, rest, h), size, with_alpha(t.fg, a), Align::Left, true);
    }
}

pub const COLLAPSED_TITLE_SIZE: f32 = 12.5;
pub const MARQUEE_GAP: f32 = 36.0;
pub const NOTIF_ROW_H: f32 = 32.0;

const WEEKDAYS: [&str; 7] = ["dom", "seg", "ter", "qua", "qui", "sex", "sáb"];
const MONTHS: [&str; 12] = ["jan", "fev", "mar", "abr", "mai", "jun", "jul", "ago", "set", "out", "nov", "dez"];

const G_PREV: char = '\u{E892}';
const G_NEXT: char = '\u{E893}';
const G_PLAY: char = '\u{E768}';
const G_PAUSE: char = '\u{E769}';
pub const G_MUSIC: char = '\u{EC4F}';
const G_PLUG: char = '\u{E83E}';
const G_VOLUME: char = '\u{E767}';
const G_MUTE: char = '\u{E74F}';
const G_BRIGHT: char = '\u{E706}';
const G_SETTINGS: char = '\u{E713}';
const G_CONTROLS: char = '\u{E8A9}';
pub const G_BELL: char = '\u{EA8F}';
pub const G_SHELF: char = '\u{E7B8}';
pub const G_DOWNLOAD: char = '\u{E896}';
pub const G_COPY: char = '\u{E8C8}';
pub const G_MIC: char = '\u{E720}';
pub const G_CAM: char = '\u{E714}';
pub const G_CODE: char = '\u{E943}';
pub const G_ACTIVITY: char = '\u{E9D9}';
pub const G_PHONE: char = '\u{E8EA}';
pub const G_NOTES: char = '\u{E70B}';
pub const G_SSH: char = '\u{E756}';
pub const G_ADD: char = '\u{E710}';
pub const G_EYE: char = '\u{E890}';
pub const G_RAIN: char = G_CLOUD;
/// Selo "ao vivo": no lugar do ícone, um ponto vermelho.
pub const G_LIVE: char = '\u{25CF}';
pub const G_CALL: char = '\u{E717}';
pub const G_RENDER: char = '\u{E714}';
pub const G_SYNC: char = '\u{E895}';
pub const G_HEART: char = '\u{EB51}';
pub const G_HEART_FILL: char = '\u{EB52}';
pub const G_STOPWATCH: char = '\u{E916}';
pub const G_HOURGLASS: char = '\u{E823}';
pub const G_BULB: char = '\u{EA80}';
pub const G_POWER: char = '\u{E7E8}';
pub const G_HOME: char = '\u{E80F}';
/// Gráfico (cotações).
pub const G_CHART: char = '\u{E9D2}';
pub const G_BATTERY: char = '\u{E83F}';
pub const G_STAR: char = crate::render::SPARK;
pub const G_BT: char = '\u{E702}';
pub const G_WIFI: char = '\u{E701}';
const G_ETH: char = '\u{E839}';
const G_LYRICS: char = '\u{E8D2}';
const G_TODAY: char = '\u{E787}';
pub const G_TODAY_PUB: char = G_TODAY;
pub const G_TIMER: char = '\u{E916}';
const G_SUN: char = '\u{E706}';
const G_MOON: char = '\u{E708}';
const G_CLOUD: char = '\u{E753}';
pub const G_CHECK: char = '\u{E73E}';
pub const G_INFO: char = '\u{E946}';
pub const G_WARN: char = '\u{E7BA}';
pub const G_ERROR: char = '\u{E783}';
/// Fechar (X) de pop-ups e listas.
pub const G_CLOSE: char = '\u{E711}';

/// Largura do rostinho (px lógicos).
pub const FACE_W: f32 = 20.0;

/// Rostinho: dois olhinhos e uma boca, coloridos conforme o humor.
pub fn draw_face(r: &mut Renderer, t: &Theme, cx: f32, cy: f32, s: f32, a: f32, v: &crate::face::View) {
    let p = &v.p;
    let col = |c: [f32; 3], k: f32| [c[0], c[1], c[2], a * k];
    let look = v.look * 1.6 * s;
    // pulinho na batida
    let cy = cy - v.bob * 2.4 * s;
    let ey = cy - 2.2 * s;
    let pill = (1.0 - p.eye_arc) * (1.0 - p.squint) * (1.0 - p.asleep);
    for side in [-1.0f32, 1.0] {
        let ex = cx + side * 4.6 * s + look;
        if pill > 0.01 {
            let w = p.eye_w * s;
            let h = (p.eye_h * (1.0 - v.blink)).max(1.4) * s;
            r.round_rect(Rect::new(ex - w / 2.0, ey - h / 2.0, w, h), w / 2.0, col(p.eye_col, pill));
            // brilhinho no olho aberto
            if h > 4.0 * s {
                r.circle(ex - w * 0.12, ey - h * 0.24, w * 0.22, [1.0, 1.0, 1.0, a * pill * 0.85]);
            }
        }
        if p.eye_arc > 0.01 {
            // "^": fecha um pouco ao piscar
            let lift = 3.4 * (1.0 - v.blink * 0.7) * s;
            r.stroke_curve((ex - 2.4 * s, ey + 1.2 * s), (ex, ey + 1.2 * s - lift * 2.0), (ex + 2.4 * s, ey + 1.2 * s), 1.9 * s, col(p.eye_col, p.eye_arc));
        }
        if p.asleep > 0.01 {
            // dormindo: olho fechado em arco para baixo
            r.stroke_curve((ex - 2.4 * s, ey - 0.4 * s), (ex, ey + 2.2 * s), (ex + 2.4 * s, ey - 0.4 * s), 1.7 * s, col(p.eye_col, p.asleep));
        }
        if p.squint > 0.01 {
            // "> <": as pontas apontam para o meio
            let tip = (ex - side * 1.6 * s, ey);
            let back = ex + side * 1.8 * s;
            let c = col(p.eye_col, p.squint);
            r.stroke_curve((back, ey - 2.6 * s), ((back + tip.0) / 2.0, ey - 1.3 * s), tip, 1.7 * s, c);
            r.stroke_curve((back, ey + 2.6 * s), ((back + tip.0) / 2.0, ey + 1.3 * s), tip, 1.7 * s, c);
        }
    }
    let mx = cx + look * 0.4;
    let my = cy + 5.4 * s;
    if p.blush > 0.01 {
        for side in [-1.0f32, 1.0] {
            r.circle(cx + side * 8.0 * s, my - 2.0 * s, 1.8 * s, [1.0, 0.45, 0.6, a * 0.35 * p.blush]);
        }
    }
    match v.sky {
        crate::face::Sky::Clear => {}
        crate::face::Sky::Rain => {
            // guarda-chuva por cima da cabeça e duas gotinhas
            let (top, base, rw) = (cy - 12.0 * s, cy - 7.6 * s, 9.5 * s);
            let mut pts = Vec::with_capacity(16);
            for i in 0..=12 {
                let t = std::f32::consts::PI * i as f32 / 12.0;
                pts.push((cx - rw * t.cos(), base - (base - top) * t.sin()));
            }
            // borda de baixo em ondinhas
            for i in (0..3).rev() {
                let x = cx - rw + (i as f32 + 0.5) * (2.0 * rw / 3.0);
                pts.push((x, base - 1.3 * s));
            }
            r.fill_poly(&pts, [0.42, 0.66, 1.0, a]);
            r.circle(cx, top - 0.6 * s, 1.0 * s, [0.42, 0.66, 1.0, a]);
            for (dx, dy) in [(-12.5f32, -1.0f32), (12.0, 3.0)] {
                r.circle(cx + dx * s, cy + dy * s, 1.1 * s, [0.55, 0.78, 1.0, a * 0.9]);
            }
        }
        crate::face::Sky::Hot => {
            // gotinha de suor na testa
            let (dx, dy) = (cx + 8.6 * s, cy - 6.4 * s);
            r.fill_poly(&[(dx, dy - 3.2 * s), (dx - 1.6 * s, dy), (dx + 1.6 * s, dy)], [0.6, 0.86, 1.0, a]);
            r.circle(dx, dy + 0.2 * s, 1.65 * s, [0.6, 0.86, 1.0, a]);
        }
        crate::face::Sky::Cold => {
            // cachecol listrado embaixo da boca
            let red: Color = [0.93, 0.33, 0.36, a];
            let band = Rect::new(cx - 9.0 * s, cy + 8.6 * s, 18.0 * s, 2.8 * s);
            r.round_rect(band, 1.4 * s, red);
            r.round_rect(Rect::new(cx + 3.6 * s, cy + 9.6 * s, 2.6 * s, 4.6 * s), 1.0 * s, red);
            for i in 0..3 {
                r.round_rect(Rect::new(cx - 6.0 * s + i as f32 * 4.5 * s, band.y, 1.1 * s, band.h), 0.4 * s, [1.0, 1.0, 1.0, a * 0.75]);
            }
        }
    }
    if p.asleep > 0.5 {
        let k = (p.asleep - 0.5) * 2.0;
        r.text("z", Rect::new(cx + 9.0 * s, cy - 12.0 * s, 8.0 * s, 9.0 * s), 7.5 * s, col(p.eye_col, 0.8 * k), Align::Center, true);
        r.text("z", Rect::new(cx + 13.5 * s, cy - 17.0 * s, 8.0 * s, 8.0 * s), 6.0 * s, col(p.eye_col, 0.55 * k), Align::Center, true);
    }
    let line = 1.0 - p.mouth_open;
    if line > 0.01 {
        let hw = p.mouth_w * s / 2.0;
        let depth = p.mouth_curve * s;
        r.stroke_curve((mx - hw, my - depth * 0.3), (mx, my + depth * 1.4), (mx + hw, my - depth * 0.3), 1.7 * s, col(p.mouth_col, line));
    }
    if p.mouth_open > 0.01 {
        let rad = 2.3 * s * p.mouth_open.max(0.4);
        r.circle(mx, my, rad, col(p.mouth_col, p.mouth_open));
        r.circle(mx, my, rad * 0.5, with_alpha(t.bg, a * p.mouth_open));
    }
}

/// Ícone para o `icon` que um script mandou.
pub fn glyph_for(name: &str) -> char {
    match name.to_lowercase().as_str() {
        "check" | "ok" | "success" => G_CHECK,
        "warn" | "warning" => G_WARN,
        "error" | "fail" | "erro" => G_ERROR,
        "music" => G_MUSIC,
        "timer" => G_TIMER,
        "bell" | "claude-wait" => G_BELL,
        "claude" => G_STAR,
        "code" | "build" | "terminal" => G_CODE,
        "download" => G_DOWNLOAD,
        "copy" => G_COPY,
        "video" | "render" => G_RENDER,
        "cloud" | "deploy" | "upload" => G_CLOUD,
        "sync" => G_SYNC,
        "activity" => G_ACTIVITY,
        "game" | "jogo" => G_GAME,
        _ => G_INFO,
    }
}

fn mmss_u(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

pub(crate) fn mmss(secs: f64) -> String {
    let t = secs.max(0.0) as u64;
    if t >= 3600 {
        format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60)
    } else {
        format!("{}:{:02}", t / 60, t % 60)
    }
}

fn ago(now: i64, then: i64) -> String {
    if then <= 0 || now <= 0 {
        return String::new();
    }
    let min = ((now - then).max(0) / 600_000_000) as u64;
    match min {
        0 => "agora".into(),
        1..=59 => format!("{min} min"),
        60..=1439 => format!("{} h", min / 60),
        _ => format!("{} d", min / 1440),
    }
}

/// Quantas notificações cabem na aba aberta.
pub fn notif_rows(cfg: &Config) -> usize {
    let h = if is_list_tab(cfg, Tab::Notifs) { cfg.list_height } else { cfg.expanded_height };
    let body_h = h - 36.0 - footer_h(cfg);
    (((body_h - 22.0) / NOTIF_ROW_H).floor() as usize).max(1)
}

/// Linha de detalhe do aviso na ilha (onde fica "clique para atualizar"). Só o clique ali age.
pub fn aviso_sub_rect(isl: Rect, s: f32) -> Rect {
    let pad = 10.0 * s;
    let ic = isl.h - pad * 2.0;
    let tx = isl.x + pad + ic + 10.0 * s;
    let tw = isl.x + isl.w - 16.0 * s - tx;
    Rect::new(tx, isl.y + isl.h / 2.0, tw, 16.0 * s)
}

/// Desenha um quadro e devolve as áreas clicáveis.
pub fn draw(r: &mut Renderer, f: &Frame) -> Vec<(Rect, Action)> {
    let s = r.scale;
    let cfg = f.cfg;
    let t = f.theme;
    let mut hits = Vec::new();

    if f.peek_only {
        // alfa mínimo: invisível, mas ainda recebe o ponteiro
        let w = cfg.collapsed_width * s;
        r.round_rect(Rect::new((r.width as f32 - w) / 2.0, 0.0, w, 4.0 * s), 0.0, [0.0, 0.0, 0.0, 1.0 / 255.0]);
        return hits;
    }

    let media = f.media.filter(|m| has_media(cfg, Some(m)));
    let art_col = media.and_then(|m| m.art.as_ref().and_then(|b| r.art_color(m.art_id, b)));
    let accent = match art_col {
        Some(c) if cfg.accent_from_art => c,
        _ => t.accent,
    };

    let notice = f.osd_kind == OsdKind::Notice;
    let shape = island_shape(cfg, s, r.width as f32, f.progress, f.media_mix, f.media_w, f.osd, notice, f.lyrics_mix, f.settings_mix, f.size_mix);
    let isl = shape.rect;
    // música tocando: a ilha pega a cor da capa (só no tema escuro)
    let lum = t.bg[0] * 0.3 + t.bg[1] * 0.59 + t.bg[2] * 0.11;
    let bg = match (art_col, media) {
        (Some(c), Some(m)) if cfg.music_color && m.playing && lum < 0.35 => [c[0] * 0.34, c[1] * 0.34, c[2] * 0.34, t.bg[3]],
        _ => t.bg,
    };
    r.fill_shape(&shape, &Fill::Solid(bg));

    let p = f.progress.clamp(0.0, 1.0);
    let a_closed = (1.0 - p * 2.5).clamp(0.0, 1.0);
    let osd = f.osd.clamp(0.0, 1.0);
    let a_small = a_closed * (1.0 - osd);
    let a_osd = a_closed * osd;
    let a_big = ((p - 0.55) / 0.45).clamp(0.0, 1.0);

    // brilho com a cor da capa, vindo do canto da capa (só na aba de música)
    if cfg.art_glow && p > 0.0 && matches!(f.tab, Tab::Media | Tab::Lyrics) {
        if let Some(col) = art_col {
            let strength = cfg.art_glow_strength.clamp(0.0, 1.0) * p;
            let cx = isl.x + 18.0 * s + 48.0 * s;
            let cy = isl.y + 18.0 * s + 48.0 * s;
            r.fill_shape(&shape, &Fill::Radial { cx, cy, rx: isl.w * 0.8, ry: isl.h * 1.2, inner: with_alpha(col, strength), outer: with_alpha(col, 0.0) });
        }
    }

    // ---------- fechada ----------
    let cm = if f.claude.is_some() || f.transfer.is_some() { f.claude_mix.clamp(0.0, 1.0) } else { 0.0 };
    if a_small * cm > 0.0 {
        // entra subindo de baixo
        let dy = if f.live.is_some() { (1.0 - cm) * 10.0 * s } else { 0.0 };
        let pr = Rect::new(isl.x, isl.y + dy, isl.w, isl.h);
        r.push_clip(isl);
        // o Claude pedindo algo ganha; senão a transferência aparece no lugar dele
        match (f.claude, f.transfer) {
            (Some(c), Some(tv)) if !c.waiting => draw_transfer_pill(r, t, pr, s, a_small * cm, &tv, accent),
            (Some(c), _) => draw_claude_pill(r, t, pr, s, a_small * cm, &c, f.live.map(|l| l.t)),
            (None, Some(tv)) => draw_transfer_pill(r, t, pr, s, a_small * cm, &tv, accent),
            (None, None) => {}
        }
        r.pop_clip();
    }
    let a_small = a_small * (1.0 - cm);
    let shell = isl;
    // a música sai subindo quando é a vez do Claude
    let isl = if f.live.is_some() && cm > 0.0 { Rect::new(isl.x, isl.y - cm * 10.0 * s, isl.w, isl.h) } else { isl };
    let clipped = cm > 0.0;
    if clipped {
        r.push_clip(shell);
    }
    if a_small > 0.0 {
        let h = isl.h;
        let pad = (h - 22.0 * s) / 2.0;
        match media {
            Some(m) => {
                let art = Rect::new(isl.x + pad, isl.y + pad, 22.0 * s, 22.0 * s);
                if let Some(bytes) = &m.art {
                    r.image(m.art_id, bytes, art, 6.0 * s, a_small);
                } else {
                    r.icon(G_MUSIC, art, 13.0 * s, with_alpha(t.fg, a_small));
                }

                // título: rolando (com clip) ou parado com reticências; ou a linha da letra
                let timer = f.pill_timer.active || f.badge.is_some();
                let mut tb = collapsed_title_box(isl, s, timer);
                // "AO VIVO 01:23:45" é mais largo que o espaço do selo: o título cede
                let badge_w = f.badge.map_or(0.0, |b| if b.glyph == G_LIVE { r.text_width(b.text, 12.5 * s, true) + 14.0 * s } else { 46.0 * s }).max(46.0 * s);
                tb.w = (tb.w - (badge_w - 46.0 * s).max(0.0)).max(0.0);
                let fg = with_alpha(t.fg, a_small * f.media_mix.clamp(0.0, 1.0));
                let size = COLLAPSED_TITLE_SIZE * s;
                let lyric = if f.lyrics_mix > 0.0 { f.lyric_line() } else { None };
                let label = if m.artist.is_empty() { m.title.clone() } else { format!("{} · {}", m.title, m.artist) };
                if let Some((_, line)) = lyric.filter(|_| tb.w > 8.0 * s) {
                    r.text(line, tb, size, fg, Align::Left, true);
                } else if tb.w > 8.0 * s {
                    match f.marquee {
                        Some(off) => {
                            let tw = r.text_width(&label, size, true);
                            r.push_clip(tb);
                            r.text_raw(&label, tb.x - off, tb.y, tb.h, size, fg, true);
                            r.text_raw(&label, tb.x - off + tw + MARQUEE_GAP * s, tb.y, tb.h, size, fg, true);
                            r.pop_clip();
                        }
                        None => r.text(&label, tb, size, fg, Align::Left, true),
                    }
                }

                if let Some(b) = f.badge {
                    let tr = Rect::new(isl.x + isl.w - pad - badge_w, isl.y, badge_w, h);
                    let col = if b.hot { RED } else { accent };
                    if b.glyph == G_LIVE {
                        r.circle(tr.x + 4.0 * s, isl.y + h / 2.0, 4.0 * s, with_alpha(RED, a_small));
                        r.text(b.text, Rect::new(tr.x + 14.0 * s, tr.y, tr.w - 14.0 * s, h), 12.5 * s, with_alpha(col, a_small), Align::Right, true);
                    } else {
                        r.text(b.text, tr, 12.5 * s, with_alpha(col, a_small), Align::Right, true);
                    }
                } else if timer {
                    let tr = Rect::new(isl.x + isl.w - pad - 46.0 * s, isl.y, 46.0 * s, h);
                    let col = if f.pill_timer.brk { GREEN } else if f.pill_timer.running { accent } else { t.dim };
                    r.text(&mmss_u(f.pill_timer.left), tr, 12.5 * s, with_alpha(col, a_small), Align::Right, true);
                } else if let (false, Some(v)) = (m.playing, f.face) {
                    // música pausada: no lugar das barrinhas paradas, o rostinho
                    draw_face(r, t, isl.x + isl.w - pad - 9.0 * s, isl.y + h / 2.0, s * 0.9, a_small, &v);
                } else if let (true, Some(v)) = (f.cfg.face_music, f.face) {
                    // tocando: o rostinho dança no ritmo
                    draw_face(r, t, isl.x + isl.w - pad - 9.0 * s, isl.y + h / 2.0, s * 0.9, a_small, &v);
                } else {
                    // três barrinhas: no ritmo do som (animações ligadas) ou paradas
                    let heights: [f32; 3] = match f.live {
                        Some(l) if m.playing => [4.0 + l.eq[0] * 12.0, 4.0 + l.eq[1] * 14.0, 4.0 + l.eq[2] * 11.0],
                        _ if m.playing => [10.0, 16.0, 7.0],
                        _ => [4.0, 4.0, 4.0],
                    };
                    let bw = 3.0 * s;
                    let gap = 3.0 * s;
                    let x0 = isl.x + isl.w - pad - (bw * 3.0 + gap * 2.0) - 2.0 * s;
                    for (i, bh) in heights.iter().enumerate() {
                        let bh = bh * s;
                        let x = x0 + i as f32 * (bw + gap);
                        r.round_rect(Rect::new(x, isl.y + (h - bh) / 2.0, bw, bh), bw / 2.0, with_alpha(accent, a_small));
                    }
                }
            }
            None if f.badge.is_some() => {
                let b = f.badge.unwrap();
                let col = if b.hot { RED } else { accent };
                let tw = r.text_width(b.text, 13.0 * s, true);
                let x0 = isl.x + (isl.w - 20.0 * s - tw) / 2.0;
                if b.glyph == G_LIVE {
                    r.circle(x0 + 7.0 * s, isl.y + isl.h / 2.0, 4.0 * s, with_alpha(RED, a_small));
                } else {
                    r.icon(b.glyph, Rect::new(x0, isl.y, 18.0 * s, isl.h), 12.0 * s, with_alpha(col, a_small));
                }
                r.text(b.text, Rect::new(x0 + 20.0 * s, isl.y, tw + 2.0 * s, isl.h), 13.0 * s, with_alpha(t.fg, a_small), Align::Left, true);
            }
            None if f.pill_timer.active => {
                let col = if f.pill_timer.brk { GREEN } else if f.pill_timer.running { accent } else { t.dim };
                let tw = 70.0 * s;
                let x0 = isl.x + (isl.w - tw) / 2.0;
                r.icon(G_TIMER, Rect::new(x0, isl.y, 18.0 * s, isl.h), 12.0 * s, with_alpha(col, a_small));
                r.text(&mmss_u(f.pill_timer.left), Rect::new(x0 + 20.0 * s, isl.y, tw - 20.0 * s, isl.h), 13.0 * s, with_alpha(t.fg, a_small), Align::Left, true);
            }
            None if cfg.modules.clock => {
                let (hh, mm, ..) = f.clock;
                let txt = format!("{hh:02}:{mm:02}");
                match f.face {
                    Some(v) => {
                        // rostinho e relógio juntos, centralizados
                        let tw = r.text_width(&txt, 13.0 * s, true);
                        let fw = FACE_W * 1.15 * s;
                        let gap = 8.0 * s;
                        let x0 = isl.x + (isl.w - fw - gap - tw) / 2.0;
                        draw_face(r, t, x0 + fw / 2.0, isl.y + isl.h / 2.0 - 0.8 * s, s * 1.15, a_small, &v);
                        r.text(&txt, Rect::new(x0 + fw + gap, isl.y, tw + 2.0 * s, isl.h), 13.0 * s, with_alpha(t.fg, a_small), Align::Left, true);
                    }
                    None => r.text(&txt, isl, 13.0 * s, with_alpha(t.fg, a_small), Align::Center, true),
                }
            }
            None => {
                if let Some(v) = f.face {
                    draw_face(r, t, isl.x + isl.w / 2.0, isl.y + isl.h / 2.0, s, a_small, &v);
                }
            }
        }
    }
    if clipped {
        r.pop_clip();
    }
    let isl = shell;

    // barrinha do download/cópia e pontinhos de câmera/microfone (por cima de tudo)
    let a_line = a_closed * (1.0 - osd);
    if a_line > 0.0 {
        if let Some(tv) = f.transfer {
            let lh = 2.5 * s;
            let x0 = isl.x + isl.h * 0.5;
            let w = isl.w - isl.h;
            let y = isl.y + isl.h - lh - 2.5 * s;
            let track = Rect::new(x0, y, w, lh);
            r.round_rect(track, lh / 2.0, with_alpha(t.track, a_line));
            match tv.pct {
                Some(p) => r.round_rect(Rect::new(x0, y, (w * p).max(lh), lh), lh / 2.0, with_alpha(accent, a_line)),
                None => {
                    // sem total: um pedaço indo e vindo
                    let seg = w * 0.28;
                    let k = f.live.map(|l| (l.t * 0.55) % 1.0).unwrap_or(0.35);
                    r.push_clip(track);
                    r.round_rect(Rect::new(x0 - seg + k * (w + seg), y, seg, lh), lh / 2.0, with_alpha(accent, a_line));
                    r.pop_clip();
                }
            }
        }
        if f.remoto {
            r.circle(isl.x + 5.5 * s, isl.y + isl.h / 2.0, 2.8 * s, with_alpha([1.0, 0.27, 0.23, 1.0], a_line));
        }
        let (cam, mic) = f.privacy;
        if cam || mic {
            let x = isl.x + isl.w - 5.5 * s;
            let cy = isl.y + isl.h / 2.0;
            let rad = 2.4 * s;
            let green = with_alpha([0.19, 0.82, 0.35, 1.0], a_line);
            let orange = with_alpha([1.0, 0.62, 0.04, 1.0], a_line);
            match (cam, mic) {
                (true, true) => {
                    r.circle(x, cy - 3.6 * s, rad, green);
                    r.circle(x, cy + 3.6 * s, rad, orange);
                }
                (true, false) => r.circle(x, cy, rad, green),
                _ => r.circle(x, cy, rad, orange),
            }
        }
    }

    // ---------- pop-up ----------
    if a_osd > 0.0 {
        let fg = with_alpha(t.fg, a_osd);
        if notice {
            // aviso: ícone redondo + título + linha de detalhe
            let pad = 10.0 * s;
            let ic = isl.h - pad * 2.0;
            let icr = Rect::new(isl.x + pad, isl.y + pad, ic, ic);
            if let Some(sw) = f.swatch {
                // conta-gotas: a própria cor, com borda clara para cores escuras
                r.circle(icr.x + ic / 2.0, icr.y + ic / 2.0, ic / 2.0, with_alpha([1.0, 1.0, 1.0, 1.0], a_osd * 0.35));
                r.circle(icr.x + ic / 2.0, icr.y + ic / 2.0, ic / 2.0 - 1.5 * s, [sw[0], sw[1], sw[2], a_osd]);
            } else {
                r.circle(icr.x + ic / 2.0, icr.y + ic / 2.0, ic / 2.0, with_alpha(accent, a_osd * 0.9));
                r.icon(f.osd_glyph, icr, 14.0 * s, with_alpha([0.0, 0.0, 0.0, 1.0], a_osd));
            }
            let tx = icr.x + ic + 10.0 * s;
            let tw = isl.x + isl.w - 16.0 * s - tx;
            let mid = isl.y + isl.h / 2.0;
            r.text(f.osd_title, Rect::new(tx, mid - 17.0 * s, tw, 17.0 * s), 12.5 * s, fg, Align::Left, true);
            r.text(f.osd_sub, aviso_sub_rect(isl, s), 11.5 * s, with_alpha(t.dim, a_osd), Align::Left, false);
        } else {
            let h = isl.h;
            let pad = 12.0 * s;
            let glyph = match (f.osd_kind, f.osd_muted) {
                (OsdKind::Volume | OsdKind::AppVolume, true) => G_MUTE,
                (OsdKind::AppVolume, false) => G_MUSIC,
                (OsdKind::Brightness, _) => G_BRIGHT,
                (OsdKind::Charge, _) => G_PLUG,
                _ => G_VOLUME,
            };
            let charge = f.osd_kind == OsdKind::Charge;
            r.icon(glyph, Rect::new(isl.x + pad, isl.y, 20.0 * s, h), 14.0 * s, if charge { with_alpha(GREEN, a_osd) } else { fg });
            let pct_w = 36.0 * s;
            // carga: a barra enche junto com a abertura do pop-up
            let val = if f.osd_muted { 0.0 } else if charge { f.osd_value.clamp(0.0, 1.0) * osd * osd } else { f.osd_value.clamp(0.0, 1.0) };
            let shown = if charge { format!("{:.0}%", f.osd_value.clamp(0.0, 1.0) * 100.0) } else { format!("{:.0}%", val * 100.0) };
            r.text(&shown, Rect::new(isl.x + isl.w - pad - pct_w, isl.y, pct_w, h), 12.5 * s, fg, Align::Right, true);
            let bx = isl.x + pad + 20.0 * s + 10.0 * s;
            let bw = (isl.x + isl.w - pad - pct_w - 8.0 * s) - bx;
            let bh = 5.0 * s;
            let by = isl.y + (h - bh) / 2.0;
            if bw > bh {
                r.round_rect(Rect::new(bx, by, bw, bh), bh / 2.0, with_alpha(t.track, a_osd));
                if val > 0.0 {
                    r.round_rect(Rect::new(bx, by, (bw * val).max(bh), bh), bh / 2.0, with_alpha(if f.osd_muted { t.dim } else if charge { GREEN } else { accent }, a_osd));
                }
            }
        }
    }

    // ---------- configurações ----------
    if f.settings_mix > 0.0 {
        let a = ((f.settings_mix - 0.5) / 0.5).clamp(0.0, 1.0) * ((p - 0.55) / 0.45).clamp(0.0, 1.0);
        if a > 0.0 {
            let mut h = match (f.launcher, f.compose) {
                (None, None) if f.tour.is_some() => crate::tour::draw(r, t, accent, isl, a, f.tour.unwrap_or(0), &crate::tour::passos(cfg), f.hovered, a > 0.9),
                (Some(l), _) => draw_launcher(r, t, accent, isl, a, l, f.hovered, a > 0.9),
                (None, Some(cp)) => crate::compose::draw(r, t, accent, isl, a, cp, f.hovered, a > 0.9),
                (None, None) => crate::settings::draw(r, cfg, t, isl, a, f.settings, f.hovered, a > 0.9),
            };
            hits.append(&mut h);
            if let Some(l) = f.launcher {
                hits.append(&mut crate::launcher_painel::desenhar(r, t, accent, bg, &shape, a, l, f.hovered, a > 0.9));
            }
        }
        return hits;
    }

    // ---------- aberta ----------
    if a_big > 0.0 {
        let pad = 18.0 * s;
        let footer_h = footer_h(cfg) * s;
        let body = Rect::new(isl.x + pad, isl.y + pad, isl.w - pad * 2.0, isl.h - pad * 2.0 - footer_h);
        let ctx = Ctx { t, accent, a: a_big, hovered: f.hovered, live: a_big > 0.9 };

        match f.tab {
            Tab::Media => draw_media(r, f, &ctx, media, body, &mut hits),
            Tab::Lyrics => draw_lyrics(r, f, &ctx, media, body, &mut hits),
            Tab::Today => draw_today(r, f, &ctx, body, &mut hits),
            Tab::Controls => draw_controls(r, f, &ctx, body, &mut hits),
            Tab::Notifs => draw_notifs(r, f, &ctx, body, &mut hits),
            Tab::Shelf => draw_shelf(r, f, &ctx, body, &mut hits),
            Tab::Ssh => draw_ssh(r, f, &ctx, body, &mut hits),
            Tab::Activity => draw_activity(r, f, &ctx, body, &mut hits),
            Tab::Phone => draw_phone(r, f, &ctx, body, &mut hits),
            Tab::Notes => draw_notes(r, f, &ctx, body, &mut hits),
            Tab::Discord => draw_discord(r, f, &ctx, body, &mut hits),
            Tab::Battery => {
                let sobre = match f.hovered {
                    Some(Action::Battery(x)) => Some(x),
                    _ => None,
                };
                let alvos = crate::bateria::painel(r, body, f.bateria, with_alpha(t.fg, a_big), accent, sobre);
                if ctx.live {
                    hits.extend(alvos.into_iter().map(|(c, x)| (c, Action::Battery(x))));
                }
            }
            Tab::Settings => {}
        }

        // rodapé: CPU, RAM, bateria | hora | abas
        let fy = isl.y + isl.h - pad - footer_h + 8.0 * s;
        let fh = footer_h - 8.0 * s;
        let fg = with_alpha(t.fg, a_big);
        let dim = with_alpha(t.dim, a_big);
        let mut x = body.x;
        // abas primeiro: se ocupariam mais de 60% do rodapé, os botões encolhem
        let tabs = visible_tabs(cfg, !f.activities.is_empty());
        let gap = 3.0 * s;
        let nt = tabs.len() as f32;
        let tsz = if tabs.len() > 1 { tab_size(cfg, s, body.w, tabs.len()) } else { tab_btn(cfg) * s };
        let tabs_w = if tabs.len() > 1 { nt * tsz + (nt - 1.0) * gap } else { 0.0 };
        let tx0 = body.x + body.w - tabs_w;
        // tudo que fica à esquerda termina antes deste ponto
        let limit = tx0 - if tabs_w > 0.0 { 10.0 * s } else { 0.0 };
        // bateria: logo depois dos medidores, que lhe guardam o lugar
        let bat = f.stats.battery.filter(|_| cfg.modules.battery).map(|b| {
            let txt = format!("{}%", b.percent);
            let w = 14.0 * s + r.text_width(&txt, 11.5 * s, true) + 1.0 * s;
            (b, txt, w)
        });
        if let Some(cv) = f.call {
            // em chamada: app e tempo, botão do microfone, câmera
            r.circle(x + 4.0 * s, fy + fh / 2.0, 4.0 * s, with_alpha(RED, a_big));
            x += 14.0 * s;
            let bs = fh.min(26.0 * s);
            let label = format!("{} · {}", cv.app, mmss_u(cv.secs));
            let lw = (r.text_width(&label, 11.5 * s, true) + 4.0 * s).min((limit - x - bs - 8.0 * s).max(0.0));
            r.text(&label, Rect::new(x, fy, lw, fh), 11.5 * s, fg, Align::Left, true);
            x += lw + 6.0 * s;
            if x + bs <= limit {
                let br = Rect::new(x, fy + (fh - bs) / 2.0, bs, bs);
                let hot = f.hovered == Some(Action::MicMute);
                let bg = if cv.mic_muted { with_alpha(RED, a_big * 0.3) } else { with_alpha(t.track, a_big * if hot { 1.6 } else { 1.0 }) };
                r.round_rect(br, bs / 2.0, bg);
                r.icon(if cv.mic_muted { G_MIC_OFF } else { G_MIC }, br, bs * 0.5, if cv.mic_muted { with_alpha(RED, a_big) } else { fg });
                if a_big > 0.9 {
                    hits.push((br, Action::MicMute));
                }
                x += bs + 6.0 * s;
            }
            if cv.cam && x + 16.0 * s <= limit {
                r.icon(G_CAM, Rect::new(x, fy, 16.0 * s, fh), 11.0 * s, with_alpha(GREEN, a_big));
                x += 20.0 * s;
            }
        } else if cfg.modules.system {
            let mut meters = vec![("CPU", f.stats.cpu), ("RAM", f.stats.ram)];
            if let Some(g) = f.stats.gpu {
                meters.push(("GPU", g));
            }
            // com barra se couber; senão só "CPU 23%"; senão um em cima do outro
            let limite = limit - bat.as_ref().map_or(0.0, |b| b.2 + 5.0 * s);
            let n = meters.len() as f32;
            let full = n * (104.0 + 10.0) * s <= limite - x;
            if full || n * (66.0 + 10.0) * s <= limite - x {
                for (label, val) in meters {
                    x = if full { meter(r, t, accent, a_big, x, fy, fh, label, val) } else { meter_compact(r, t, a_big, x, fy, fh, label, val) };
                    x += 10.0 * s;
                }
            } else {
                let lw = 47.0 * s;
                for par in meters.chunks(2) {
                    if x + lw > limite {
                        break;
                    }
                    let lh = 14.0 * s;
                    let y0 = fy + (fh - lh * par.len() as f32) / 2.0;
                    for (i, (label, val)) in par.iter().enumerate() {
                        let y = y0 + i as f32 * lh;
                        r.text(label, Rect::new(x, y, 26.0 * s, lh), 10.0 * s, dim, Align::Left, true);
                        r.text(&format!("{:.0}%", val * 100.0), Rect::new(x + 25.0 * s, y, 28.0 * s, lh), 10.5 * s, if *val > CARGA_ALTA { with_alpha(RED, a_big) } else { fg }, Align::Left, false);
                    }
                    x += lw + 5.0 * s;
                }
            }
        }
        if let Some((b, txt, w)) = bat.filter(|b| x + b.2 <= limit) {
            let br = Rect::new(x - 5.0 * s, fy + (fh - 24.0 * s) / 2.0, w + 8.0 * s, 24.0 * s);
            let act = Action::Tab(Tab::Battery);
            // no Windows ainda não há histórico para mostrar
            let abre = cfg!(target_os = "linux");
            if abre && (f.tab == Tab::Battery || f.hovered == Some(act)) {
                r.round_rect(br, 9.0 * s, with_alpha(t.track, a_big * if f.tab == Tab::Battery { 1.6 } else { 1.0 }));
            }
            crate::bateria::icone(r, Rect::new(x, fy + (fh - 18.0 * s) / 2.0, 10.0 * s, 18.0 * s), b.percent as f32, b.charging, fg);
            r.text(&txt, Rect::new(x + 14.0 * s, fy, w, fh), 11.5 * s, fg, Align::Left, true);
            if abre && a_big > 0.9 {
                hits.push((br, act));
            }
            x += w + 12.0 * s;
        }
        if let (Some((down, up)), None) = (f.net, f.call) {
            let txt = format!("↓{} ↑{}", rate_short(down), rate_short(up));
            let w = r.text_width(&txt, 11.0 * s, false) + 4.0 * s;
            if x + w <= limit {
                r.text(&txt, Rect::new(x, fy, w, fh), 11.0 * s, dim, Align::Left, false);
                x += w + 10.0 * s;
            }
        }
        if tabs.len() > 1 {
            let phone_alert = f.phone.is_some_and(|p| p.devices.iter().any(|d| d.ringing.is_some() || d.pairing.is_some()));
            for (i, (tb, g)) in tabs.iter().enumerate() {
                let bx = tx0 + i as f32 * (tsz + gap);
                let br = Rect::new(bx, fy + (fh - tsz) / 2.0, tsz, tsz);
                let act = Action::Tab(*tb);
                if f.tab == *tb {
                    r.round_rect(br, tsz / 2.0, with_alpha(t.track, a_big * 1.6));
                } else if f.hovered == Some(act) {
                    r.round_rect(br, tsz / 2.0, with_alpha(t.track, a_big));
                }
                let col = if f.tab == *tb { fg } else { dim };
                r.icon(*g, br, tsz * 0.5, col);
                if *tb == Tab::Phone && phone_alert && f.tab != Tab::Phone {
                    bolinha_alerta(r, br, with_alpha(accent, a_big), s);
                }
                if *tb == Tab::Activity && f.tab != Tab::Activity {
                    bolinha_alerta(r, br, with_alpha(accent, a_big), s);
                }
                if *tb == Tab::Shelf && !f.shelf.is_empty() && f.tab != Tab::Shelf {
                    bolinha_alerta(r, br, with_alpha(accent, a_big), s);
                }
                if *tb == Tab::Notifs && !f.sys.notifs.is_empty() {
                    bolinha_alerta(r, br, with_alpha(accent, a_big), s);
                }
                if ctx.live {
                    hits.push((br, act));
                }
            }
        }
        if cfg.modules.clock && !(f.tab == Tab::Media && media.is_none()) {
            let (hh, mm, ..) = f.clock;
            let w = 50.0 * s;
            let cx = limit - w;
            if cx > x {
                r.text(&format!("{hh:02}:{mm:02}"), Rect::new(cx, fy, w, fh), 12.0 * s, fg, Align::Right, true);
            }
        }
    }

    // confete: sai do centro da ilha, dentro da janela
    if let Some(t0) = f.confetti {
        for p in crate::confete::todas(t0) {
            let (cx, cy) = (isl.x + isl.w / 2.0 + p.x * s, isl.y + isl.h / 2.0 + p.y * s);
            let q = p.tam * s;
            r.round_rect(Rect::new(cx - q / 2.0, cy - q / 2.0, q, q), q * 0.2, [p.cor[0], p.cor[1], p.cor[2], p.alfa]);
        }
    }

    hits
}

struct Ctx<'a> {
    t: &'a Theme,
    accent: Color,
    a: f32,
    hovered: Option<Action>,
    /// Totalmente aberta: as áreas já podem receber cliques.
    live: bool,
}

fn draw_media(r: &mut Renderer, f: &Frame, c: &Ctx, media: Option<&NowPlaying>, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let Some(m) = media else {
        let (hh, mm, d, mo, wd) = f.clock;
        r.text(&format!("{hh:02}:{mm:02}"), Rect::new(body.x, body.y, body.w, body.h * 0.62), 40.0 * s, fg, Align::Center, true);
        let date = format!("{}, {} de {}", WEEKDAYS[wd as usize % 7], d, MONTHS[(mo as usize + 11) % 12]);
        r.text(&date, Rect::new(body.x, body.y + body.h * 0.62, body.w, body.h * 0.38), 13.0 * s, dim, Align::Center, false);
        return;
    };
    let side = body.h.min(96.0 * s);
    let art = Rect::new(body.x, body.y, side, side);
    if let Some(bytes) = &m.art {
        r.image(m.art_id, bytes, art, 14.0 * s, a);
    } else {
        r.round_rect(art, 14.0 * s, with_alpha(t.track, a));
        r.icon(G_MUSIC, art, 28.0 * s, fg);
    }
    let tx = art.x + side + 14.0 * s;
    let tw = body.x + body.w - tx;
    r.text(&m.title, Rect::new(tx, body.y, tw, 22.0 * s), 15.0 * s, fg, Align::Left, true);
    r.text(&m.artist, Rect::new(tx, body.y + 22.0 * s, tw, 18.0 * s), 12.5 * s, dim, Align::Left, false);

    // progresso: 1:23 ━━━━━━──── 3:45
    if f.cfg.modules.progress && m.duration > 0.0 {
        let py = body.y + 46.0 * s;
        let ph = 14.0 * s;
        let lw = 34.0 * s;
        let pos = m.position_now();
        r.text(&mmss(pos), Rect::new(tx, py, lw, ph), 10.5 * s, dim, Align::Left, false);
        r.text(&mmss(m.duration), Rect::new(tx + tw - lw, py, lw, ph), 10.5 * s, dim, Align::Right, false);
        let bar = Rect::new(tx + lw + 4.0 * s, py, tw - lw * 2.0 - 8.0 * s, ph);
        let hot = c.hovered == Some(Action::Seek);
        let bh = if hot { 6.0 } else { 4.0 } * s;
        let by = bar.y + (bar.h - bh) / 2.0;
        r.round_rect(Rect::new(bar.x, by, bar.w, bh), bh / 2.0, with_alpha(t.track, a));
        let frac = (pos / m.duration).clamp(0.0, 1.0) as f32;
        r.round_rect(Rect::new(bar.x, by, (bar.w * frac).max(bh), bh), bh / 2.0, with_alpha(c.accent, a));
        if hot {
            r.circle(bar.x + bar.w * frac, by + bh / 2.0, 6.0 * s, fg);
        }
        if c.live {
            hits.push((bar.inflate(3.0 * s), Action::Seek));
        }
    }

    let bsz = 34.0 * s;
    let by = body.y + side - bsz;
    let center = tx + tw / 2.0;
    let btns = [
        (Action::Prev, G_PREV, center - bsz * 1.6),
        (Action::TogglePlay, if m.playing { G_PAUSE } else { G_PLAY }, center),
        (Action::Next, G_NEXT, center + bsz * 1.6),
    ];
    for (act, glyph, cx) in btns {
        let br = Rect::new(cx - bsz / 2.0, by, bsz, bsz);
        if c.hovered == Some(act) {
            r.circle(cx, by + bsz / 2.0, bsz / 2.0, with_alpha(t.track, a));
        }
        let gs = if act == Action::TogglePlay { 20.0 } else { 15.0 } * s;
        r.icon(glyph, br, gs, fg);
        if c.live {
            hits.push((br, act));
        }
    }
    if let Some(sp) = f.spotify {
        // coração à esquerda dos botões
        if let Some(liked) = sp.liked {
            let hr = Rect::new(tx, by, bsz, bsz);
            if c.hovered == Some(Action::SpotLike) {
                r.circle(hr.x + bsz / 2.0, by + bsz / 2.0, bsz / 2.0, with_alpha(t.track, a));
            }
            let col = if liked { with_alpha([0.12, 0.84, 0.38, 1.0], a) } else { fg };
            r.icon(if liked { G_HEART_FILL } else { G_HEART }, hr, 15.0 * s, col);
            if c.live {
                hits.push((hr, Action::SpotLike));
            }
        }
        // à direita: a próxima da fila
        if let Some((title, artist)) = sp.next {
            let x0 = center + bsz * 1.6 + bsz / 2.0 + 10.0 * s;
            let w = (tx + tw - x0).max(0.0);
            if w > 40.0 * s {
                r.text("A seguir", Rect::new(x0, by + 1.0 * s, w, 14.0 * s), 9.5 * s, dim, Align::Left, false);
                let line = if artist.is_empty() { title.to_string() } else { format!("{title} · {artist}") };
                r.text(&line, Rect::new(x0, by + 14.0 * s, w, 18.0 * s), 11.0 * s, fg, Align::Left, true);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn tile(r: &mut Renderer, c: &Ctx, rect: Rect, glyph: char, on: bool, title: &str, sub: &str, act: Action, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let hot = c.hovered == Some(act);
    r.round_rect(rect, 16.0 * s, with_alpha(t.track, a * if hot { 1.8 } else { 1.0 }));
    let ic = 34.0 * s;
    let icx = rect.x + 12.0 * s + ic / 2.0;
    let icy = rect.y + 12.0 * s + ic / 2.0;
    r.circle(icx, icy, ic / 2.0, with_alpha(if on { c.accent } else { t.track }, a * if on { 1.0 } else { 2.0 }));
    let gcol = if on { [0.0, 0.0, 0.0, a] } else { with_alpha(t.fg, a) };
    r.icon(glyph, Rect::new(icx - ic / 2.0, icy - ic / 2.0, ic, ic), 14.0 * s, gcol);
    let tx = rect.x + 12.0 * s;
    let tw = rect.w - 24.0 * s;
    let ty = rect.y + rect.h - 44.0 * s;
    r.text(title, Rect::new(tx, ty, tw, 20.0 * s), 13.5 * s, with_alpha(t.fg, a), Align::Left, true);
    r.text(sub, Rect::new(tx, ty + 19.0 * s, tw, 17.0 * s), 11.5 * s, with_alpha(t.dim, a), Align::Left, false);
    if c.live {
        hits.push((rect, act));
    }
}

/// Bloco baixo: ícone pequeno, rótulo e valor (timer, cronômetro).
#[allow(clippy::too_many_arguments)]
fn mini_tile(r: &mut Renderer, c: &Ctx, rect: Rect, glyph: char, on: bool, label: &str, value: &str, act: Action, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let hot = c.hovered == Some(act);
    r.round_rect(rect, 12.0 * s, with_alpha(t.track, a * if hot { 1.8 } else { 1.0 }));
    let ic = 24.0 * s;
    let icx = rect.x + 8.0 * s + ic / 2.0;
    let icy = rect.y + rect.h / 2.0;
    r.circle(icx, icy, ic / 2.0, with_alpha(if on { c.accent } else { t.track }, a * if on { 1.0 } else { 2.0 }));
    r.icon(glyph, Rect::new(icx - ic / 2.0, icy - ic / 2.0, ic, ic), 11.0 * s, if on { [0.0, 0.0, 0.0, a] } else { with_alpha(t.fg, a) });
    let tx = icx + ic / 2.0 + 7.0 * s;
    let tw = (rect.x + rect.w - 6.0 * s - tx).max(0.0);
    r.text(label, Rect::new(tx, icy - 15.0 * s, tw, 14.0 * s), 10.0 * s, with_alpha(t.dim, a), Align::Left, false);
    r.text(value, Rect::new(tx, icy - 2.0 * s, tw, 17.0 * s), 12.5 * s, with_alpha(t.fg, a), Align::Left, true);
    if c.live {
        hits.push((rect, act));
    }
}

/// Faixa de botões do Home Assistant (embaixo da aba Controles).
fn draw_home(r: &mut Renderer, f: &Frame, c: &Ctx, area: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let gap = 8.0 * s;
    let n = f.home.len().min(8);
    let w = ((area.w - gap * (n as f32 - 1.0)) / n as f32).min(170.0 * s);
    for (i, e) in f.home.iter().take(n).enumerate() {
        let br = Rect::new(area.x + i as f32 * (w + gap), area.y, w, area.h);
        let act = Action::HomeToggle(i as u8);
        let hot = c.hovered == Some(act);
        let on = e.on == Some(true);
        let fill = if on { c.accent } else { t.track };
        r.round_rect(br, br.h / 2.0, with_alpha(fill, a * if on { if hot { 0.85 } else { 1.0 } } else if hot { 3.0 } else { 2.2 }));
        let ink = if on { [0.0, 0.0, 0.0, a] } else if e.on.is_none() { with_alpha(t.dim, a) } else { with_alpha(t.fg, a) };
        let glyph = match e.domain() {
            "light" => G_BULB,
            "switch" | "input_boolean" | "fan" => G_POWER,
            _ => G_HOME,
        };
        r.icon(glyph, Rect::new(br.x + 8.0 * s, br.y, 18.0 * s, br.h), 11.5 * s, ink);
        r.text(&e.name, Rect::new(br.x + 28.0 * s, br.y, br.w - 36.0 * s, br.h), 11.0 * s, ink, Align::Left, on);
        if c.live {
            hits.push((br, act));
        }
    }
}

fn draw_controls(r: &mut Renderer, f: &Frame, c: &Ctx, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let gap = 10.0 * s;
    // Home Assistant: faixa de botões embaixo, o resto fica com os blocos e o mixer
    let body = if f.home.is_empty() {
        body
    } else {
        let ch = 28.0 * s;
        draw_home(r, f, c, Rect::new(body.x, body.y + body.h - ch, body.w, ch), hits);
        Rect::new(body.x, body.y, body.w, body.h - ch - gap)
    };
    let mut tiles: Vec<Box<dyn Fn(&mut Renderer, Rect, &mut Vec<(Rect, Action)>)>> = Vec::new();
    // peso de largura de cada bloco (o do Bluetooth cresce com a lista de baterias)
    let mut weights: Vec<f32> = Vec::new();
    let st = f.sys;

    if f.cfg.modules.bluetooth {
        let on = st.bt == Some(true);
        let same = |b: &crate::battery::Dev, n: &str| b.name.eq_ignore_ascii_case(n) || n.contains(&b.name) || b.name.contains(n);
        // cada aparelho com bateria ganha uma linha no meio do bloco (Bluetooth,
        // controle Xbox, HS80 pelo receptor); embaixo do título só o resto
        let mut bats: Vec<(String, u8)> = f.batteries.iter().map(|b| (b.name.clone(), b.pct)).collect();
        bats.sort_by_key(|(n, _)| f.batteries.iter().find(|b| &b.name == n).map(|b| b.kind != crate::battery::Kind::Headset));
        let plain: Vec<String> = st.bt_devices.iter().filter(|(_, n)| !f.batteries.iter().any(|b| same(b, n))).map(|(_, n)| n.clone()).collect();
        let sub = match st.bt {
            None => "Sem Bluetooth".to_string(),
            Some(false) => "Desligado".to_string(),
            Some(true) if plain.is_empty() => if st.bt_devices.is_empty() { "Ligado".to_string() } else { "Conectado".to_string() },
            Some(true) => plain.join(", "),
        };
        tiles.push(Box::new(move |r, rect, hits| {
            tile(r, c, rect, G_BT, on, "Bluetooth", &sub, Action::ToggleBt, hits);
            let s = r.scale;
            // ao lado do ícone, de cima para baixo até o título
            let top = rect.y + 12.0 * s;
            let bottom = rect.y + rect.h - 46.0 * s;
            let line = 17.0 * s;
            let fit = (((bottom - top) / line).floor().max(0.0)) as usize;
            let tx = rect.x + (12.0 + 34.0 + 8.0) * s;
            let tw = rect.x + rect.w - 8.0 * s - tx;
            for (i, (name, pct)) in bats.iter().take(fit).enumerate() {
                let y = top + i as f32 * line;
                let low = *pct <= 15;
                let pw = r.text_width(&format!("{pct}%"), 10.5 * s, true) + 4.0 * s;
                r.text(&format!("{pct}%"), Rect::new(tx, y, pw, line), 10.5 * s, if low { with_alpha(VERMELHO_ALERTA, c.a) } else { with_alpha(c.t.fg, c.a) }, Align::Left, true);
                r.text(name, Rect::new(tx + pw, y, (tw - pw).max(0.0), line), 10.5 * s, with_alpha(c.t.dim, c.a), Align::Left, false);
            }
        }));
        weights.push(if f.batteries.is_empty() { 1.0 } else { 1.7 });
    }
    if f.cfg.modules.network {
        let n = &st.net;
        let net_sub: String = if !n.connected {
            "Desconectado".into()
        } else if n.internet {
            match f.net {
                Some((d, u)) => format!("↓{} ↑{}", rate_short(d), rate_short(u)),
                None => "Conectado".into(),
            }
        } else {
            "Sem internet".into()
        };
        match st.wifi {
            Some(wifi_on) => {
                let title = if n.wlan && wifi_on { n.name.clone() } else { "Wi-Fi".to_string() };
                let sub = if !wifi_on { "Desligado".to_string() } else if n.wlan { net_sub.clone() } else { "Ligado".to_string() };
                tiles.push(Box::new(move |r, rect, hits| tile(r, c, rect, G_WIFI, wifi_on, &title, &sub, Action::ToggleWifi, hits)));
            }
            None => {
                let title = if n.name.is_empty() { "Rede".to_string() } else { n.name.clone() };
                let on = n.connected;
                let glyph = if n.wlan { G_WIFI } else { G_ETH };
                tiles.push(Box::new(move |r, rect, hits| tile(r, c, rect, glyph, on, &title, &net_sub, Action::OpenNet, hits)));
            }
        }
    }
    let gpu = f.temps.filter(|_| f.cfg.temps);
    if f.cfg.modules.focus {
        let fo = f.focus;
        let sub = if fo.running {
            format!("{} restando", mmss_u(fo.left))
        } else if fo.active {
            format!("Pausado · {}", mmss_u(fo.left))
        } else if fo.done > 0 {
            format!("{} min · {} feitos", f.cfg.focus_minutes, fo.done)
        } else {
            format!("{} min", f.cfg.focus_minutes)
        };
        let name = if fo.brk { "Pausa" } else { "Foco" };
        match gpu {
            // com a GPU: Foco e GPU empilhados, como Timer e Cronômetro
            Some(tp) => {
                let fv = if fo.active { mmss_u(fo.left) } else { format!("{} min", f.cfg.focus_minutes) };
                let mut gv: Vec<String> = Vec::new();
                if let Some(c) = tp.gpu_c {
                    gv.push(format!("{c}°"));
                }
                if let Some(u) = tp.gpu_util {
                    gv.push(format!("{:.0}%", u * 100.0));
                }
                let gv = if gv.is_empty() { "—".to_string() } else { gv.join(" ") };
                let hot = tp.gpu_c.is_some_and(|c| c >= GPU_QUENTE_C);
                tiles.push(Box::new(move |r, rect, hits| {
                    let gap = 6.0 * r.scale;
                    let h = (rect.h - gap) / 2.0;
                    mini_tile(r, c, Rect::new(rect.x, rect.y, rect.w, h), G_TIMER, fo.running, name, &fv, Action::ToggleFocus, hits);
                    mini_tile(r, c, Rect::new(rect.x, rect.y + h + gap, rect.w, h), G_GPU, hot, "GPU", &gv, Action::OpenTaskMgr, hits);
                }));
            }
            None => tiles.push(Box::new(move |r, rect, hits| tile(r, c, rect, G_TIMER, fo.running, name, &sub, Action::ToggleFocus, hits))),
        }
    }
    if let Some(tp) = gpu.filter(|_| !f.cfg.modules.focus) {
        let title = match tp.gpu_c {
            Some(c) => format!("GPU {c}°"),
            None => "GPU".to_string(),
        };
        let mut bits = Vec::new();
        if let Some(u) = tp.gpu_util {
            bits.push(format!("{:.0}%", u * 100.0));
        }
        if let Some((used, _)) = tp.vram {
            bits.push(format!("{} GB", format!("{:.1}", used as f64 / 1_073_741_824.0).replace('.', ",")));
        }
        let sub = if bits.is_empty() { "Placa de vídeo".to_string() } else { bits.join(" · ") };
        let hot = tp.gpu_c.is_some_and(|c| c >= GPU_QUENTE_C);
        tiles.push(Box::new(move |r, rect, hits| tile(r, c, rect, G_GPU, hot, &title, &sub, Action::OpenTaskMgr, hits)));
    }
    {
        let q = f.quick;
        let tm_on = q.timer.is_some_and(|(run, _)| run);
        let tm = match q.timer {
            Some((_, left)) => mmss_u(left),
            None => format!("{} min", q.timer_min),
        };
        let sw_on = q.sw.is_some_and(|(run, _)| run);
        let sw = mmss_u(q.sw.map(|(_, v)| v).unwrap_or(0));
        tiles.push(Box::new(move |r, rect, hits| {
            let gap = 6.0 * r.scale;
            let h = (rect.h - gap) / 2.0;
            mini_tile(r, c, Rect::new(rect.x, rect.y, rect.w, h), G_HOURGLASS, tm_on, "Timer", &tm, Action::QuickTimer, hits);
            mini_tile(r, c, Rect::new(rect.x, rect.y + h + gap, rect.w, h), G_STOPWATCH, sw_on, "Cronômetro", &sw, Action::Stopwatch, hits);
        }));
    }
    if tiles.is_empty() {
        return;
    }
    weights.resize(tiles.len(), 1.0);
    let n = tiles.len() as f32;
    let unit = (body.w - gap * (n - 1.0)) / weights.iter().sum::<f32>();
    // com o mixer embaixo, os blocos ficam na altura de sempre e o resto é dele
    let mix_rows = f.mixer.len().min(((body.h - 100.0 * s - gap) / (MIXER_ROW_H * s)).floor().max(0.0) as usize);
    let tiles_h = if mix_rows > 0 { (body.h - gap - mix_rows as f32 * MIXER_ROW_H * s).max(100.0 * s) } else { body.h };
    let mut x = body.x;
    for (draw, wt) in tiles.iter().zip(&weights) {
        let w = unit * wt;
        draw(r, Rect::new(x, body.y, w, tiles_h), hits);
        x += w + gap;
    }
    if mix_rows > 0 {
        let area = Rect::new(body.x, body.y + tiles_h + gap, body.w, body.h - tiles_h - gap);
        draw_mixer(r, f, c, area, mix_rows, hits);
    }
}

pub const MIXER_ROW_H: f32 = 26.0;

/// Linhas do mixer: nome, barra (clique muda o volume), porcentagem e mudo.
fn draw_mixer(r: &mut Renderer, f: &Frame, c: &Ctx, area: Rect, rows: usize, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let rh = MIXER_ROW_H * s;
    for (i, m) in f.mixer.iter().take(rows).enumerate() {
        let y = area.y + i as f32 * rh;
        let row = Rect::new(area.x, y, area.w, rh);
        let name_w = 110.0 * s;
        r.text(&m.name, Rect::new(row.x + 4.0 * s, y, name_w - 8.0 * s, rh), 11.5 * s, with_alpha(if i == 0 { t.fg } else { t.dim }, a), Align::Left, i == 0);
        let mute = Action::MixerMute(i as u8);
        let mr = Rect::new(row.x + row.w - 24.0 * s, y + (rh - 22.0 * s) / 2.0, 22.0 * s, 22.0 * s);
        if c.hovered == Some(mute) {
            r.round_rect(mr, 11.0 * s, with_alpha(t.track, a * 1.6));
        }
        r.icon(if m.muted { G_MUTE } else { G_VOLUME }, mr, 10.5 * s, with_alpha(if m.muted { t.dim } else { t.fg }, a));
        let pct_w = 36.0 * s;
        r.text(&format!("{:.0}%", m.volume * 100.0), Rect::new(mr.x - 4.0 * s - pct_w, y, pct_w, rh), 11.0 * s, with_alpha(t.dim, a), Align::Right, false);
        let bx = row.x + name_w;
        let bw = (mr.x - 8.0 * s - pct_w - 8.0 * s - bx).max(0.0);
        let bh = 5.0 * s;
        let set = Action::MixerSet(i as u8);
        let hot = c.hovered == Some(set);
        let track = Rect::new(bx, y + (rh - bh) / 2.0, bw, bh);
        r.round_rect(track, bh / 2.0, with_alpha(t.track, a * if hot { 1.8 } else { 1.2 }));
        let v = if m.muted { 0.0 } else { m.volume.clamp(0.0, 1.0) };
        if v > 0.0 {
            r.round_rect(Rect::new(bx, track.y, (bw * v).max(bh), bh), bh / 2.0, with_alpha(if m.muted { t.dim } else { c.accent }, a));
        }
        if hot {
            r.circle(bx + bw * v, track.y + bh / 2.0, 5.5 * s, with_alpha(t.fg, a));
        }
        if c.live {
            // área de clique da barra mais alta que a barra (fácil de acertar)
            hits.push((Rect::new(bx - 4.0 * s, y, bw + 8.0 * s, rh), set));
            hits.push((mr, mute));
        }
    }
}

/// Aba Notas: campo de nova nota no topo e a lista (feitas no fim, riscadas).
fn draw_notes(r: &mut Renderer, f: &Frame, c: &Ctx, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let Some(nv) = f.notes else { return };
    let push = |rect: Rect, act: Action, hits: &mut Vec<(Rect, Action)>| {
        if c.live {
            hits.push((rect, act));
        }
    };
    let rh = 28.0 * s;
    // campo de nova nota
    let field = Rect::new(body.x, body.y, body.w, rh);
    let editing = nv.input.is_some();
    let hot = c.hovered == Some(Action::NoteNew);
    r.round_rect(field, 10.0 * s, with_alpha(t.track, a * if editing { 2.2 } else if hot { 1.6 } else { 1.0 }));
    r.icon(G_ADD, Rect::new(field.x + 6.0 * s, field.y, 20.0 * s, rh), 10.0 * s, with_alpha(if editing { c.accent } else { t.dim }, a));
    let inner = Rect::new(field.x + 30.0 * s, field.y, field.w - 40.0 * s, rh);
    match nv.input {
        Some((text, caret)) => {
            let before: String = text.chars().take(caret).collect();
            let bw = r.text_width(&before, 12.0 * s, false);
            let shift = (bw - inner.w + 4.0 * s).max(0.0);
            r.push_clip(inner);
            if text.is_empty() {
                r.text("Escreva e aperte Enter…", inner, 12.0 * s, dim, Align::Left, false);
            } else {
                r.text_raw(text, inner.x - shift, inner.y, inner.h, 12.0 * s, fg, false);
            }
            r.round_rect(Rect::new(inner.x - shift + bw, inner.y + 7.0 * s, 1.5 * s, inner.h - 14.0 * s), 0.0, with_alpha(c.accent, a));
            r.pop_clip();
        }
        None => r.text("Nova nota", inner, 12.0 * s, dim, Align::Left, false),
    }
    push(field, Action::NoteNew, hits);

    let top = field.y + rh + 6.0 * s;
    let room = body.y + body.h - top;
    if nv.items.is_empty() {
        r.text("Nada por aqui. Anote algo rápido; o sino lembra você depois.", Rect::new(body.x, top + 8.0 * s, body.w, 18.0 * s), 11.5 * s, dim, Align::Center, false);
        return;
    }
    let fit = ((room / rh).floor() as usize).max(1);
    let n = nv.items.len();
    let show = if n > fit { fit - 1 } else { n };
    for (i, note) in nv.items.iter().take(show).enumerate() {
        let row = Rect::new(body.x, top + i as f32 * rh, body.w, rh - 2.0 * s);
        let (tog, rem, del) = (Action::NoteToggle(i as u8), Action::NoteRemind(i as u8), Action::NoteRemove(i as u8));
        if [tog, rem, del].iter().any(|x| c.hovered == Some(*x)) {
            r.round_rect(row, 9.0 * s, with_alpha(t.track, a));
        }
        // bolinha de feito
        let cb = Rect::new(row.x + 6.0 * s, row.y + (row.h - 16.0 * s) / 2.0, 16.0 * s, 16.0 * s);
        if note.done {
            r.circle(cb.x + 8.0 * s, cb.y + 8.0 * s, 8.0 * s, with_alpha(c.accent, a));
            r.icon(G_CHECK, cb, 8.5 * s, [0.0, 0.0, 0.0, a]);
        } else {
            r.circle(cb.x + 8.0 * s, cb.y + 8.0 * s, 8.0 * s, with_alpha(t.dim, a * 0.9));
            r.circle(cb.x + 8.0 * s, cb.y + 8.0 * s, 6.5 * s, with_alpha(t.bg, a));
        }
        push(Rect::new(row.x, row.y, 28.0 * s, row.h), tog, hits);
        // apagar e lembrete à direita
        let xr = Rect::new(row.x + row.w - 22.0 * s, row.y + (row.h - 20.0 * s) / 2.0, 20.0 * s, 20.0 * s);
        r.icon(G_CLOSE, xr, 8.0 * s, if c.hovered == Some(del) { fg } else { dim });
        push(xr, del, hits);
        let mut right = xr.x - 4.0 * s;
        if !note.done {
            let label = note.remind_at.map(|at| crate::notes::reminder_label(at, nv.now, local_hm));
            let lw = label.as_ref().map(|l| r.text_width(l, 10.5 * s, true) + 6.0 * s).unwrap_or(0.0);
            let br = Rect::new(right - 22.0 * s - lw, row.y + (row.h - 20.0 * s) / 2.0, 22.0 * s + lw, 20.0 * s);
            let on = note.remind_at.is_some();
            if on || c.hovered == Some(rem) {
                r.round_rect(br, 10.0 * s, with_alpha(if on { c.accent } else { t.track }, a * if on { 0.22 } else { 1.6 }));
            }
            let col = if on { with_alpha(c.accent, a) } else if c.hovered == Some(rem) { fg } else { dim };
            r.icon(G_BELL, Rect::new(br.x + 1.0 * s, br.y, 20.0 * s, br.h), 9.5 * s, col);
            if let Some(l) = &label {
                r.text(l, Rect::new(br.x + 20.0 * s, br.y, lw, br.h), 10.5 * s, col, Align::Left, true);
            }
            push(br, rem, hits);
            right = br.x - 6.0 * s;
        }
        let tx = cb.x + cb.w + 9.0 * s;
        let tr = Rect::new(tx, row.y, (right - tx).max(0.0), row.h);
        r.text(&note.text, tr, 12.0 * s, if note.done { dim } else { fg }, Align::Left, false);
        if note.done {
            let w = r.text_width(&note.text, 12.0 * s, false).min(tr.w);
            r.round_rect(Rect::new(tx, row.y + row.h / 2.0, w, 1.0 * s), 0.0, dim);
        }
    }
    if show < n {
        let y = top + show as f32 * rh;
        r.text(&format!("+{} notas", n - show), Rect::new(body.x + 8.0 * s, y, body.w * 0.5, rh), 11.0 * s, dim, Align::Left, false);
    }
    if nv.items.iter().any(|n| n.done) {
        let lbl = "Limpar feitas";
        let bw = r.text_width(lbl, 11.0 * s, true) + 16.0 * s;
        let y = top + (show.min(fit - 1)) as f32 * rh;
        let br = Rect::new(body.x + body.w - bw, y + (rh - 22.0 * s) / 2.0, bw, 22.0 * s);
        if show < n || show < fit {
            let hot = c.hovered == Some(Action::NoteClearDone);
            if hot {
                r.round_rect(br, 11.0 * s, with_alpha(t.track, a * 1.6));
            }
            r.text(lbl, br, 11.0 * s, if hot { fg } else { dim }, Align::Center, true);
            push(br, Action::NoteClearDone, hits);
        }
    }
}

/// Hora e minuto locais de um instante Unix.
fn local_hm(at: i64) -> (u16, u16) {
    let now = crate::notes::now_unix();
    let t = crate::platform::local_time();
    let mins = (t.wHour as i64 * 60 + t.wMinute as i64 + (at - now).div_euclid(60)).rem_euclid(24 * 60);
    ((mins / 60) as u16, (mins % 60) as u16)
}

fn draw_transfer_pill(r: &mut Renderer, t: &Theme, isl: Rect, s: f32, a: f32, tv: &TransferView, accent: Color) {
    let h = isl.h;
    let pad = (h - 22.0 * s) / 2.0;
    let ic = 22.0 * s;
    let icr = Rect::new(isl.x + pad, isl.y + pad, ic, ic);
    r.circle(icr.x + ic / 2.0, icr.y + ic / 2.0, ic / 2.0, with_alpha(accent, a));
    r.icon(tv.glyph, icr, 11.0 * s, with_alpha([0.0, 0.0, 0.0, 1.0], a));
    let detail = if tv.others > 0 { format!("{}  +{}", tv.detail, tv.others) } else { tv.detail.to_string() };
    let dw = r.text_width(&detail, 11.5 * s, true) + 4.0 * s;
    let dr = Rect::new(isl.x + isl.w - pad - 4.0 * s - dw, isl.y, dw, h);
    r.text(&detail, dr, 11.5 * s, with_alpha(t.dim, a), Align::Right, true);
    let label = tv.name;
    let tx = icr.x + ic + 8.0 * s;
    r.text(label, Rect::new(tx, isl.y, (dr.x - 8.0 * s - tx).max(0.0), h), COLLAPSED_TITLE_SIZE * s, with_alpha(t.fg, a), Align::Left, true);
}

/// Captura rápida: só no Windows (usa o recorte do sistema).
fn cfg_capture(f: &Frame) -> bool {
    cfg!(windows) && f.cfg.quick_capture
}

fn draw_shelf(r: &mut Renderer, f: &Frame, c: &Ctx, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let head_h = 20.0 * s;
    let n = f.shelf.len();
    let label = match n {
        0 => "Prateleira".to_string(),
        1 => "Prateleira · 1 item".to_string(),
        n => format!("Prateleira · {n} itens"),
    };
    r.text(&label, Rect::new(body.x, body.y, body.w * 0.5, head_h), 12.0 * s, fg, Align::Left, true);
    let capw = if cfg_capture(f) { 82.0 * s } else { 0.0 };
    if capw > 0.0 {
        let kr = Rect::new(body.x + body.w - capw, body.y, capw, head_h);
        let hot = c.hovered == Some(Action::Capture);
        r.round_rect(kr, head_h / 2.0, with_alpha(t.track, a * if hot { 1.6 } else { 1.0 }));
        r.icon(G_CAPTURE, Rect::new(kr.x + 8.0 * s, kr.y, 14.0 * s, head_h), 10.5 * s, fg);
        r.text("Capturar", Rect::new(kr.x + 24.0 * s, kr.y, capw - 28.0 * s, head_h), 11.0 * s, fg, Align::Left, true);
        if c.live {
            hits.push((kr, Action::Capture));
        }
    }
    let right = body.x + body.w - if capw > 0.0 { capw + 6.0 * s } else { 0.0 };
    if n > 0 {
        let cw = 56.0 * s;
        let cr = Rect::new(right - cw, body.y, cw, head_h);
        let hot = c.hovered == Some(Action::ShelfClear);
        if hot {
            r.round_rect(cr, head_h / 2.0, with_alpha(t.track, a));
        }
        r.text("Limpar", cr, 11.5 * s, if hot { fg } else { dim }, Align::Center, true);
        if c.live {
            hits.push((cr, Action::ShelfClear));
        }
        if n > 1 {
            // alça: arrasta todos de uma vez
            let aw = 92.0 * s;
            let ar = Rect::new(cr.x - 6.0 * s - aw, body.y, aw, head_h);
            let hot = c.hovered == Some(Action::ShelfAll);
            r.round_rect(ar, head_h / 2.0, with_alpha(t.track, a * if hot { 1.6 } else { 1.0 }));
            r.text("Arrastar tudo", ar, 11.0 * s, fg, Align::Center, true);
            if c.live {
                hits.push((ar, Action::ShelfAll));
            }
        }
    }
    let area = Rect::new(body.x, body.y + head_h + 6.0 * s, body.w, body.h - head_h - 6.0 * s);
    if f.shelf_hover {
        r.round_rect(area, 12.0 * s, with_alpha(c.accent, a * 0.16));
        r.text("Solte para guardar aqui", area, 13.0 * s, fg, Align::Center, true);
        return;
    }
    if n == 0 {
        let hint = if cfg_capture(f) { "Arraste arquivos até a ilha ou capture um pedaço da tela" } else { "Arraste arquivos até a ilha para guardar aqui" };
        r.text(hint, Rect::new(area.x, area.y + area.h * 0.3, area.w, 20.0 * s), 12.5 * s, fg, Align::Center, false);
        r.text("Depois arraste daqui para qualquer pasta, e-mail ou conversa", Rect::new(area.x, area.y + area.h * 0.3 + 20.0 * s, area.w, 18.0 * s), 11.0 * s, dim, Align::Center, false);
        return;
    }
    let cw = 80.0 * s;
    let ch = 70.0 * s;
    let cols = ((area.w / cw).floor() as usize).max(1);
    let rows = ((area.h / ch).floor() as usize).max(1);
    let gap = (area.w - cols as f32 * cw) / cols as f32;
    let fits = cols * rows;
    let shown = if n > fits { fits - 1 } else { n };
    for (i, it) in f.shelf.iter().take(shown).enumerate() {
        let (col, row) = (i % cols, i / cols);
        let cell = Rect::new(area.x + col as f32 * (cw + gap) + gap / 2.0, area.y + row as f32 * ch, cw, ch - 4.0 * s);
        let open = Action::ShelfOpen(i as u16);
        let remove = Action::ShelfRemove(i as u16);
        let hot = c.hovered == Some(open) || c.hovered == Some(remove);
        if hot {
            r.round_rect(cell, 10.0 * s, with_alpha(t.track, a));
        }
        let isz = 32.0 * s;
        r.draw_image(&it.key, Rect::new(cell.x + (cw - isz) / 2.0, cell.y + 6.0 * s, isz, isz), a);
        r.text(&it.name, Rect::new(cell.x + 4.0 * s, cell.y + 42.0 * s, cw - 8.0 * s, 18.0 * s), 10.5 * s, fg, Align::Center, false);
        let xr = Rect::new(cell.x + cw - 20.0 * s, cell.y + 2.0 * s, 18.0 * s, 18.0 * s);
        if hot {
            r.circle(xr.x + xr.w / 2.0, xr.y + xr.h / 2.0, 8.0 * s, with_alpha(if c.hovered == Some(remove) { t.fg } else { t.dim }, a));
            r.icon(G_CLOSE, xr, 7.0 * s, with_alpha(t.bg, a));
        }
        if c.live {
            hits.push((xr, remove)); // antes do item: o X ganha
            hits.push((cell, open));
        }
    }
    if shown < n {
        let i = shown;
        let (col, row) = (i % cols, i / cols);
        let cell = Rect::new(area.x + col as f32 * (cw + gap) + gap / 2.0, area.y + row as f32 * ch, cw, ch - 4.0 * s);
        r.text(&format!("+{}", n - shown), cell, 14.0 * s, dim, Align::Center, true);
    }
}

fn draw_ssh(r: &mut Renderer, f: &Frame, c: &Ctx, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let head_h = 20.0 * s;
    let n = f.ssh.len();
    let label = match n {
        0 => "SSH".to_string(),
        1 => "SSH · 1 conexão".to_string(),
        n => format!("SSH · {n} conexões"),
    };
    r.text(&label, Rect::new(body.x, body.y, body.w * 0.5, head_h), 12.0 * s, fg, Align::Left, true);
    let gw = 84.0 * s;
    let gr = Rect::new(body.x + body.w - gw, body.y, gw, head_h);
    let hot = c.hovered == Some(Action::SshManage);
    r.round_rect(gr, head_h / 2.0, with_alpha(t.track, a * if hot { 1.6 } else { 1.0 }));
    r.text("Gerenciar", gr, 11.0 * s, fg, Align::Center, true);
    if c.live {
        hits.push((gr, Action::SshManage));
    }
    let top = body.y + head_h + 6.0 * s;
    let room = body.y + body.h - top;
    if n == 0 {
        r.text("Nenhuma conexão salva", Rect::new(body.x, top + room * 0.25, body.w, 20.0 * s), 12.5 * s, fg, Align::Center, false);
        r.text("Clique em Gerenciar para adicionar a primeira", Rect::new(body.x, top + room * 0.25 + 20.0 * s, body.w, 18.0 * s), 11.0 * s, dim, Align::Center, false);
        return;
    }
    let rh = 34.0 * s;
    let fit = ((room / rh).floor() as usize).max(1);
    let show = if n > fit { fit - 1 } else { n };
    for (i, it) in f.ssh.iter().take(show).enumerate() {
        let row = Rect::new(body.x, top + i as f32 * rh, body.w, rh - 3.0 * s);
        let act = Action::SshOpen(i as u16);
        let hot = c.hovered == Some(act);
        r.round_rect(row, 10.0 * s, with_alpha(t.track, a * if hot { 1.8 } else { 1.0 }));
        let ic = 22.0 * s;
        r.circle(row.x + 8.0 * s + ic / 2.0, row.y + row.h / 2.0, ic / 2.0, with_alpha(c.accent, a * if hot { 1.0 } else { 0.85 }));
        r.icon(G_SSH, Rect::new(row.x + 8.0 * s, row.y + (row.h - ic) / 2.0, ic, ic), 10.0 * s, [0.0, 0.0, 0.0, a]);
        let tx = row.x + 8.0 * s + ic + 10.0 * s;
        let right_w = 70.0 * s;
        let mid = (row.w - (tx - row.x) - right_w - 8.0 * s).max(40.0 * s);
        r.text(&it.nome, Rect::new(tx, row.y, mid * 0.5, row.h), 12.0 * s, fg, Align::Left, true);
        r.text(&it.detalhe, Rect::new(tx + mid * 0.5, row.y, mid * 0.5, row.h), 11.0 * s, dim, Align::Left, false);
        r.text(&it.quando, Rect::new(row.x + row.w - right_w - 8.0 * s, row.y, right_w, row.h), 10.5 * s, dim, Align::Right, false);
        if c.live {
            hits.push((row, act));
        }
    }
    if show < n {
        r.text(&format!("+{}", n - show), Rect::new(body.x, top + show as f32 * rh, body.w, rh - 3.0 * s), 12.0 * s, dim, Align::Center, true);
    }
}

fn draw_activity(r: &mut Renderer, f: &Frame, c: &Ctx, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let n = f.activities.len();
    if n == 0 {
        r.text("Nada rodando", Rect::new(body.x, body.y + body.h * 0.3, body.w, 20.0 * s), 13.0 * s, fg, Align::Center, true);
        r.text("ilhota --run -- comando  ·  POST 127.0.0.1:47821/activity", Rect::new(body.x, body.y + body.h * 0.3 + 22.0 * s, body.w, 18.0 * s), 11.0 * s, dim, Align::Center, false);
        return;
    }
    let rh = if n <= 2 { 58.0 * s } else { 44.0 * s };
    let rows = ((body.h / rh).floor() as usize).max(1);
    for (i, act) in f.activities.iter().take(rows).enumerate() {
        let row = Rect::new(body.x, body.y + i as f32 * rh, body.w, rh - 6.0 * s);
        let dismiss = Action::ActDismiss(i as u16);
        let hot_row = c.hovered.is_some_and(|h| h == dismiss || matches!(h, Action::ActButton(k, _) if k == i as u16));
        r.round_rect(row, 12.0 * s, with_alpha(t.track, a * if hot_row { 1.4 } else { 1.0 }));
        let ic = 28.0 * s;
        let icx = row.x + 10.0 * s + ic / 2.0;
        let icy = row.y + row.h / 2.0;
        r.circle(icx, icy, ic / 2.0, with_alpha(c.accent, a));
        r.icon(glyph_for(if act.icon.is_empty() { "activity" } else { &act.icon }), Rect::new(icx - ic / 2.0, icy - ic / 2.0, ic, ic), 12.0 * s, [0.0, 0.0, 0.0, a]);
        // direita: botões, tempo e X
        let mut rx = row.x + row.w - 8.0 * s;
        let xr = Rect::new(rx - 20.0 * s, icy - 10.0 * s, 20.0 * s, 20.0 * s);
        let xhot = c.hovered == Some(dismiss);
        if xhot {
            r.circle(xr.x + xr.w / 2.0, xr.y + xr.h / 2.0, 9.0 * s, with_alpha(t.fg, a * 0.2));
        }
        r.icon(G_CLOSE, xr, 8.0 * s, if xhot { fg } else { dim });
        if c.live {
            hits.push((xr, dismiss));
        }
        rx = xr.x - 6.0 * s;
        for (bi, b) in act.buttons.iter().enumerate().rev() {
            let bw = r.text_width(&b.label, 11.0 * s, true) + 20.0 * s;
            let br = Rect::new(rx - bw, icy - 12.0 * s, bw, 24.0 * s);
            let act_b = Action::ActButton(i as u16, bi as u8);
            let hot = c.hovered == Some(act_b);
            r.round_rect(br, 12.0 * s, with_alpha(if hot { c.accent } else { t.track }, a * if hot { 1.0 } else { 2.2 }));
            r.text(&b.label, br, 11.0 * s, if hot { [0.0, 0.0, 0.0, a] } else { fg }, Align::Center, true);
            if c.live {
                hits.push((br, act_b));
            }
            rx = br.x - 6.0 * s;
        }
        let secs = act.started.elapsed().as_secs() as u32;
        let right = match act.progress {
            Some(p) => format!("{:.0}%", p * 100.0),
            None => mmss_u(secs),
        };
        let tw_r = r.text_width(&right, 11.5 * s, true) + 4.0 * s;
        r.text(&right, Rect::new(rx - tw_r, row.y, tw_r, row.h), 11.5 * s, fg, Align::Right, true);
        rx -= tw_r + 10.0 * s;
        let tx = icx + ic / 2.0 + 10.0 * s;
        let tw = (rx - tx).max(0.0);
        let two = !act.detail.is_empty() || act.progress.is_some();
        let ty = if two { icy - 17.0 * s } else { icy - 9.0 * s };
        r.text(&act.title, Rect::new(tx, ty, tw, 18.0 * s), 12.5 * s, fg, Align::Left, true);
        if let Some(p) = act.progress {
            let by = icy + 4.0 * s;
            let bw = tw.min(220.0 * s);
            r.round_rect(Rect::new(tx, by, bw, 4.0 * s), 2.0 * s, with_alpha(t.track, a * 2.5));
            r.round_rect(Rect::new(tx, by, (bw * p).max(4.0 * s), 4.0 * s), 2.0 * s, with_alpha(c.accent, a));
            if !act.detail.is_empty() && tw > bw + 40.0 * s {
                r.text(&act.detail, Rect::new(tx + bw + 8.0 * s, icy - 3.0 * s, tw - bw - 8.0 * s, 16.0 * s), 10.5 * s, dim, Align::Left, false);
            }
        } else if !act.detail.is_empty() {
            r.text(&act.detail, Rect::new(tx, icy + 1.0 * s, tw, 16.0 * s), 11.0 * s, dim, Align::Left, false);
        }
    }
    if n > rows {
        r.text(&format!("+{} rodando", n - rows), Rect::new(body.x, body.y + body.h - 14.0 * s, body.w, 14.0 * s), 10.5 * s, dim, Align::Right, false);
    }
}

/// Chave da imagem do ícone de um resultado do lançador.
pub fn launcher_icon_key(target: &str) -> String {
    format!("lnch:{target}")
}

/// Desenho de um resultado sem ícone próprio.
pub fn launcher_glyph(kind: &crate::launcher::Kind) -> char {
    use crate::launcher::{Cmd, Kind};
    match kind {
        Kind::App => '\u{E737}',
        Kind::File => '\u{E7C3}',
        Kind::Folder => '\u{E8B7}',
        Kind::Answer => '\u{E8EF}',
        Kind::Clip => '\u{E77F}',
        Kind::Web => '\u{E774}',
        Kind::Site => '\u{E774}',
        Kind::Command(c) => match c {
            Cmd::Timer(_) => G_HOURGLASS,
            Cmd::Focus => G_TIMER,
            Cmd::Stopwatch => G_STOPWATCH,
            Cmd::PlayPause | Cmd::Next | Cmd::Prev => G_MUSIC,
            Cmd::Settings => G_SETTINGS,
            Cmd::Explorer => '\u{E8B7}',
            Cmd::Shelf => G_SHELF,
            Cmd::Lock => '\u{E72E}',
            #[cfg(target_os = "linux")]
            Cmd::Energia => G_POWER,
            Cmd::Capture => G_CAPTURE,
            Cmd::Profile(_) | Cmd::Tema(_) => G_CONTROLS,
            Cmd::Join => G_CAM,
            Cmd::Remind(..) => G_BELL,
            Cmd::Spotify(_) => G_MUSIC,
            Cmd::Ocr => '\u{E8E9}',
            Cmd::ColorPick => '\u{E790}',
            Cmd::AudioOut(_) => '\u{E7F5}',
            Cmd::LayoutSave(_) | Cmd::LayoutLoad(_) | Cmd::LayoutDelete(_) => '\u{E737}',
            Cmd::Ask(_) => G_STAR,
            Cmd::Tour => G_STAR,
            Cmd::Ssh(_) | Cmd::Conexoes => '\u{E968}',
            Cmd::Kill(..) => G_POWER,
            Cmd::Ext(..) | Cmd::Extensoes => G_STAR,
            Cmd::Discreto => G_EYE,
            Cmd::Papeis | Cmd::ProximoPapel | Cmd::PausarPapel => '\u{E91B}',
        },
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_launcher(r: &mut Renderer, t: &Theme, accent: Color, isl: Rect, a: f32, l: &crate::launcher::State, hovered: Option<Action>, live: bool) -> Vec<(Rect, Action)> {
    use crate::launcher::Kind;
    let s = r.scale;
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let acc = with_alpha(accent, a);
    let mut hits = Vec::new();
    let pad = 16.0 * s;
    // caixa de busca
    let sb = Rect::new(isl.x + pad, isl.y + pad, isl.w - pad * 2.0, 46.0 * s);
    r.round_rect(sb, 14.0 * s, with_alpha(t.track, a * 1.6));
    r.icon('\u{E721}', Rect::new(sb.x + 8.0 * s, sb.y, 30.0 * s, sb.h), 14.0 * s, dim);
    let inner = Rect::new(sb.x + 42.0 * s, sb.y, sb.w - 54.0 * s, sb.h);
    let size = 16.0 * s;
    if l.query.is_empty() {
        r.text("Programas, arquivos, contas, comandos…", inner, size, dim, Align::Left, false);
        r.round_rect(Rect::new(inner.x, inner.y + 13.0 * s, 1.5 * s, inner.h - 26.0 * s), 0.0, acc);
    } else {
        let before: String = l.query.chars().take(l.caret).collect();
        let tw = r.text_width(&before, size, false);
        let shift = (tw - inner.w + 4.0 * s).max(0.0);
        r.push_clip(inner);
        r.text_raw(&l.query, inner.x - shift, inner.y, inner.h, size, fg, false);
        r.round_rect(Rect::new(inner.x - shift + tw, inner.y + 13.0 * s, 1.5 * s, inner.h - 26.0 * s), 0.0, acc);
        r.pop_clip();
    }
    // resultados
    let top = sb.y + sb.h + 10.0 * s;
    let rh = 38.0 * s;
    if let Some(ans) = &l.answer {
        let head = Rect::new(sb.x + 4.0 * s, top, sb.w - 8.0 * s, 20.0 * s);
        r.icon(G_STAR, Rect::new(head.x, head.y, 16.0 * s, head.h), 12.0 * s, acc);
        r.text(&format!("Claude · {}", ans.question), Rect::new(head.x + 22.0 * s, head.y, head.w - 22.0 * s, head.h), 11.5 * s, dim, Align::Left, true);
        let body = Rect::new(head.x, top + 28.0 * s, head.w, isl.y + isl.h - 34.0 * s - (top + 28.0 * s));
        match &ans.text {
            None => r.text("Pensando…", Rect::new(body.x, body.y, body.w, 20.0 * s), 13.0 * s, fg, Align::Left, false),
            Some(txt) => {
                r.push_clip(body);
                r.text_wrap_left(txt, body, 13.0 * s, if ans.error { with_alpha([1.0, 0.55, 0.45, 1.0], a) } else { fg }, false);
                r.pop_clip();
            }
        }
        let hint = Rect::new(sb.x, isl.y + isl.h - 26.0 * s, sb.w, 18.0 * s);
        let msg = if ans.text.is_some() && !ans.error { "Enter copia a resposta · Esc volta · digite para perguntar outra" } else { "Esc volta" };
        r.text(msg, hint, 10.5 * s, dim, Align::Center, false);
        return hits;
    }
    if l.results.is_empty() {
        let msg = if l.query.is_empty() { "Digite para procurar. Também faz contas (2+2), conversões (10 km em mi) e comandos (timer 5)." } else { "Nada encontrado" };
        r.text(msg, Rect::new(sb.x, top + 30.0 * s, sb.w, 20.0 * s), 12.0 * s, dim, Align::Center, false);
    }
    for (i, it) in l.results.iter().enumerate() {
        let row = Rect::new(sb.x, top + i as f32 * rh, sb.w, rh - 4.0 * s);
        if row.y + row.h > isl.y + isl.h - 30.0 * s {
            break;
        }
        let act = Action::LaunchItem(i as u8);
        let sel = i == l.sel && l.painel.foco.is_none();
        if sel || hovered == Some(act) {
            r.round_rect(row, 10.0 * s, with_alpha(t.track, a * if sel { 1.8 } else { 1.0 }));
        }
        let ic = 24.0 * s;
        let ir = Rect::new(row.x + 8.0 * s, row.y + (row.h - ic) / 2.0, ic, ic);
        let key = launcher_icon_key(&it.target);
        if matches!(it.kind, Kind::App | Kind::File | Kind::Folder) && r.has_image(&key) {
            r.draw_image(&key, ir, a);
        } else {
            let g = launcher_glyph(&it.kind);
            r.circle(ir.x + ic / 2.0, ir.y + ic / 2.0, ic / 2.0, if sel { acc } else { with_alpha(t.track, a * 2.2) });
            r.icon(g, ir, 11.0 * s, if sel { [0.0, 0.0, 0.0, a] } else { fg });
        }
        let tx = ir.x + ic + 12.0 * s;
        let sub_w = if it.sub.is_empty() { 0.0 } else { (r.text_width(&it.sub, 11.0 * s, false) + 8.0 * s).min(row.w * 0.42) };
        let title_w = (row.x + row.w - 10.0 * s - sub_w - tx).max(0.0);
        let big = matches!(it.kind, Kind::Answer);
        r.text(&it.title, Rect::new(tx, row.y, title_w, row.h), if big { 15.0 * s } else { 13.0 * s }, fg, Align::Left, big || sel);
        if sub_w > 0.0 {
            r.text(&it.sub, Rect::new(row.x + row.w - 10.0 * s - sub_w, row.y, sub_w, row.h), 11.0 * s, dim, Align::Right, false);
        }
        if live {
            hits.push((row, act));
        }
    }
    let hint = Rect::new(sb.x, isl.y + isl.h - 26.0 * s, sb.w, 18.0 * s);
    r.text("Enter abre · Ctrl+C copia · Ctrl+Enter pasta · Shift+Enter caminho · Ctrl+P prateleira · Ctrl+D favorito", hint, 10.5 * s, dim, Align::Center, false);
    hits
}

fn draw_discord(r: &mut Renderer, f: &Frame, c: &Ctx, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    use crate::discord::Phase;
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let Some(d) = f.discord else { return };
    let blurple: Color = [0.35, 0.40, 0.95, 1.0];
    // botão em pílula centralizado
    let center_button = |r: &mut Renderer, cy: f32, label: &str, act: Action, hits: &mut Vec<(Rect, Action)>| {
        let bw = r.text_width(label, 11.5 * s, true) + 26.0 * s;
        let br = Rect::new(body.x + (body.w - bw) / 2.0, cy - 13.0 * s, bw, 26.0 * s);
        let hot = c.hovered == Some(act);
        r.round_rect(br, 13.0 * s, with_alpha(blurple, a * if hot { 1.0 } else { 0.85 }));
        r.text(label, br, 11.5 * s, [1.0, 1.0, 1.0, a], Align::Center, true);
        if c.live {
            hits.push((br, act));
        }
    };
    let line = |r: &mut Renderer, y: f32, text: &str, size: f32, col: Color, bold: bool| {
        r.text(text, Rect::new(body.x, y, body.w, size + 6.0 * s), size, col, Align::Center, bold);
    };
    let top = body.y + body.h * 0.12;
    let err = d.error.as_deref();
    match d.phase {
        Phase::Setup => {
            line(r, top - 6.0 * s, "Conecte o Discord", 13.5 * s, fg, true);
            line(r, top + 16.0 * s, "1. Crie um app no portal do Discord (Developers › New Application)", 11.0 * s, dim, false);
            line(r, top + 32.0 * s, &format!("2. Em OAuth2, adicione o redirect {}", crate::discord::REDIRECT), 11.0 * s, dim, false);
            line(r, top + 48.0 * s, "3. Cole o Client ID e o Client Secret em Configurações › Módulos", 11.0 * s, dim, false);
            center_button(r, top + 84.0 * s, "Abrir o portal", Action::DiscordPortal, hits);
            return;
        }
        Phase::NoDiscord => {
            line(r, top + 4.0 * s, "Abra o Discord no PC", 13.5 * s, fg, true);
            line(r, top + 26.0 * s, err.unwrap_or("A Ilhota conecta sozinha quando ele abrir."), 11.0 * s, dim, false);
            return;
        }
        Phase::NeedAuth | Phase::Authorizing => {
            let waiting = d.phase == Phase::Authorizing;
            line(r, top - 2.0 * s, if waiting { "Aprove no Discord" } else { "Falta autorizar a Ilhota" }, 13.5 * s, fg, true);
            let sub = if waiting { "Uma janelinha abriu no app do Discord: clique em Autorizar." } else { "O Discord vai pedir permissão para ler a call e mutar/ensurdecer." };
            line(r, top + 20.0 * s, err.unwrap_or(sub), 11.0 * s, if err.is_some() { with_alpha(RED, a) } else { dim }, false);
            if !waiting {
                center_button(r, top + 56.0 * s, "Conectar", Action::DiscordConnect, hits);
            }
            return;
        }
        Phase::Ready => {}
    }

    // cabeçalho: call + botões de mutar e ensurdecer
    let hh = 34.0 * s;
    let icy = body.y + hh / 2.0;
    let ic = 28.0 * s;
    let mut right = body.x + body.w;
    for (act, on, glyph_on, glyph_off, tip) in [(Action::DiscordDeaf, d.deaf, G_DEAF, G_HEADSET, if d.deaf { "Ensurdecido" } else { "Ensurdecer" }), (Action::DiscordMute, d.mute, G_MIC_OFF, G_MIC, if d.mute { "Mutado" } else { "Mutar" })] {
        let bw = r.text_width(tip, 11.0 * s, true) + 38.0 * s;
        let br = Rect::new(right - bw, icy - 13.0 * s, bw, 26.0 * s);
        let hot = c.hovered == Some(act);
        let fill = if on { RED } else if hot { c.accent } else { t.track };
        r.round_rect(br, 13.0 * s, with_alpha(fill, a * if on || hot { 1.0 } else { 2.2 }));
        let ink = if on || hot { [0.0, 0.0, 0.0, a] } else { fg };
        r.icon(if on { glyph_on } else { glyph_off }, Rect::new(br.x + 6.0 * s, br.y, 20.0 * s, br.h), 12.0 * s, ink);
        r.text(tip, Rect::new(br.x + 26.0 * s, br.y, br.w - 32.0 * s, br.h), 11.0 * s, ink, Align::Left, true);
        if c.live {
            hits.push((br, act));
        }
        right = br.x - 6.0 * s;
    }
    r.circle(body.x + ic / 2.0, icy, ic / 2.0, with_alpha(blurple, a));
    r.icon(G_HEADSET, Rect::new(body.x, icy - ic / 2.0, ic, ic), 13.0 * s, [1.0, 1.0, 1.0, a]);
    let tx = body.x + ic + 10.0 * s;
    let tw = (right - tx).max(0.0);
    if !d.in_call() {
        r.text(if d.user.is_empty() { "Discord" } else { &d.user }, Rect::new(tx, body.y, tw, 18.0 * s), 13.0 * s, fg, Align::Left, true);
        r.text("Conectado", Rect::new(tx, body.y + 17.0 * s, tw, 16.0 * s), 11.0 * s, dim, Align::Left, false);
        line(r, body.y + hh + body.h * 0.14, "Você não está em nenhuma call", 12.5 * s, fg, true);
        line(r, body.y + hh + body.h * 0.14 + 20.0 * s, "Entre num canal de voz e quem estiver lá aparece aqui.", 11.0 * s, dim, false);
        let lbl = "Desconectar";
        let w = r.text_width(lbl, 10.5 * s, false) + 12.0 * s;
        let br = Rect::new(body.x + (body.w - w) / 2.0, body.y + body.h - 22.0 * s, w, 20.0 * s);
        let hot = c.hovered == Some(Action::DiscordForget);
        r.text(lbl, br, 10.5 * s, if hot { fg } else { dim }, Align::Center, false);
        if c.live {
            hits.push((br, Action::DiscordForget));
        }
        return;
    }
    let title = if d.channel.is_empty() { "Chamada privada" } else { d.channel.as_str() };
    r.text(title, Rect::new(tx, body.y, tw, 18.0 * s), 13.0 * s, fg, Align::Left, true);
    let n = d.members.len();
    let mut sub = if d.guild.is_empty() { String::new() } else { format!("{} · ", d.guild) };
    sub += &match n {
        1 => "só você".to_string(),
        n => format!("{n} pessoas"),
    };
    match d.speaking() {
        0 => {}
        1 => sub += " · 1 falando",
        k => sub += &format!(" · {k} falando"),
    }
    r.text(&sub, Rect::new(tx, body.y + 17.0 * s, tw, 16.0 * s), 11.0 * s, dim, Align::Left, false);

    // membros em duas colunas
    let top = body.y + hh + 6.0 * s;
    let rh = 30.0 * s;
    let cols = if n > 3 { 2 } else { 1 };
    let gap = 10.0 * s;
    let cw = (body.w - gap * (cols as f32 - 1.0)) / cols as f32;
    let rows = (((body.y + body.h - top) / rh).floor() as usize).max(1);
    let cap = rows * cols;
    for (i, m) in d.members.iter().take(cap).enumerate() {
        let (col, row) = (i / rows, i % rows);
        let (col, row) = if cols == 2 { (i % 2, i / 2) } else { (col, row) };
        if row >= rows {
            break;
        }
        let x = body.x + col as f32 * (cw + gap);
        let y = top + row as f32 * rh;
        let cell = Rect::new(x, y, cw, rh - 4.0 * s);
        if m.speaking {
            r.round_rect(cell, 10.0 * s, with_alpha(GREEN, a * 0.14));
        }
        let av = 22.0 * s;
        let acx = cell.x + 4.0 * s + av / 2.0;
        let acy = cell.y + cell.h / 2.0;
        if m.speaking {
            r.circle(acx, acy, av / 2.0 + 2.2 * s, with_alpha(GREEN, a));
            r.circle(acx, acy, av / 2.0 + 0.6 * s, with_alpha(t.bg, a));
        }
        r.circle(acx, acy, av / 2.0, with_alpha(crate::discord::hue(&m.id), a));
        r.text(&crate::discord::initials(&m.name), Rect::new(acx - av / 2.0, acy - av / 2.0, av, av), 9.5 * s, [1.0, 1.0, 1.0, a], Align::Center, true);
        let mut nr = cell.x + cell.w - 6.0 * s;
        for (on, g) in [(m.deaf, G_DEAF), (m.muted, G_MIC_OFF)] {
            if on {
                r.icon(g, Rect::new(nr - 16.0 * s, cell.y, 16.0 * s, cell.h), 11.0 * s, with_alpha(RED, a));
                nr -= 18.0 * s;
            }
        }
        let nx = acx + av / 2.0 + 8.0 * s;
        let me = m.id == d.me;
        r.text(&m.name, Rect::new(nx, cell.y, (nr - nx).max(0.0), cell.h), 12.0 * s, if m.speaking || me { fg } else { with_alpha(t.fg, a * 0.82) }, Align::Left, m.speaking || me);
    }
    if n > cap {
        r.text(&format!("+{} na call", n - cap), Rect::new(body.x, body.y + body.h - 16.0 * s, body.w, 16.0 * s), 10.5 * s, dim, Align::Right, false);
    }
}

fn draw_phone(r: &mut Renderer, f: &Frame, c: &Ctx, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let Some(pv) = f.phone else { return };
    let push = |rect: Rect, act: Action, hits: &mut Vec<(Rect, Action)>| {
        if c.live {
            hits.push((rect, act));
        }
    };
    // botão em pílula; devolve a borda esquerda
    let button = |r: &mut Renderer, right: f32, cy: f32, label: &str, act: Action, strong: bool, hits: &mut Vec<(Rect, Action)>| -> f32 {
        let bw = r.text_width(label, 11.0 * s, true) + 20.0 * s;
        let br = Rect::new(right - bw, cy - 12.0 * s, bw, 24.0 * s);
        let hot = c.hovered == Some(act);
        let fill = if strong || hot { c.accent } else { t.track };
        r.round_rect(br, 12.0 * s, with_alpha(fill, a * if strong || hot { 1.0 } else { 2.2 }));
        r.text(label, br, 11.0 * s, if strong || hot { [0.0, 0.0, 0.0, a] } else { fg }, Align::Center, true);
        if c.live {
            hits.push((br, act));
        }
        br.x - 6.0 * s
    };
    let dev = pv.devices.iter().find(|d| d.connected && (d.pairing.is_some() || d.ringing.is_some())).or_else(|| pv.devices.iter().find(|d| d.connected)).or_else(|| pv.devices.first());
    let Some(d) = dev else {
        r.text("Procurando o celular…", Rect::new(body.x, body.y + body.h * 0.18, body.w, 20.0 * s), 13.5 * s, fg, Align::Center, true);
        r.text("Abra o app KDE Connect no Android (mesma rede Wi-Fi).", Rect::new(body.x, body.y + body.h * 0.18 + 22.0 * s, body.w, 18.0 * s), 11.5 * s, dim, Align::Center, false);
        r.text(&format!("Este PC aparece lá como \"{}\".", pv.my_name), Rect::new(body.x, body.y + body.h * 0.18 + 40.0 * s, body.w, 18.0 * s), 11.5 * s, dim, Align::Center, false);
        let cx = body.x + body.w / 2.0;
        let lbl = "Procurar de novo";
        let bw = r.text_width(lbl, 11.0 * s, true) + 20.0 * s;
        button(r, cx + bw / 2.0, body.y + body.h * 0.18 + 76.0 * s, lbl, Action::PhoneFind, false, hits);
        return;
    };
    // cabeçalho do aparelho
    let hh = 34.0 * s;
    let ic = 28.0 * s;
    let icy = body.y + hh / 2.0;
    r.circle(body.x + ic / 2.0, icy, ic / 2.0, with_alpha(if d.connected { c.accent } else { t.track }, a * if d.connected { 1.0 } else { 2.2 }));
    r.icon(G_PHONE, Rect::new(body.x, icy - ic / 2.0, ic, ic), 13.0 * s, if d.connected { [0.0, 0.0, 0.0, a] } else { fg });
    let status = if !d.connected {
        "Fora de alcance".to_string()
    } else if !d.paired {
        "Não pareado".to_string()
    } else {
        (match d.battery {
            Some((p, true)) => format!("Conectado · {p}% carregando"),
            Some((p, false)) => format!("Conectado · {p}%"),
            None => "Conectado".to_string(),
        }) + &match d.notifs.len() {
            0 => String::new(),
            1 => " · 1 notificação".to_string(),
            n => format!(" · {n} notificações"),
        }
    };
    let mut right = body.x + body.w;
    if d.ringing.is_some() {
        right = button(r, right, icy, "Silenciar", Action::PhoneMute, true, hits);
    } else if let Some(p) = &d.pairing {
        if p.incoming {
            right = button(r, right, icy, "Recusar", Action::PhoneReject, false, hits);
            right = button(r, right, icy, "Aceitar", Action::PhoneAccept, true, hits);
        }
        let label = if p.incoming { format!("Código {}", p.code) } else { format!("Código {} · confirme no celular", p.code) };
        let w = r.text_width(&label, 11.5 * s, true) + 6.0 * s;
        r.text(&label, Rect::new(right - w, body.y, w, hh), 11.5 * s, fg, Align::Right, true);
        right -= w + 8.0 * s;
    } else if d.connected && !d.paired {
        right = button(r, right, icy, "Parear", Action::PhonePair, true, hits);
    } else if d.paired {
        let lbl = "Desparear";
        let w = r.text_width(lbl, 10.5 * s, false) + 12.0 * s;
        let br = Rect::new(right - w, icy - 10.0 * s, w, 20.0 * s);
        let hot = c.hovered == Some(Action::PhoneUnpair);
        r.text(lbl, br, 10.5 * s, if hot { fg } else { dim }, Align::Center, false);
        push(br, Action::PhoneUnpair, hits);
        right = br.x - 6.0 * s;
    }
    let tx = body.x + ic + 10.0 * s;
    let tw = (right - tx).max(0.0);
    let title = match &d.ringing {
        Some(_) if crate::obs::seguro() => "Ligação no celular".to_string(),
        Some(who) => format!("{who} ligando"),
        None => d.name.clone(),
    };
    r.text(&title, Rect::new(tx, body.y, tw, 18.0 * s), 13.0 * s, fg, Align::Left, true);
    r.text(&status, Rect::new(tx, body.y + 17.0 * s, tw, 16.0 * s), 11.0 * s, dim, Align::Left, false);

    // notificações
    let top = body.y + hh + 4.0 * s;
    let area_h = body.y + body.h - top;
    if !d.paired {
        let msg = if d.connected { "Pareie para ver as notificações e ligações do celular aqui" } else { "" };
        r.text(msg, Rect::new(body.x, top + 16.0 * s, body.w, 18.0 * s), 11.5 * s, dim, Align::Center, false);
        return;
    }
    if d.notifs.is_empty() {
        let msg = if d.connected { "Sem notificações. (No celular: KDE Connect › este PC › Notificações, e permita o acesso.)" } else { "" };
        r.text(msg, Rect::new(body.x, top + 16.0 * s, body.w, 18.0 * s), 11.0 * s, dim, Align::Center, false);
        return;
    }
    let rh = 29.0 * s;
    let rows = ((area_h / rh).floor() as usize).max(1);
    let seguro = crate::obs::seguro();
    for (i, n) in d.notifs.iter().take(rows).enumerate() {
        let row = Rect::new(body.x, top + i as f32 * rh, body.w, rh - 4.0 * s);
        if let Some((_, text, caret)) = pv.reply.filter(|(ri, _, _)| *ri == i) {
            r.round_rect(row, 10.0 * s, with_alpha(t.track, a * 2.0));
            let right = button(r, row.x + row.w - 6.0 * s, row.y + row.h / 2.0, "Enviar", Action::PhoneSend, true, hits);
            let label = if seguro { format!("{}: ", crate::obs::so_app(&n.app)) } else { format!("{}: ", if n.title.is_empty() { &n.app } else { &n.title }) };
            let lw = r.text_width(&label, 11.5 * s, true).min(row.w * 0.35);
            r.text(&label, Rect::new(row.x + 10.0 * s, row.y, lw, row.h), 11.5 * s, dim, Align::Left, true);
            let inner = Rect::new(row.x + 12.0 * s + lw, row.y, (right - row.x - 18.0 * s - lw).max(0.0), row.h);
            // modo seguro: a resposta aparece como bolinhas (dá para digitar, não para ler)
            let ocultado: String;
            let text = if seguro {
                ocultado = "•".repeat(text.chars().count());
                ocultado.as_str()
            } else {
                text
            };
            let before: String = text.chars().take(caret).collect();
            let bw = r.text_width(&before, 12.0 * s, false);
            let shift = (bw - inner.w + 4.0 * s).max(0.0);
            r.push_clip(inner);
            if text.is_empty() {
                r.text("Escreva a resposta…", inner, 12.0 * s, dim, Align::Left, false);
            } else {
                r.text_raw(text, inner.x - shift, inner.y, inner.h, 12.0 * s, fg, false);
            }
            r.round_rect(Rect::new(inner.x - shift + bw, inner.y + 9.0 * s, 1.5 * s, inner.h - 18.0 * s), 0.0, with_alpha(c.accent, a));
            r.pop_clip();
            continue;
        }
        let dismiss = Action::PhoneDismiss(i as u8);
        let reply = Action::PhoneReply(i as u8);
        let hot = c.hovered == Some(dismiss) || c.hovered == Some(reply);
        if hot {
            r.round_rect(row, 10.0 * s, with_alpha(t.track, a));
        }
        let mut right = row.x + row.w - 6.0 * s;
        if n.clearable {
            let xr = Rect::new(right - 20.0 * s, row.y + (row.h - 20.0 * s) / 2.0, 20.0 * s, 20.0 * s);
            r.icon(G_CLOSE, xr, 8.0 * s, if c.hovered == Some(dismiss) { fg } else { dim });
            push(xr, dismiss, hits);
            right = xr.x - 6.0 * s;
        }
        if n.reply_id.is_some() {
            right = button(r, right, row.y + row.h / 2.0, "Responder", reply, false, hits);
        }
        let app_w = r.text_width(&n.app, 10.5 * s, false).min(110.0 * s);
        r.text(&n.app, Rect::new(row.x + 8.0 * s, row.y, app_w, row.h), 10.5 * s, dim, Align::Left, false);
        let tx = row.x + 16.0 * s + app_w;
        if seguro {
            r.text(&crate::obs::so_app(&n.app), Rect::new(tx, row.y, (right - tx - 4.0 * s).max(0.0), row.h), 12.0 * s, fg, Align::Left, true);
            continue;
        }
        let tw = (right - tx - 4.0 * s).max(0.0);
        let title_w = r.text_width(&n.title, 12.0 * s, true).min(tw);
        r.text(&n.title, Rect::new(tx, row.y, title_w, row.h), 12.0 * s, fg, Align::Left, true);
        if !n.text.is_empty() && tw > title_w + 20.0 * s {
            r.text(&n.text, Rect::new(tx + title_w + 8.0 * s, row.y, tw - title_w - 8.0 * s, row.h), 11.5 * s, dim, Align::Left, false);
        }
    }
}

fn draw_notifs(r: &mut Renderer, f: &Frame, c: &Ctx, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    let st = f.sys;

    if !st.notif_access {
        let rect = Rect::new(body.x, body.y, body.w, body.h);
        r.text("Sem acesso às notificações", Rect::new(body.x, body.y + body.h * 0.25, body.w, 20.0 * s), 13.5 * s, fg, Align::Center, true);
        r.text("Clique para permitir nas Configurações", Rect::new(body.x, body.y + body.h * 0.25 + 22.0 * s, body.w, 18.0 * s), 11.5 * s, dim, Align::Center, false);
        if c.live {
            hits.push((rect, Action::OpenNotifSettings));
        }
        return;
    }

    let head_h = 20.0 * s;
    let count = st.notifs.len();
    let label = match count {
        0 => "Notificações".to_string(),
        1 => "1 notificação".to_string(),
        n => format!("{n} notificações"),
    };
    r.text(&label, Rect::new(body.x, body.y, body.w * 0.6, head_h), 12.0 * s, fg, Align::Left, true);
    if count > 0 {
        let cw = 56.0 * s;
        let cr = Rect::new(body.x + body.w - cw, body.y, cw, head_h);
        let hot = c.hovered == Some(Action::NotifClear);
        if hot {
            r.round_rect(cr, head_h / 2.0, with_alpha(t.track, a));
        }
        r.text("Limpar", cr, 11.5 * s, if hot { fg } else { dim }, Align::Center, true);
        if c.live {
            hits.push((cr, Action::NotifClear));
        }
    }

    if count == 0 {
        r.text("Nada por aqui", Rect::new(body.x, body.y + head_h, body.w, body.h - head_h), 12.5 * s, dim, Align::Center, false);
        return;
    }

    let rows = notif_rows(f.cfg);
    let start = f.notif_scroll.min(count.saturating_sub(1));
    let mut y = body.y + head_h + 2.0 * s;
    let rh = NOTIF_ROW_H * s;
    for n in st.notifs.iter().skip(start).take(rows) {
        let rect = Rect::new(body.x - 6.0 * s, y, body.w + 12.0 * s, rh - 2.0 * s);
        let act = Action::NotifRemove(n.id);
        if c.hovered == Some(act) {
            r.round_rect(rect, 10.0 * s, with_alpha(t.track, a));
        }
        let when = ago(f.now_ft, n.time);
        let meta = if when.is_empty() { n.app.clone() } else { format!("{} · {}", n.app, when) };
        r.text(&meta, Rect::new(body.x, y + 1.0 * s, body.w, 13.0 * s), 10.5 * s, dim, Align::Left, false);
        let line = if crate::obs::seguro() {
            crate::obs::so_app(&n.app)
        } else if n.body.is_empty() {
            n.title.clone()
        } else {
            format!("{} — {}", n.title, n.body)
        };
        r.text(&line, Rect::new(body.x, y + 13.0 * s, body.w, 17.0 * s), 12.0 * s, fg, Align::Left, false);
        if c.live {
            hits.push((rect, act));
        }
        y += rh;
    }
    let rest = count.saturating_sub(start + rows);
    if rest > 0 {
        r.text(&format!("+{rest}"), Rect::new(body.x + body.w * 0.6, body.y, body.w * 0.4 - 62.0 * s, head_h), 11.0 * s, dim, Align::Right, false);
    }
}

/// Abas que aparecem no rodapé, na ordem. `activity`: há atividade ao vivo.
pub fn visible_tabs(cfg: &Config, activity: bool) -> Vec<(Tab, char)> {
    [
        (Tab::Activity, G_ACTIVITY, activity),
        (Tab::Media, G_MUSIC, true),
        (Tab::Lyrics, G_LYRICS, cfg.lyrics && cfg.modules.media),
        (Tab::Today, G_TODAY, cfg.modules.today),
        (Tab::Controls, G_CONTROLS, cfg.modules.bluetooth || cfg.modules.network || cfg.modules.focus),
        (Tab::Notifs, G_BELL, cfg.modules.notifications),
        (Tab::Shelf, G_SHELF, cfg.shelf),
        (Tab::Phone, G_PHONE, cfg.phone),
        (Tab::Notes, G_NOTES, cfg.notes),
        (Tab::Discord, G_HEADSET, cfg.discord),
        (Tab::Ssh, G_SSH, cfg.ssh),
        (Tab::Settings, G_SETTINGS, true),
    ]
    .into_iter()
    .filter(|(tb, _, on)| *on && profile_allows(cfg, *tb))
    .map(|(tb, g, _)| (tb, g))
    .collect()
}

/// Bolinha de aviso no canto da aba (celular tocando, atividade, arquivo novo, notificação).
fn bolinha_alerta(r: &mut Renderer, br: Rect, cor: Color, s: f32) {
    r.circle(br.x + br.w - 5.0 * s, br.y + 5.0 * s, 4.0 * s, cor);
}

/// Perfil Trabalho/Jogo: só as abas da lista (música, atividades e configurações sempre).
pub fn profile_allows(cfg: &Config, tb: Tab) -> bool {
    let list = match cfg.profile.as_str() {
        "trabalho" => &cfg.profile_work_tabs,
        "jogo" => &cfg.profile_game_tabs,
        _ => return true,
    };
    list.is_empty() || matches!(tb, Tab::Media | Tab::Settings | Tab::Activity) || list.iter().any(|k| k.trim().eq_ignore_ascii_case(tb.key()))
}

fn draw_lyrics(r: &mut Renderer, f: &Frame, c: &Ctx, media: Option<&NowPlaying>, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let dim = with_alpha(t.dim, a);
    let msg = |r: &mut Renderer, text: &str| r.text(text, body, 12.5 * s, dim, Align::Center, false);
    if !f.cfg.lyrics {
        return msg(r, "Letras desligadas nas configurações");
    }
    let Some(m) = media else { return msg(r, "Nada tocando") };
    let Some(l) = f.lyrics else { return msg(r, "Sem letra sincronizada para esta música") };
    let cur = l.current(m.position_now());
    // linha atual no meio; anteriores e próximas em volta, mais apagadas
    let line_h = 24.0 * s;
    let mid = body.y + body.h / 2.0;
    let center = cur.unwrap_or(0) as i64;
    for d in -2i64..=2 {
        let i = center + d;
        if i < 0 || i as usize >= l.lines.len() {
            continue;
        }
        let (_, text) = &l.lines[i as usize];
        let text = if text.trim().is_empty() { "♪" } else { text.trim() };
        let is_cur = cur.is_some() && d == 0;
        let y = mid + d as f32 * line_h - line_h / 2.0 + if d > 0 { 4.0 * s } else if d < 0 { -4.0 * s } else { 0.0 };
        let rect = Rect::new(body.x, y, body.w, line_h);
        let act = Action::LyricSeek(i as u32);
        let hot = c.hovered == Some(act);
        let (size, col) = if is_cur {
            (17.0 * s, with_alpha(c.accent, a))
        } else {
            (13.0 * s, with_alpha(t.fg, a * if hot { 0.85 } else if d.abs() == 1 { 0.5 } else { 0.25 }))
        };
        r.text(text, rect, size, col, Align::Center, is_cur);
        if c.live && !is_cur {
            hits.push((rect, act));
        }
    }
}

pub fn weather_glyph(w: &Weather) -> char {
    match w.code {
        0 | 1 => {
            if w.is_day {
                G_SUN
            } else {
                G_MOON
            }
        }
        _ => G_CLOUD,
    }
}

const SUN: Color = [1.0, 0.76, 0.22, 1.0];
const CLOUD: Color = [0.80, 0.84, 0.90, 1.0];
const CLOUD_DARK: Color = [0.52, 0.57, 0.66, 1.0];
const DROP: Color = [0.38, 0.68, 1.0, 1.0];

/// Ícone colorido do tempo (código WMO), desenhado com formas; `k` = escala (1 ≈ 30 px).
fn draw_sky(r: &mut Renderer, code: i32, day: bool, cx: f32, cy: f32, k: f32, a: f32) {
    if code <= 1 && !day {
        r.icon(G_MOON, Rect::new(cx - 15.0 * k, cy - 15.0 * k, 30.0 * k, 30.0 * k), 22.0 * k, with_alpha(CLOUD, a));
        return;
    }
    let sun = |r: &mut Renderer, x: f32, y: f32, k: f32| {
        r.circle(x, y, 7.0 * k, with_alpha(SUN, a));
        for (dx, dy) in [(1.0, 0.0), (0.7, 0.7), (0.0, 1.0), (-0.7, 0.7), (-1.0, 0.0), (-0.7, -0.7), (0.0, -1.0), (0.7, -0.7)] {
            r.circle(x + dx * 11.5 * k, y + dy * 11.5 * k, 1.7 * k, with_alpha(SUN, a));
        }
    };
    let cloud = |r: &mut Renderer, x: f32, y: f32, col: Color| {
        let col = with_alpha(col, a);
        r.circle(x - 6.0 * k, y + 1.0 * k, 6.0 * k, col);
        r.circle(x + 2.0 * k, y - 3.0 * k, 8.5 * k, col);
        r.circle(x + 9.0 * k, y + 2.0 * k, 5.0 * k, col);
        r.round_rect(Rect::new(x - 12.0 * k, y + 1.0 * k, 26.0 * k, 7.0 * k), 3.5 * k, col);
    };
    let drops = |r: &mut Renderer, h: f32, col: Color| {
        for (i, dx) in [-7.0, 0.0, 7.0].into_iter().enumerate() {
            let y = cy + (6.0 + (i % 2) as f32 * 2.0) * k;
            r.round_rect(Rect::new(cx + dx * k - 1.2 * k, y, 2.4 * k, h * k), 1.2 * k, with_alpha(col, a));
        }
    };
    match code {
        0 | 1 => sun(r, cx, cy, k),
        2 => {
            sun(r, cx - 4.0 * k, cy - 4.0 * k, 0.85 * k);
            cloud(r, cx + 2.0 * k, cy + 3.0 * k, CLOUD);
        }
        45 | 48 => {
            for (i, w) in [22.0, 28.0, 18.0].into_iter().enumerate() {
                r.round_rect(Rect::new(cx - w * k / 2.0, cy + (i as f32 * 6.0 - 7.0) * k, w * k, 3.0 * k), 1.5 * k, with_alpha(CLOUD, a));
            }
        }
        51..=67 | 80..=82 => {
            cloud(r, cx, cy - 4.0 * k, CLOUD_DARK);
            drops(r, if code <= 57 { 3.0 } else { 6.0 }, DROP);
        }
        71..=77 | 85 | 86 => {
            cloud(r, cx, cy - 4.0 * k, CLOUD);
            drops(r, 2.4, [1.0, 1.0, 1.0, 1.0]);
        }
        95..=99 => {
            cloud(r, cx, cy - 4.0 * k, CLOUD_DARK);
            r.round_rect(Rect::new(cx - 1.0 * k, cy + 4.0 * k, 5.0 * k, 5.0 * k), 1.0 * k, with_alpha(SUN, a));
            r.round_rect(Rect::new(cx - 4.0 * k, cy + 8.0 * k, 5.0 * k, 6.0 * k), 1.0 * k, with_alpha(SUN, a));
        }
        _ => cloud(r, cx, cy, CLOUD),
    }
}

/// Fileira dos próximos dias.
fn draw_forecast(r: &mut Renderer, c: &Ctx, area: Rect, days: &[crate::weather::Day]) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let n = days.len().min(5);
    let gap = 8.0 * s;
    let w = (area.w - gap * (n as f32 - 1.0)) / n as f32;
    for (i, d) in days.iter().take(n).enumerate() {
        let card = Rect::new(area.x + i as f32 * (w + gap), area.y, w, area.h);
        let mid = card.x + w / 2.0;
        r.round_rect(card, 12.0 * s, with_alpha(t.track, a));
        r.text(WEEKDAYS[d.weekday as usize % 7], Rect::new(card.x, card.y + 7.0 * s, w, 16.0 * s), 11.5 * s, with_alpha(t.dim, a), Align::Center, true);
        draw_sky(r, d.code, true, mid, card.y + 41.0 * s, s, a);
        r.text(&format!("{:.0}° / {:.0}°", d.max, d.min), Rect::new(card.x, card.y + 62.0 * s, w, 18.0 * s), 12.5 * s, with_alpha(t.fg, a), Align::Center, true);
        if let Some(p) = d.rain_prob {
            r.text(&format!("chuva {p}%"), Rect::new(card.x, card.y + 82.0 * s, w, 15.0 * s), 10.5 * s, with_alpha(c.accent, a), Align::Center, false);
        }
    }
}

fn draw_today(r: &mut Renderer, f: &Frame, c: &Ctx, body: Rect, hits: &mut Vec<(Rect, Action)>) {
    let s = r.scale;
    let (t, a) = (c.t, c.a);
    let fg = with_alpha(t.fg, a);
    let dim = with_alpha(t.dim, a);
    // com a previsão: resumo e agenda em cima, os próximos dias embaixo (quando a aba já cresceu)
    let days = f.weather.map(|w| w.days.as_slice()).unwrap_or_default();
    let forecast = f.size_mix > 1.5 && !days.is_empty() && body.h >= (FORECAST_H + 90.0) * s;
    let body = if forecast {
        let top_h = body.h - FORECAST_H * s;
        draw_forecast(r, c, Rect::new(body.x, body.y + top_h + 8.0 * s, body.w, (FORECAST_H - 8.0) * s), days);
        Rect::new(body.x, body.y, body.w, top_h)
    } else {
        body
    };
    let left_w = (body.w * 0.40).floor();
    let left = Rect::new(body.x, body.y, left_w, body.h);
    let right = Rect::new(body.x + left_w + 16.0 * s, body.y, body.w - left_w - 16.0 * s, body.h);

    // separador
    r.round_rect(Rect::new(body.x + left_w + 7.0 * s, body.y + 6.0 * s, 1.0 * s, body.h - 12.0 * s), 0.0, with_alpha(t.track, a));
    {
        // rodapé da esquerda: placar do time e contagem regressiva
        let mut y = left.y + left.h - 18.0 * s;
        // de baixo para cima: contagem, placar, cotações (uma por linha); as cotações não sobem sobre o clima
        let bottom = left.y + left.h - 18.0 * s;
        let topo = if forecast { left.y + 172.0 * s } else if f.weather.is_some() { left.y + 110.0 * s } else { left.y };
        let cap = (((bottom - topo) / (20.0 * s)).floor() + 1.0).max(0.0) as usize;
        let mut rows: Vec<(char, &str)> = Vec::new();
        rows.extend(f.countdown.map(|t| (G_HOURGLASS, t)));
        rows.extend(f.football.map(|t| (G_BALL, t)));
        // as primeiras cotações (do topo) ficam; o que não cabe sai
        let livres = cap.saturating_sub(rows.len());
        if let Some(q) = f.quotes {
            rows.extend(q.lines().take(livres).collect::<Vec<_>>().into_iter().rev().map(|t| (G_CHART, t)));
        }
        for (g, txt) in rows {
            r.icon(g, Rect::new(left.x, y, 16.0 * s, 18.0 * s), 11.0 * s, with_alpha(c.accent, a));
            r.text(txt, Rect::new(left.x + 20.0 * s, y, left.w - 20.0 * s, 18.0 * s), 11.5 * s, fg, Align::Left, false);
            y -= 20.0 * s;
        }
    }

    // ---- esquerda: clima (ou hora/data) ----
    match f.weather {
        Some(w) => {
            draw_sky(r, w.code, w.is_day, left.x + 15.0 * s, left.y + 24.0 * s, s, a);
            r.text(&format!("{:.0}°", w.temp), Rect::new(left.x + 36.0 * s, left.y, left.w - 36.0 * s, 48.0 * s), 30.0 * s, fg, Align::Left, true);
            r.text(w.describe(), Rect::new(left.x, left.y + 52.0 * s, left.w, 18.0 * s), 12.0 * s, fg, Align::Left, false);
            let place = if w.place.is_empty() { String::new() } else { format!("{} · ", w.place) };
            r.text(&format!("{place}máx {:.0}° mín {:.0}°", w.max, w.min), Rect::new(left.x, left.y + 72.0 * s, left.w, 16.0 * s), 11.0 * s, dim, Align::Left, false);
            if let Some(m) = w.rain_in {
                let txt = if m == 0 { "Chovendo agora".to_string() } else { format!("Chuva em ~{m} min") };
                r.icon(G_RAIN, Rect::new(left.x, left.y + 92.0 * s, 16.0 * s, 18.0 * s), 11.0 * s, with_alpha(c.accent, a));
                r.text(&txt, Rect::new(left.x + 20.0 * s, left.y + 92.0 * s, left.w - 20.0 * s, 18.0 * s), 11.5 * s, with_alpha(c.accent, a), Align::Left, true);
            }
            if forecast && left.h >= 168.0 * s {
                let half = left.w / 2.0;
                let cells = [
                    w.feels.map(|v| format!("Sensação {v:.0}°")),
                    w.humidity.map(|v| format!("Umidade {v}%")),
                    w.rain_prob.map(|v| format!("Chuva {v}%")),
                    w.wind.map(|v| format!("Vento {v:.0} km/h")),
                ];
                for (i, txt) in cells.iter().enumerate() {
                    if let Some(txt) = txt {
                        let cell = Rect::new(left.x + (i % 2) as f32 * half, left.y + (116.0 + (i / 2) as f32 * 18.0) * s, half, 16.0 * s);
                        r.text(txt, cell, 11.0 * s, fg, Align::Left, false);
                    }
                }
                let mut last = Vec::new();
                if !w.sunrise.is_empty() && !w.sunset.is_empty() {
                    last.push(format!("Sol {}–{}", w.sunrise, w.sunset));
                }
                last.extend(w.uv.map(|v| format!("UV {v:.0}")));
                r.text(&last.join(" · "), Rect::new(left.x, left.y + 152.0 * s, left.w, 16.0 * s), 11.0 * s, dim, Align::Left, false);
            }
        }
        None => {
            let (hh, mm, d, mo, wd) = f.clock;
            r.text(&format!("{hh:02}:{mm:02}"), Rect::new(left.x, left.y, left.w, 48.0 * s), 30.0 * s, fg, Align::Left, true);
            let date = format!("{}, {} de {}", WEEKDAYS[wd as usize % 7], d, MONTHS[(mo as usize + 11) % 12]);
            r.text(&date, Rect::new(left.x, left.y + 52.0 * s, left.w, 18.0 * s), 12.0 * s, fg, Align::Left, false);
            if f.cfg.weather_city.trim().is_empty() {
                let hint = Rect::new(left.x, left.y + 72.0 * s, left.w, 16.0 * s);
                let hot = c.hovered == Some(Action::OpenConfig);
                r.text("Clima: defina a cidade", hint, 11.0 * s, if hot { fg } else { dim }, Align::Left, false);
                if c.live {
                    hits.push((hint, Action::OpenConfig));
                }
            }
        }
    }

    // ---- direita: agenda ----
    r.text("Agenda", Rect::new(right.x, right.y, right.w, 16.0 * s), 11.0 * s, dim, Align::Left, true);
    let cal = f.cal;
    if cal.connected && !cal.connecting {
        // botões: Meet agora | + Evento
        let pills = [(Action::CalNew, "+ Evento", 62.0), (Action::CalMeetNow, "Meet agora", 74.0)];
        let mut px = right.x + right.w;
        for (act, label, w) in pills {
            let w = w * s;
            px -= w;
            let pr = Rect::new(px, right.y - 3.0 * s, w, 20.0 * s);
            let hot = c.hovered == Some(act);
            r.round_rect(pr, 10.0 * s, with_alpha(if act == Action::CalNew { c.accent } else { t.track }, a * if act == Action::CalNew { if hot { 1.0 } else { 0.85 } } else if hot { 2.4 } else { 1.6 }));
            r.text(label, pr, 10.5 * s, if act == Action::CalNew { [0.0, 0.0, 0.0, a] } else { fg }, Align::Center, true);
            if c.live {
                hits.push((pr, act));
            }
            px -= 6.0 * s;
        }
    }
    let area = Rect::new(right.x, right.y + 20.0 * s, right.w, right.h - 20.0 * s);
    let button = |r: &mut Renderer, hits: &mut Vec<(Rect, Action)>, label: &str, act: Action| {
        let br = Rect::new(area.x, area.y + 6.0 * s, area.w.min(190.0 * s), 30.0 * s);
        let hot = c.hovered == Some(act);
        r.round_rect(br, 15.0 * s, with_alpha(t.track, a * if hot { 2.0 } else { 1.3 }));
        r.text(label, br, 12.0 * s, fg, Align::Center, true);
        if c.live {
            hits.push((br, act));
        }
    };
    if !cal.configured {
        button(r, hits, "Configurar Google Agenda", Action::OpenConfig);
        r.text("Cole o ID do cliente no config", Rect::new(area.x, area.y + 42.0 * s, area.w, 16.0 * s), 11.0 * s, dim, Align::Left, false);
    } else if cal.connecting {
        r.text("Aguardando o login no navegador…", Rect::new(area.x, area.y, area.w, 24.0 * s), 12.0 * s, fg, Align::Left, false);
    } else if !cal.connected {
        button(r, hits, "Conectar Google Agenda", Action::ConnectCalendar);
        if let Some(e) = &cal.error {
            r.text(e, Rect::new(area.x, area.y + 42.0 * s, area.w, 16.0 * s), 11.0 * s, dim, Align::Left, false);
        }
    } else if cal.events.is_empty() {
        let msg = cal.error.as_deref().unwrap_or("Nada nos próximos dias");
        r.text(msg, Rect::new(area.x, area.y, area.w, 24.0 * s), 12.0 * s, dim, Align::Left, false);
    } else {
        let row_h = 30.0 * s;
        let rows = ((area.h / row_h).floor() as usize).max(1);
        for (i, e) in cal.events.iter().take(rows).enumerate() {
            let y = area.y + i as f32 * row_h;
            let tw = 52.0 * s;
            let mut title_w = area.w - 52.0 * s;
            if f.join == Some(i as u8) {
                // botão Entrar (antes da linha: o clique nele não abre a edição)
                let bw = 58.0 * s;
                let br = Rect::new(area.x + area.w - bw, y - 1.0 * s, bw, 20.0 * s);
                let act = Action::CalJoin(i as u8);
                let hot = c.hovered == Some(act);
                r.round_rect(br, 10.0 * s, with_alpha(GREEN, a * if hot { 1.0 } else { 0.85 }));
                r.text("Entrar", br, 11.0 * s, [0.0, 0.0, 0.0, a], Align::Center, true);
                if c.live {
                    hits.push((br, act));
                }
                title_w -= bw + 6.0 * s;
            }
            if e.start > 0 {
                // clique abre para editar
                let rr = Rect::new(area.x - 6.0 * s, y - 2.0 * s, area.w + 6.0 * s, row_h - 1.0 * s);
                let act = Action::CalEdit(i as u8);
                if c.hovered == Some(act) {
                    r.round_rect(rr, 8.0 * s, with_alpha(t.track, a));
                }
                if c.live {
                    hits.push((rr, act));
                }
            }
            r.text(&e.time, Rect::new(area.x, y, tw, 17.0 * s), 12.0 * s, with_alpha(c.accent, a), Align::Left, true);
            r.text(&e.title, Rect::new(area.x + tw, y, title_w, 17.0 * s), 12.5 * s, fg, Align::Left, false);
            if !e.day.is_empty() {
                r.text(&e.day, Rect::new(area.x + tw, y + 15.0 * s, area.w - tw, 14.0 * s), 10.5 * s, dim, Align::Left, false);
            }
        }
    }
}

/// O que mais aparece na faixa do modo jogo.
#[derive(Clone, Debug, Default)]
pub struct StripExtra {
    /// °C da GPU.
    pub gpu_temp: Option<u32>,
    /// °C do processador.
    pub cpu_temp: Option<u32>,
    /// Em chamada no Discord: `Some(alguém falando)`.
    pub voice: Option<bool>,
    /// Aparelhos com bateria fraca.
    pub low: Vec<(String, u8)>,
    /// Aviso que chegou durante o jogo (timer, build...).
    pub msg: Option<String>,
    /// Uso da GPU pela NVML (quando o contador do Windows não tem).
    pub gpu_util: Option<f32>,
    /// Memória de vídeo (usada, total) em bytes.
    pub vram: Option<(u64, u64)>,
    /// 1% low (FPS).
    pub low1: Option<f32>,
    /// Tempo dos últimos quadros (ms), para o gráfico.
    pub frames: Vec<f32>,
    /// Ping do servidor do jogo (some se ele não responde ICMP).
    pub ping: Option<crate::ping::Medida>,
}

/// Faixa fina por cima de jogos: "144 FPS · CPU 23% · GPU 87% · RAM 61%".
/// Devolve a área desenhada.
pub fn draw_strip(r: &mut Renderer, cfg: &Config, t: &Theme, fps: Option<&str>, st: &Snapshot, ex: &StripExtra) -> Rect {
    let s = r.scale;
    let red = VERMELHO_ALERTA;
    let mut parts: Vec<(String, Color)> = Vec::new();
    if let Some(m) = &ex.msg {
        parts.push((m.chars().take(60).collect(), t.accent));
    }
    // depois de qual parte entra o gráfico dos quadros
    let mut graph_after: Option<usize> = None;
    if let Some(f) = fps {
        parts.push((f.to_string(), t.accent));
        if cfg.strip_low {
            if let Some(l) = ex.low1 {
                parts.push((format!("1% {l:.0}"), t.dim));
            }
        }
        if cfg.strip_graph && ex.frames.len() >= 4 {
            graph_after = Some(parts.len() - 1);
        }
    }
    let pct = |v: f32| format!("{:.0}%", v * 100.0);
    let warn = |v: f32| if v > CARGA_CRITICA { VERMELHO_ALERTA } else { t.fg };
    if cfg.strip_cpu {
        let graus = ex.cpu_temp.map_or(String::new(), |c| format!(" {c}°"));
        let cor = if ex.cpu_temp.is_some_and(|c| c >= CPU_CRITICA_C) { red } else { warn(st.cpu) };
        parts.push((format!("CPU {}{graus}", pct(st.cpu)), cor));
    }
    if cfg.strip_gpu {
        match (st.gpu.or(ex.gpu_util), ex.gpu_temp) {
            (Some(g), Some(tc)) => parts.push((format!("GPU {} {tc}°", pct(g)), if tc >= GPU_CRITICA_C { red } else { warn(g) })),
            (Some(g), None) => parts.push((format!("GPU {}", pct(g)), warn(g))),
            (None, Some(tc)) => parts.push((format!("GPU {tc}°"), if tc >= GPU_CRITICA_C { red } else { t.fg })),
            (None, None) => {}
        }
    }
    if cfg.strip_vram {
        if let Some((used, total)) = ex.vram.filter(|(_, t)| *t > 0) {
            let gb = |b: u64| format!("{:.1}", b as f64 / 1_073_741_824.0).replace('.', ",");
            let v = used as f32 / total as f32;
            parts.push((format!("VRAM {}/{} GB", gb(used), (total as f64 / 1_073_741_824.0).round()), warn(v)));
        }
    }
    if cfg.strip_ram {
        parts.push((format!("RAM {}", pct(st.ram)), warn(st.ram)));
    }
    if let Some(p) = ex.ping {
        parts.push((p.texto(), if p.ms > 100 { red } else { t.fg }));
    }
    if let Some(talk) = ex.voice {
        parts.push(("Discord".into(), if talk { t.accent } else { t.dim }));
    }
    for (n, p) in &ex.low {
        parts.push((format!("{n} {p}%"), red));
    }
    let size = 11.5 * s;
    let gap = 14.0 * s;
    let widths: Vec<f32> = parts.iter().map(|(p, _)| r.text_width(p, size, true)).collect();
    let graph_w = if graph_after.is_some() { 56.0 * s } else { 0.0 };
    let total: f32 = widths.iter().sum::<f32>() + gap * (parts.len() as f32 - 1.0) + 24.0 * s + if graph_w > 0.0 { graph_w + gap } else { 0.0 };
    let h = 22.0 * s;
    // a janela já foi para o canto pedido; aqui só alinha dentro dela
    let pos = cfg.strip_position.as_str();
    let m = 8.0 * s;
    let y = if pos.starts_with("bottom") { r.height as f32 - h - m } else if cfg.mode == Mode::Island || pos != "top" { 4.0 * s } else { 0.0 };
    let x = if pos.ends_with("left") { m } else if pos.ends_with("right") { r.width as f32 - total - m } else { (r.width as f32 - total) / 2.0 };
    let rect = Rect::new(x.round(), y.round(), total.round(), h);
    r.round_rect(rect, h / 2.0, [0.0, 0.0, 0.0, 0.72]);
    let mut x = rect.x + 12.0 * s;
    for (i, ((p, col), w)) in parts.iter().zip(widths).enumerate() {
        r.text(p, Rect::new(x, rect.y, w + 2.0, h), size, *col, Align::Left, true);
        x += w + gap;
        if graph_after == Some(i) {
            draw_frame_graph(r, t, Rect::new(x, rect.y + 5.0 * s, graph_w, h - 10.0 * s), &ex.frames);
            x += graph_w + gap;
        }
    }
    rect
}

/// Barrinhas do tempo de cada quadro: altas = quadro demorado; engasgos em vermelho.
fn draw_frame_graph(r: &mut Renderer, t: &Theme, area: Rect, frames: &[f32]) {
    let s = r.scale;
    let n = frames.len().max(1);
    let mut sorted = frames.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = sorted[sorted.len() / 2].max(0.1);
    // escala: o dobro da mediana enche a altura (engasgos passam do topo e ficam cortados)
    let top = median * 2.0;
    let bw = area.w / n as f32;
    r.round_rect(Rect::new(area.x, area.y + area.h - 1.0 * s, area.w, 1.0 * s), 0.0, with_alpha(t.dim, 0.35));
    for (i, ms) in frames.iter().enumerate() {
        let hh = (area.h * (ms / top)).clamp(1.0 * s, area.h);
        let spike = *ms > median * 1.8;
        let col = if spike { VERMELHO_ALERTA } else { with_alpha(t.accent, 0.85) };
        r.round_rect(Rect::new(area.x + i as f32 * bw, area.y + area.h - hh, (bw - 0.6 * s).max(0.8 * s), hh), 0.0, col);
    }
}

#[allow(clippy::too_many_arguments)]
fn meter_compact(r: &mut Renderer, t: &Theme, a: f32, x: f32, y: f32, h: f32, label: &str, val: f32) -> f32 {
    let s = r.scale;
    r.text(label, Rect::new(x, y, 30.0 * s, h), 11.0 * s, with_alpha(t.dim, a), Align::Left, true);
    let col = if val > CARGA_ALTA { RED } else { t.fg };
    r.text(&format!("{:.0}%", val * 100.0), Rect::new(x + 30.0 * s, y, 38.0 * s, h), 11.5 * s, with_alpha(col, a), Align::Left, false);
    x + 66.0 * s
}

#[allow(clippy::too_many_arguments)]
fn meter(r: &mut Renderer, t: &Theme, accent: Color, a: f32, x: f32, y: f32, h: f32, label: &str, val: f32) -> f32 {
    let s = r.scale;
    r.text(label, Rect::new(x, y, 30.0 * s, h), 11.0 * s, with_alpha(t.dim, a), Align::Left, true);
    let bx = x + 30.0 * s;
    let bw = 32.0 * s;
    let bh = 5.0 * s;
    let by = y + (h - bh) / 2.0;
    r.round_rect(Rect::new(bx, by, bw, bh), bh / 2.0, with_alpha(t.track, a));
    let fill = (bw * val.clamp(0.0, 1.0)).max(bh);
    let col = if val > CARGA_ALTA { RED } else { accent };
    r.round_rect(Rect::new(bx, by, fill, bh), bh / 2.0, with_alpha(col, a));
    let tx = bx + bw + 6.0 * s;
    r.text(&format!("{:.0}%", val * 100.0), Rect::new(tx, y, 36.0 * s, h), 11.5 * s, with_alpha(t.fg, a), Align::Left, false);
    tx + 36.0 * s
}

#[cfg(test)]
mod tests {
    use super::ago;

    #[test]
    fn time_ago() {
        let min = 600_000_000i64;
        assert_eq!(ago(100 * min, 100 * min), "agora");
        assert_eq!(ago(100 * min, 95 * min), "5 min");
        assert_eq!(ago(200 * min, 80 * min), "2 h");
        assert_eq!(ago(10, 0), "");
    }
}
