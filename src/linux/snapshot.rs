//! `ilhota --snapshot <pasta>`: desenha alguns estados em PNG, sem janela
//! (serve para conferir o desenho do tiny-skia sem um compositor).

use crate::config::{self, Config};
use crate::face;
use crate::media::NowPlaying;
use crate::render::{Rect, Renderer};
use crate::ui::{self, Action, OsdKind, Tab, Theme};
use crate::{gcal, lyrics, stats, weather};

pub fn run(dir: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let s = 1.5;
    let art = std::fs::read(format!("{dir}/capa.jpg")).ok().map(std::sync::Arc::new);
    let song = NowPlaying {
        title: "Uma música com um nome bem comprido para testar o corte".into(),
        artist: "Artista Exemplo".into(),
        album: "Álbum".into(),
        app: "Spotify".into(),
        playing: true,
        art_id: art.is_some() as u64,
        art,
        position: 83.0,
        duration: 225.0,
        anchor: None,
    };
    let mut st = stats::Snapshot { cpu: 0.23, ram: 0.61, ram_used_gb: 9.8, ram_total_gb: 16.0, ..Default::default() };
    st.battery = Some(stats::Battery { percent: 82, charging: false });
    let mut island = Config { mode: config::Mode::Island, ..Config::default() };
    super::linux_defaults(&mut island);
    let mut notch = island.clone();
    notch.mode = config::Mode::Notch;
    let sys_st = crate::sys::State::default();
    let wx = weather::Weather { place: "São Paulo".into(), temp: 27.0, code: 2, is_day: true, max: 28.0, min: 20.0, rain_in: Some(15), feels: Some(29.0), humidity: Some(70), wind: Some(12.0), rain_prob: Some(60), uv: Some(6.0), sunrise: "05:11".into(), sunset: "18:50".into(), days: [(6, 0, 30.0, 21.0, 10), (0, 3, 26.0, 19.0, 30), (1, 63, 22.0, 17.0, 80), (2, 95, 24.0, 18.0, 70), (3, 2, 28.0, 20.0, 5)].map(|(weekday, code, max, min, p)| weather::Day { weekday, code, max, min, rain_prob: Some(p) }).to_vec() };
    let cal_st = gcal::CalState::default();
    let ly = lyrics::Lyrics { key: String::new(), lines: vec![(60.0, "Primeira linha da música".into()), (70.0, "Segunda linha".into()), (80.0, "Esta é a linha cantada agora".into()), (90.0, "Próxima linha".into()), (100.0, "Mais uma".into())] };
    let set_v = crate::settings::View::default();
    let cases: [(&str, &Config, f32, bool, Tab, Option<face::Mood>); 9] = [
        ("1-fechada-relogio", &island, 0.0, false, Tab::Media, None),
        ("2-fechada-musica", &island, 0.0, true, Tab::Media, None),
        ("3-meio", &island, 0.5, true, Tab::Media, None),
        ("4-aberta-musica", &island, 1.0, true, Tab::Media, None),
        ("5-aberta-relogio", &island, 1.0, false, Tab::Media, None),
        ("6-notch-aberto", &notch, 1.0, true, Tab::Media, None),
        ("7-hoje", &island, 1.0, true, Tab::Today, None),
        ("8-letra", &island, 1.0, true, Tab::Lyrics, None),
        ("9-rosto", &island, 0.0, false, Tab::Media, Some(face::Mood::Happy)),
    ];
    for (name, cfg, p, with_song, tab, mood) in cases {
        let theme = Theme::from(cfg);
        let (lw, lh) = super::window_size(cfg);
        let (w, h) = ((lw as f32 * s).ceil() as i32, (lh as f32 * s).ceil() as i32);
        let mut r = Renderer::new(w, h, s, &cfg.font_family)?;
        let media = with_song.then_some(&song);
        let (mw, sw) = ui::fit_widths(&mut r, cfg, media, false, None, None);
        let focus = ui::Focus { left: 25 * 60, running: false, active: false, ..Default::default() };
        let frame = ui::Frame {
            cfg,
            theme: &theme,
            progress: p,
            media_mix: if with_song { 1.0 } else { 0.0 },
            media_w: if with_song { mw } else { sw },
            peek_only: false,
            media,
            stats: &st,
            sys: &sys_st,
            tab,
            notif_scroll: 0,
            now_ft: crate::platform::filetime_now(),
            clock: (14, 37, 2, 12, 3),
            hovered: (p == 1.0).then_some(Action::TogglePlay),
            marquee: None,
            osd: 0.0,
            osd_kind: OsdKind::Volume,
            osd_value: 0.0,
            osd_muted: false,
            osd_glyph: ' ',
            osd_title: "",
            osd_sub: "",
            weather: Some(&wx),
            cal: &cal_st,
            lyrics: Some(&ly),
            lyrics_mix: 0.0,
            focus,
            settings_mix: 0.0,
            settings: &set_v,
            compose: None,
            launcher: None,
            phone: None,
            discord: None,
            claude: None,
            claude_mix: 0.0,
            live: Some(ui::Live { t: 0.45, eq: [0.55, 0.9, 0.35] }),
            transfer: None,
            privacy: (false, false),
            shelf: &[],
            ssh: &[],
            shelf_hover: false,
            pill_timer: focus,
            quick: ui::Quick::default(),
            batteries: &[],
            activities: &[],
            spotify: None,
            face: mood.map(|m| face::View { p: face::Params::of(m), blink: 0.0, look: 0.0, bob: 0.0, sky: face::Sky::Clear }),
            confetti: None,
            tour: None,
            size_mix: ui::size_target(cfg, tab, Some(&wx)),
            mixer: &[],
            notes: None,
            badge: None,
            join: None,
            temps: None,
            swatch: None,
            countdown: None,
            quotes: None,
            home: &[],
            football: None,
            call: None,
            net: None,
        };
        r.begin();
        r.round_rect(Rect::new(0.0, 0.0, w as f32, h as f32), 0.0, [0.55, 0.6, 0.68, 1.0]);
        if cfg.shadow {
            let shape = ui::island_shape(cfg, s, w as f32, p, frame.media_mix, frame.media_w, 0.0, false, 0.0, 0.0, frame.size_mix);
            r.shadow(&shape, cfg.shadow_size * s, cfg.shadow_opacity);
        }
        ui::draw(&mut r, &frame);
        r.save_png(&format!("{dir}/{name}.png"))?;
    }
    Ok(())
}

