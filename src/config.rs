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
    pub collapsed_height: f32,
    pub expanded_width: f32,
    pub expanded_height: f32,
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
    pub notice_width: f32,
    /// Cidade do clima ("Curitiba") ou coordenadas ("-25.43,-49.27"). Vazio = sem clima.
    pub weather_city: String,
    /// Letras sincronizadas (manda título/artista/álbum/duração para o LRCLIB).
    pub lyrics: bool,
    /// Mostra a linha cantada na ilha fechada.
    pub lyrics_in_island: bool,
    pub collapsed_lyrics_width: f32,
    pub focus_minutes: u32,
    pub google_client_id: String,
    pub google_client_secret: String,
    /// Aviso na ilha N minutos antes de um evento (0 = sem aviso).
    pub calendar_reminder_min: u32,
    /// Repetir o aviso a cada N minutos até o evento começar (0 = não repete).
    /// Vale para eventos sem lembrete próprio escolhido na Ilhota.
    pub calendar_reminder_repeat_min: u32,
    /// Endereço local para scripts mostrarem avisos (127.0.0.1).
    pub api_enabled: bool,
    pub api_port: u16,
    /// Atalho do explorador de arquivos ("Alt+X", "Ctrl+Shift+E", "Win+E"...). Vazio = sem atalho.
    pub explorer_hotkey: String,
    /// Abre sozinha quando o Windows inicia.
    pub start_with_windows: bool,
    /// Barra de tarefas da Ilhota no lugar da do Windows (a original fica em ocultar automaticamente).
    pub taskbar: bool,
    /// Ícones da barra no centro (como o Windows 11) ou à esquerda.
    pub taskbar_center: bool,
    /// Esconde a ilha quando um destes apps está na frente ("vlc.exe, obs64").
    pub hide_for_apps: String,
    /// Tempo com o ponteiro parado em cima antes de abrir (ms).
    pub hover_delay_ms: u32,
    /// Tempo depois que o ponteiro sai antes de fechar (ms).
    pub leave_delay_ms: u32,
    pub animation_ms: u32,
    pub hide_in_fullscreen: bool,
    /// O que fazer em tela cheia (com `hide_in_fullscreen` ligado).
    pub fullscreen_mode: FullscreenMode,
    /// Só aparece quando o ponteiro encosta na borda superior.
    pub auto_hide: bool,
    pub font_family: String,
    pub colors: Colors,
    pub modules: Modules,
    /// Aparência e partes da barra de tarefas da Ilhota.
    pub bar: BarCfg,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::Island,
            offset_y: 8.0,
            position_x: 0.5,
            lock_position: false,
            collapsed_width: 200.0,
            collapsed_media_width: 300.0,
            collapsed_height: 34.0,
            expanded_width: 440.0,
            expanded_height: 184.0,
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
            notice_width: 360.0,
            weather_city: String::new(),
            lyrics: true,
            lyrics_in_island: true,
            collapsed_lyrics_width: 380.0,
            focus_minutes: 25,
            google_client_id: String::new(),
            google_client_secret: String::new(),
            calendar_reminder_min: 10,
            calendar_reminder_repeat_min: 0,
            api_enabled: true,
            api_port: 47821,
            explorer_hotkey: "Alt+X".into(),
            start_with_windows: true,
            taskbar: false,
            taskbar_center: true,
            hide_for_apps: String::new(),
            hover_delay_ms: 120,
            leave_delay_ms: 250,
            animation_ms: 260,
            hide_in_fullscreen: true,
            fullscreen_mode: FullscreenMode::Strip,
            auto_hide: false,
            font_family: "Segoe UI Variable Text".into(),
            colors: Colors::default(),
            modules: Modules::default(),
            bar: BarCfg::default(),
        }
    }
}

pub const DEFAULT_FILE: &str = include_str!("../config.default.toml");

pub fn dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| ".".into());
    base.join("Ilhota")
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
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(e.to_string())),
        },
        Err(e) => (Config::default(), Some(e.to_string())),
    }
}

/// `#RRGGBB` ou `#RRGGBBAA` → (r, g, b, a) em 0..1.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct BarCfg {
    /// Solta da borda, com cantos arredondados (senão encostada, de ponta a ponta).
    pub floating: bool,
    pub height: f32,
    pub icon_size: f32,
    /// Opacidade do fundo (0 = transparente, 1 = sólido).
    pub opacity: f32,
    /// Cantos (modo solto).
    pub radius: f32,
    /// Distância das bordas (modo solto).
    pub margin: f32,
    /// Cor do fundo ("" = cor de fundo da ilha).
    pub background: String,
    /// Nome do app ao lado do ícone (apps abertos).
    pub labels: bool,
    pub search: bool,
    pub music: bool,
    pub focus: bool,
    pub quick: bool,
    /// Botão da bandeja do Windows (^).
    pub tray: bool,
    /// Data embaixo da hora.
    pub date: bool,
}

impl Default for BarCfg {
    fn default() -> Self {
        BarCfg { floating: false, height: 48.0, icon_size: 24.0, opacity: 0.94, radius: 14.0, margin: 8.0, background: String::new(), labels: false, search: true, music: true, focus: true, quick: true, tray: true, date: true }
    }
}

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
        assert_eq!(c.mode, Mode::Island);
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#FF0000"), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(parse_color("#00000000")[3], 0.0);
    }
}
