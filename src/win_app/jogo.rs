//! Tela cheia e modo jogo (faixa de FPS, GPU e resumo da sessão).

use super::*;
#[cfg(target_os = "linux")]
use crate::linux::ilha::{deciding, is_fullscreen};

impl App {
    pub(super) fn check_fullscreen(&mut self) {
        let fs = is_fullscreen(self.hwnd, self.shadow_hwnd);
        let rule = foreground_app_hidden(&self.cfg.hide_for_apps);
        // vídeo em tela cheia: nem faixa nem some; fica o rostinho
        let video = self.cfg.video_face && fs && !rule && foreground_app_hidden(&self.cfg.video_apps);
        if video != self.video {
            self.video = video;
            log(if video { "tela cheia: vídeo (só o rostinho)" } else { "tela cheia: saiu do vídeo" });
            if video {
                self.stop_marquee();
                self.animate_to(0.0);
            }
            self.paint();
        }
        // trabalho (DaVinci, acesso remoto...): tela cheia mas a ilha fica normal, sem faixa nem sumir
        let not_game = fs && !rule && foreground_app_hidden(&self.cfg.not_game_apps);
        let full = self.cfg.hide_in_fullscreen && fs && !video && !not_game;
        let strip = full && !rule && self.cfg.fullscreen_mode == config::FullscreenMode::Strip;
        if strip {
            self.enter_game();
        } else {
            self.exit_game();
        }
        let hide = (full && !strip) || rule;
        if hide != self.hidden {
            self.hidden = hide;
            if hide {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                    let _ = ShowWindow(self.shadow_hwnd, SW_HIDE);
                }
            } else {
                show_windows(self.hwnd, self.shadow_hwnd);
            }
        }
    }

    // ---------- modo jogo (faixa de FPS) ----------

    fn enter_game(&mut self) {
        let pid = unsafe {
            let mut pid = 0u32;
            GetWindowThreadProcessId(deciding(), Some(&mut pid));
            pid
        };
        if self.game.as_ref().is_some_and(|g| g.pid == pid) {
            return;
        }
        // desliga a sessão antiga antes (se trocou de jogo): as duas têm o mesmo nome, e
        // fechar a antiga depois de abrir a nova derrubava a nova
        self.game = None;
        let (fps, msg) = match fps::Fps::start() {
            Ok(f) => (Some(f), None),
            Err(e) => (None, e.aviso().map(|m| {
                log(&format!("FPS: a leitura não abriu: {e:?}"));
                (m, Instant::now() + std::time::Duration::from_secs(8))
            })),
        };
        let nvml = gputemp::Gpu::open();
        let gpu_temp = nvml.as_ref().and_then(|n| n.temp());
        let cpu = cputemp::Cpu::open();
        let cpu_temp = cpu.temp();
        let name = foreground_exe(pid).map(|n| game_name(&n)).unwrap_or_default();
        self.game = Some(Game { pid, fps, nvml, gpu_temp, cpu, cpu_temp, gpu_util: None, vram: None, ping: Some(ping::Ping::start(pid)), voice: None, msg, ticks: 0, name, started: Instant::now(), fps_sum: 0.0, fps_n: 0, low_sum: 0.0, low_n: 0 });
        unsafe {
            // o clique passa direto para o jogo
            #[cfg(windows)]
            {
                let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex | WS_EX_TRANSPARENT.0 as isize);
            }
            SetTimer(self.hwnd, T_GAME, 250, None);
        }
        self.sampler.sample();
        self.paint();
    }

    fn exit_game(&mut self) {
        let Some(g) = self.game.take() else { return };
        let summary = self.cfg.game_summary.then(|| session_text(&g.name, g.started.elapsed().as_secs(), g.fps_avg(), g.low_avg())).flatten();
        unsafe {
            let _ = KillTimer(self.hwnd, T_GAME);
            #[cfg(windows)]
            {
                let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, ex & !(WS_EX_TRANSPARENT.0 as isize));
            }
        }
        self.paint();
        drop(g);
        if let Some((title, sub)) = summary {
            log(&format!("sessão de jogo: {title} · {sub}"));
            self.show_notice(ui::G_GAME, title, sub, Tab::Controls);
        }
    }

    /// 4× por segundo: quem fala no Discord; 1× por segundo: CPU, GPU, FPS.
    pub(super) fn game_tick(&mut self) {
        let in_call = self.in_use.mic.iter().any(|a| a.to_lowercase().contains("discord"));
        let voice = if in_call { Some(self.audio.as_ref().and_then(|a| a.app_peak("Discord")).is_some_and(|p| p > 0.015)) } else { None };
        let Some(g) = self.game.as_mut() else { return };
        g.ticks += 1;
        let mut dirty = g.voice != voice;
        g.voice = voice;
        if g.msg.as_ref().is_some_and(|(_, until)| Instant::now() >= *until) {
            g.msg = None;
            dirty = true;
        }
        // gráfico dos quadros: redesenha a cada passo (4x por segundo)
        if self.cfg.strip_graph && g.fps.is_some() {
            dirty = true;
        }
        if g.ticks % 4 == 0 {
            // para o resumo da sessão
            if let Some(st) = g.fps.as_ref().and_then(|f| f.stats(g.pid, 0)) {
                g.fps_sum += st.fps as f64;
                g.fps_n += 1;
                if let Some(l) = st.low1 {
                    g.low_sum += l as f64;
                    g.low_n += 1;
                }
            }
            g.gpu_temp = g.nvml.as_ref().and_then(|n| n.temp());
            g.cpu_temp = g.cpu.temp();
            g.gpu_util = g.nvml.as_ref().and_then(|n| n.util());
            g.vram = if self.cfg.strip_vram { g.nvml.as_ref().and_then(|n| n.vram()) } else { None };
            self.sampler.sample();
            dirty = true;
        }
        if dirty {
            self.paint();
        }
    }
}