/// `--icones arquivo.png`: todos os ícones numa folha, para conferir o desenho.
pub fn icones(arquivo: &str) -> Result<(), String> {
    use crate::render::{Align, Rect, Renderer};
    let todos: Vec<char> = (0xE700..=0xF7FFu32).filter_map(char::from_u32).filter(|c| crate::icones::svg(*c).is_some()).collect();
    let (c, col) = (76.0, 14);
    let mut r = Renderer::new((c * col as f32) as i32, (c * todos.len().div_ceil(col) as f32) as i32, 1.0, "")?;
    r.fill([0.1, 0.1, 0.12, 1.0]);
    for (i, g) in todos.iter().enumerate() {
        let q = Rect::new((i % col) as f32 * c, (i / col) as f32 * c, c, c);
        r.icon(*g, Rect::new(q.x, q.y + 4.0, 50.0, 48.0), 32.0, [1.0; 4]);
        r.icon(*g, Rect::new(q.x + 48.0, q.y + 4.0, 20.0, 48.0), 13.0, [1.0; 4]);
        r.text(&format!("{:X}", *g as u32), Rect::new(q.x, q.y + 54.0, c, 16.0), 10.0, [0.6, 0.6, 0.6, 1.0], Align::Center, false);
    }
    r.save_png(arquivo)
}
