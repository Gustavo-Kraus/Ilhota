//! Prateleira de arquivos e a dock: downloads e cópias em andamento.

use super::*;

/// Pasta Downloads (guardada na primeira vez).
fn downloads_dir() -> Option<std::path::PathBuf> {
    static DIR: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| explorer::fs::known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads)).clone()
}

impl App {
    // ---------- prateleira ----------

    pub(super) fn shelf_view(&mut self) -> Vec<ui::ShelfItem> {
        if self.tab != Tab::Shelf || self.open.value <= 0.0 {
            return self.shelf_items.iter().map(|_| ui::ShelfItem { name: String::new(), key: String::new() }).collect();
        }
        let mut out = Vec::with_capacity(self.shelf_items.len());
        for p in &self.shelf_items {
            let key = format!("shelf:{}", p.display());
            if !self.r.has_image(&key) {
                let (icon, _) = explorer::shell::icon_and_type(p, p.is_dir(), true);
                if let Some(h) = icon {
                    self.r.add_hicon(&key, h);
                    explorer::shell::destroy_icon(h);
                }
            }
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.display().to_string());
            out.push(ui::ShelfItem { name, key });
        }
        out
    }

    pub(super) fn shelf_msg(&mut self, wp: usize) {
        if !self.cfg.shelf || self.hidden || self.game.is_some() {
            return;
        }
        match wp {
            1 => {
                self.shelf_hover = true;
                if !self.settings_open() {
                    self.tab = Tab::Shelf;
                    self.tab_hint = None;
                    unsafe {
                        let _ = KillTimer(self.hwnd, T_LEAVE);
                    }
                    self.animate_to(1.0);
                }
            }
            2 => {
                let new = shelf::take_dropped();
                log(&format!("prateleira: +{} item(ns)", new.len()));
                shelf::merge(&mut self.shelf_items, new);
                shelf::save(&self.shelf_items);
                self.shelf_hover = false;
                self.mouse_leave();
            }
            _ => {
                self.shelf_hover = false;
                self.mouse_leave();
            }
        }
        if !self.animating() {
            self.paint();
        }
    }

    pub(super) fn shelf_paths(&self, act: ui::Action) -> Vec<std::path::PathBuf> {
        match act {
            ui::Action::ShelfOpen(i) => self.shelf_items.get(i as usize).cloned().into_iter().collect(),
            ui::Action::ShelfAll => self.shelf_items.clone(),
            _ => Vec::new(),
        }
    }

    /// Voltou do arrasto: tira o que foi movido para outro lugar.
    pub(super) fn after_shelf_drag(&mut self) {
        self.shelf_items.retain(|p| p.exists());
        shelf::save(&self.shelf_items);
        self.hovered = None;
        self.mouse_leave();
        if !self.animating() {
            self.paint();
        }
    }

    // ---------- downloads e cópias ----------

    /// Manda para a dock: notificações por app e barras de progresso.
    pub(super) fn push_dock(&self) {
        if !self.cfg.dock {
            return;
        }
        let mut badges: Vec<(String, u32)> = Vec::new();
        for n in self.sys_state.notifs.iter().filter(|n| !n.app.is_empty()) {
            match badges.iter_mut().find(|b| b.0 == n.app) {
                Some(b) => b.1 += 1,
                None => badges.push((n.app.clone(), 1)),
            }
        }
        let mut progress: Vec<(Vec<String>, Option<f32>)> = Vec::new();
        for t in &self.transfers {
            if t.copy {
                progress.push((vec!["explorer".into()], t.pct));
            } else {
                let mut who: Vec<String> = downloads_dir().map(|d| dock_win::folder_key(&d)).into_iter().collect();
                who.extend(dock_win::BROWSERS.iter().map(|b| b.to_string()));
                progress.push((who, t.pct));
            }
        }
        for a in &self.act_list {
            let who = if a.id.starts_with("steam-") {
                "steam"
            } else if a.id.starts_with("epic-") {
                "epicgameslauncher"
            } else {
                continue;
            };
            progress.push((vec![who.into()], a.progress));
        }
        dock_win::set_status(dock_win::Status { badges, progress, cam: self.in_use.cam.clone(), mic: self.in_use.mic.clone() });
    }

    pub(super) fn poll_transfers(&mut self) {
        if !self.cfg.transfers {
            unsafe {
                let _ = KillTimer(self.hwnd, T_TRANSFER);
            }
            if !self.transfers.is_empty() {
                self.transfers.clear();
                self.update_claude();
            }
            return;
        }
        let (list, done) = self.transfer_w.poll();
        let changed = list.len() != self.transfers.len() || list.iter().zip(&self.transfers).any(|(a, b)| a.key != b.key || a.bytes != b.bytes || a.pct != b.pct);
        for t in list.iter().filter(|t| !self.transfers.iter().any(|o| o.key == t.key)) {
            log(&format!("transferência: começou {}", t.name));
        }
        self.transfers = list;
        for d in done {
            match &d {
                transfer::Finished::Download(p) => {
                    log(&format!("transferência: download concluído {}", p.display()));
                    if let Some(dl) = downloads_dir() {
                        dock_win::nudge_download(&dl.display().to_string());
                    }
                }
                transfer::Finished::Copy => log("transferência: cópia concluída"),
            }
            if !self.cfg.notice_transfers {
                continue;
            }
            match d {
                transfer::Finished::Download(path) => {
                    if self.cfg.downloads_to_shelf && path.exists() {
                        shelf::merge(&mut self.shelf_items, vec![path.clone()]);
                        shelf::save(&self.shelf_items);
                    }
                    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    self.show_notice(ui::G_DOWNLOAD, "Download concluído".into(), format!("{name} · clique para abrir"), Tab::Media);
                    self.notice_open = Some(path.display().to_string());
                }
                transfer::Finished::Copy => self.show_notice(ui::G_COPY, "Cópia concluída".into(), String::new(), Tab::Media),
            }
        }
        unsafe {
            if self.transfers.is_empty() {
                let _ = KillTimer(self.hwnd, T_TRANSFER);
            } else {
                SetTimer(self.hwnd, T_TRANSFER, 700, None);
            }
        }
        if changed {
            self.update_claude();
            self.push_dock();
        }
    }
}