/// Regra por app: o programa da janela da frente está na lista `hide_for_apps`?
fn foreground_app_hidden(list: &str) -> bool {
    let names: Vec<String> = list.split([',', ';', ' ']).map(|n| n.trim().trim_end_matches(".exe").to_lowercase()).filter(|n| !n.is_empty()).collect();
    if names.is_empty() {
        return false;
    }
    unsafe {
        let fg = deciding();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        let Some(exe) = foreground_exe(pid) else { return false };
        names.iter().any(|n| *n == exe)
    }
}

#[cfg(windows)]
fn is_fullscreen(own: HWND, shadow: HWND) -> bool {
    unsafe {
        // a tela do recorte (Win+Shift+S) cobre tudo, mas não é jogo; e janela
        // escondida ou "cloaked" que ficou com o foco também não conta
        let fg = deciding();
        if !fg.0.is_null() && fg != own && fg != shadow && !counts_as_fullscreen(fg) {
            return false;
        }
        if let Ok(st) = SHQueryUserNotificationState() {
            if st == QUNS_RUNNING_D3D_FULL_SCREEN || st == QUNS_PRESENTATION_MODE {
                return true;
            }
        }
        if fg.0.is_null() || fg == own || fg == shadow {
            return false;
        }
        let mut cls = [0u16; 64];
        let n = GetClassNameW(fg, &mut cls) as usize;
        let cls = String::from_utf16_lossy(&cls[..n]);
        if matches!(cls.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return false;
        }
        // maximizada com a barra do Windows escondida cobre a tela toda, mas tem barra de título;
        // tela cheia de verdade (vídeo, jogo sem borda) não tem
        if GetWindowLongW(fg, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0 {
            return false;
        }
        let mut wr = RECT::default();
        if GetWindowRect(fg, &mut wr).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if mon != primary {
            return false;
        }
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let m = mi.rcMonitor;
        wr.left <= m.left && wr.top <= m.top && wr.right >= m.right && wr.bottom >= m.bottom
    }
}

#[cfg(windows)]
/// `false` para janelas que nunca são jogo/vídeo: o recorte de tela e janelas
/// que não estão visíveis de verdade.
fn counts_as_fullscreen(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = windows::Win32::Graphics::Dwm::DwmGetWindowAttribute(h, windows::Win32::Graphics::Dwm::DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut _, 4);
        if cloaked != 0 {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, Some(&mut pid));
        !foreground_exe(pid).is_some_and(|e| is_snip_tool(&e))
    }
}

#[cfg(windows)]
fn is_snip_tool(exe: &str) -> bool {
    matches!(exe, "screenclippinghost" | "snippingtool" | "screensketch")
}

impl Game {
    fn fps_avg(&self) -> Option<f32> {
        (self.fps_n > 0).then(|| (self.fps_sum / self.fps_n as f64) as f32)
    }
    fn low_avg(&self) -> Option<f32> {
        (self.low_n > 0).then(|| (self.low_sum / self.low_n as f64) as f32)
    }
}

/// "timberborn" → "Timberborn"; "cs2" → "Cs2".
fn game_name(exe: &str) -> String {
    let mut c = exe.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Resumo ao sair do jogo; sessões curtas (menos de 2 min) não contam.
pub(super) fn session_text(name: &str, secs: u64, fps: Option<f32>, low: Option<f32>) -> Option<(String, String)> {
    if secs < 120 {
        return None;
    }
    let mins = secs / 60;
    let took = if mins >= 60 { format!("{} h {:02} min", mins / 60, mins % 60) } else { format!("{mins} min") };
    let title = if name.is_empty() { format!("Sessão de jogo: {took}") } else { format!("{name}: {took}") };
    let sub = match (fps, low) {
        (Some(f), Some(l)) => format!("Média {f:.0} FPS · 1% low {l:.0}"),
        (Some(f), None) => format!("Média {f:.0} FPS"),
        _ => "Bom jogo!".to_string(),
    };
    Some((title, sub))
}

#[cfg(windows)]
/// A janela que manda na tela principal (onde a ilha fica): a da frente se estiver nela; senão a
/// de cima dela. Clicar na outra tela não tira o vídeo/jogo em tela cheia desta.
fn deciding() -> HWND {
    unsafe {
        let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(primary, &mut mi);
        crate::dock_win::deciding_window(&mi.rcMonitor)
    }
}
