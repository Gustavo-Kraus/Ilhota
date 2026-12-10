//! Abas e navegação do explorador: trocar de aba e de pasta, voltar/avançar/subir,
//! barra de endereço, botões da janela, ordenar e reler a pasta.

use super::*;
use super::janela::caption_ht;
use std::collections::HashSet;

impl Explorer {
    // ---------- abas ----------

    pub(super) fn save_tab(&mut self) {
        let focus = self.focused().map(|e| e.path.clone());
        self.tabs[self.active] = TabState { path: self.path.clone(), back: self.back.clone(), fwd: self.fwd.clone(), scroll: self.scroll, focus };
    }

    pub(super) fn switch_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.save_tab();
        self.active = i;
        let t = self.tabs[i].clone();
        self.back = t.back;
        self.fwd = t.fwd;
        self.navigate(t.path, false);
        self.restaura_foco(t.focus);
        self.scroll = t.scroll.min(self.max_scroll());
        self.invalidate();
    }

    /// Seleciona de volta o item que estava em foco quando a aba foi deixada.
    fn restaura_foco(&mut self, focus: Option<PathBuf>) {
        if let Some(f) = focus {
            if let Some(i) = self.view.iter().position(|&k| self.all[k].path == f) {
                self.set_single(i);
            }
        }
    }

    pub(super) fn new_tab(&mut self, path: Option<PathBuf>) {
        self.save_tab();
        self.tabs.push(TabState { path, ..Default::default() });
        let n = self.tabs.len() - 1;
        self.active = n; // sem salvar de novo: a aba nova ainda está vazia
        self.back.clear();
        self.fwd.clear();
        let p = self.tabs[n].path.clone();
        self.navigate(p, false);
    }

    pub(super) fn close_tab(&mut self, i: usize) {
        if self.tabs.len() <= 1 {
            unsafe {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            return;
        }
        self.save_tab();
        self.tabs.remove(i);
        let next = if i < self.active || self.active >= self.tabs.len() { self.active.saturating_sub(1) } else { self.active };
        self.active = next.min(self.tabs.len() - 1);
        let t = self.tabs[self.active].clone();
        self.back = t.back;
        self.fwd = t.fwd;
        self.navigate(t.path, false);
        self.restaura_foco(t.focus);
        self.scroll = t.scroll.min(self.max_scroll());
    }

    pub(super) fn tab_title(t: &Option<PathBuf>) -> String {
        match t {
            Some(p) => shell::display_name(p),
            None => "Este Computador".into(),
        }
    }

    // ---------- navegação ----------

    /// Partes do caminho para a barra de endereço: (nome, pasta). Pasta do
    /// usuário e OneDrive aparecem pelo nome (como no Explorer).
    pub(super) fn crumbs(&self) -> Vec<(String, Option<PathBuf>)> {
        let Some(p) = &self.path else { return vec![("Este Computador".into(), None)] };
        if fs::is_shell(p) {
            // celular: sobe pelo shell até o aparelho (ex.: Este Computador › Sony › DCIM)
            let mut partes = Vec::new();
            let mut cur = Some(p.clone());
            while let Some(c) = cur.filter(|_| partes.len() < 32) {
                partes.push((fs::shell_name(&c), Some(c.clone())));
                cur = fs::shell_parent(&c);
            }
            let mut out = vec![("Este Computador".into(), None)];
            out.extend(partes.into_iter().rev());
            return out;
        }
        let mut out: Vec<(String, Option<PathBuf>)> = Vec::new();
        let mut rest: Option<(PathBuf, &Path)> = None;
        for (label, root) in &self.side_od {
            if let Ok(rel) = p.strip_prefix(root) {
                out.push((label.clone(), Some(root.clone())));
                rest = Some((root.clone(), rel));
                break;
            }
        }
        if rest.is_none() {
            if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
                if let Ok(rel) = p.strip_prefix(&home) {
                    let name = home.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Usuário".into());
                    out.push((name, Some(home.clone())));
                    rest = Some((home.clone(), rel));
                }
            }
        }
        match rest {
            Some((mut cur, rel)) => {
                for c in rel.iter() {
                    cur = cur.join(c);
                    out.push((shell::display_name(&cur), Some(cur.clone())));
                }
            }
            None => {
                let mut cur = PathBuf::new();
                for c in p.components() {
                    cur.push(c.as_os_str());
                    let t = c.as_os_str().to_string_lossy().trim_end_matches('\\').to_string();
                    if t.is_empty() {
                        continue;
                    }
                    let mut at = cur.clone();
                    if t.ends_with(':') {
                        at = PathBuf::from(format!("{t}\\"));
                    }
                    out.push((shell::display_name(&at), Some(at)));
                }
            }
        }
        out
    }

    /// Para o WM_NCHITTEST (ponto na área do cliente): ver `caption_ht`.
    pub(super) fn nc_hit(&self, x: f32, y: f32, border: f32) -> u32 {
        let on_tab = matches!(self.hit(x, y), Some(Hit::Tab(_) | Hit::TabClose(_) | Hit::NewTab));
        caption_ht(x, y, self.r.width as f32, self.s, border, on_tab)
    }

    /// Mouse andou na área "não cliente": só o maximizar acende ali.
    pub(super) fn nc_hover(&mut self, over_max: bool) {
        let h = over_max.then_some(Hit::WinMax);
        if self.hover != h {
            self.hover = h;
            self.invalidate();
        }
    }

    /// O mouse saiu da área `nc` (não cliente) ou do cliente: apaga só o
    /// realce daquela área (as mensagens de saída chegam depois da entrada na outra).
    pub(super) fn leave(&mut self, nc: bool) {
        if self.hover.is_some() && (self.hover == Some(Hit::WinMax)) == nc {
            self.hover = None;
            self.invalidate();
        }
    }

    /// Apertou o maximizar (área não cliente): age ao soltar, como os outros.
    pub(super) fn press_max(&mut self) {
        self.win_press = Some(Hit::WinMax);
        self.hover = Some(Hit::WinMax);
        self.invalidate();
    }

    /// Minimizar, maximizar/restaurar ou fechar a janela.
    pub(super) fn win_action(&mut self, h: Hit) {
        unsafe {
            match h {
                Hit::WinMin => {
                    let _ = ShowWindow(self.hwnd, SW_MINIMIZE);
                }
                Hit::WinMax => {
                    let _ = ShowWindow(self.hwnd, if IsZoomed(self.hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                }
                Hit::WinClose => {
                    let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
                _ => return,
            }
        }
        // o botão mudou de lugar: o próximo movimento do mouse acende de novo
        self.hover = None;
        self.invalidate();
    }

    pub(super) fn sort_by(&mut self, key: SortKey, desc: bool) {
        self.sort = key;
        self.desc = desc;
        LAST_SORT.with(|m| *m.borrow_mut() = Some((self.sort, self.desc)));
        let keep: HashSet<PathBuf> = self.selected_paths().into_iter().collect();
        let focus = self.focused().map(|e| e.path.clone());
        self.resort();
        self.multi = self.view.iter().enumerate().filter(|(_, &k)| keep.contains(&self.all[k].path)).map(|(i, _)| i).collect();
        self.sel = focus.and_then(|p| self.view.iter().position(|&k| self.all[k].path == p));
        self.invalidate();
    }

    pub(super) fn navigate(&mut self, to: Option<PathBuf>, push: bool) {
        let to = to.map(|p| normalize(&p));
        let (list, err) = match &to {
            Some(p) => match fs::list(p, &self.onedrive_roots) {
                Ok(l) => (l, None),
                Err(e) => (Vec::new(), Some(e)),
            },
            None => (Vec::new(), None),
        };
        if err.is_some() && push {
            // não sai da pasta atual: só avisa
            self.error = err;
            self.invalidate();
            return; // a busca nas subpastas continua: nada mudou de pasta
        }
        self.stop_deep();
        self.look = false;
        if push && self.path != to {
            self.back.push(self.path.clone());
            self.fwd.clear();
        }
        self.path = to;
        self.all = list;
        self.error = err;
        if self.path.is_none() {
            self.drives = fs::drives();
        }
        self.search.clear();
        if matches!(self.edit, Some(Edit::Search) | Some(Edit::Rename(_))) {
            self.edit = None;
        }
        self.clear_sel();
        self.scroll = 0.0;
        self.r_clear_thumbs();
        self.icones.nova_geracao();
        self.resort();
        self.start_sizes();
        self.check_cleanup();
        self.watch();
        self.close_preview();
        LAST_PATH.with(|l| *l.borrow_mut() = self.path.clone());
        self.refresh_caches();
        if let Some(p) = &self.path {
            // dentro de celular não vai para "Recentes" (o caminho some quando o aparelho sai)
            if !fs::is_shell(p) {
                batch::remember_folder(p);
            }
            self.rebuild_side();
        }
        self.tabs[self.active].path = self.path.clone();
        self.set_title();
        self.invalidate();
    }

    fn set_title(&self) {
        let name = Self::tab_title(&self.path);
        unsafe {
            let _ = SetWindowTextW(self.hwnd, &HSTRING::from(format!("{name} · Explorador")));
        }
    }

    pub(super) fn go_back(&mut self) {
        if let Some(p) = self.back.pop() {
            self.fwd.push(self.path.clone());
            self.navigate(p, false);
        }
    }

    pub(super) fn go_fwd(&mut self) {
        if let Some(p) = self.fwd.pop() {
            self.back.push(self.path.clone());
            self.navigate(p, false);
        }
    }

    pub(super) fn go_up(&mut self) {
        let Some(cur) = self.path.clone() else { return };
        // dentro de celular o "pai" vem do shell (Path::parent não entende o caminho)
        let parent = if fs::is_shell(&cur) { fs::shell_parent(&cur) } else { cur.parent().map(|q| q.to_path_buf()) };
        match parent {
            Some(p) => {
                self.navigate(Some(p), true);
                // seleciona a pasta de onde viemos, como o Explorer
                if let Some(i) = self.view.iter().position(|&k| self.all[k].path == cur) {
                    self.set_single(i);
                }
            }
            None => self.navigate(None, true), // raiz do disco ou aparelho → Este Computador
        }
    }

    pub(super) fn refresh(&mut self) {
        self.refresh_caches();
        if self.deep.is_some() {
            // na busca nas subpastas a lista é de resultados: só tira o que foi apagado daqui
            self.all.retain(|e| fs::is_shell(&e.path) || e.path.exists());
            self.resort();
            self.invalidate();
            return;
        }
        let keep: HashSet<PathBuf> = self.selected_paths().into_iter().collect();
        let focus = self.focused().map(|e| e.path.clone());
        if let Some(p) = self.path.clone() {
            match fs::list(&p, &self.onedrive_roots) {
                Ok(l) => {
                    self.all = l;
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        } else {
            self.drives = fs::drives();
        }
        self.resort();
        self.multi = self.view.iter().enumerate().filter(|(_, &k)| keep.contains(&self.all[k].path)).map(|(i, _)| i).collect();
        self.sel = focus.and_then(|f| self.view.iter().position(|&k| self.all[k].path == f));
        if self.sel.is_none() {
            self.sel = self.multi.iter().next().copied();
        }
        self.start_sizes();
        self.check_cleanup();
        self.invalidate();
    }

    /// Na pasta Downloads: instaladores velhos e zips já extraídos.
    fn check_cleanup(&mut self) {
        self.cleanup = None;
        let Some(p) = &self.path else { return };
        if self.deep.is_some() || batch::cleanup_snoozed() {
            return;
        }
        let downloads = fs::known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads);
        if downloads.as_ref().is_none_or(|d| !d.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())) {
            return;
        }
        let list = batch::cleanup_candidates(&self.all, fs::now_ft());
        let bytes: u64 = list.iter().map(|e| e.size).sum();
        if list.len() >= 3 || bytes >= 300 << 20 {
            self.cleanup = Some((list.into_iter().map(|e| (e.path.clone(), e.size)).collect(), bytes));
        }
    }

    pub(super) fn cleanup_now(&mut self) {
        let Some((items, _)) = self.cleanup.take() else { return };
        let paths: Vec<PathBuf> = items.iter().map(|(p, _)| p.clone()).collect();
        match shell::recycle(self.hwnd, &paths) {
            Ok(sumidos) => {
                // só o que saiu de fato, com o tamanho dele (não o do lote inteiro)
                let gone: Vec<PathBuf> = paths.into_iter().filter(|p| !p.exists() && !sumidos.contains(p)).collect();
                let liberado: u64 = items.iter().filter(|(p, _)| gone.contains(p)).map(|(_, n)| n).sum();
                if !gone.is_empty() {
                    self.offer_undo(format!("{} foram para a Lixeira ({} liberados)", plural(gone.len(), "item", "itens"), fs::size_text(liberado)), UndoOp::Trashed(gone));
                }
            }
            Err(e) if e == "Cancelado" => {}
            Err(e) => self.error = Some(format!("Não deu para limpar: {e}")),
        }
        self.refresh();
    }

    /// Começa a somar as pastas da lista (as que aparecem primeiro, antes).
    fn start_sizes(&mut self) {
        // dentro de celular não há tamanho de pasta (cada uma seria lida pelo aparelho)
        let dirs: Vec<PathBuf> = if self.path.as_deref().is_none_or(fs::is_shell) || self.deep.is_some() {
            Vec::new()
        } else {
            self.view.iter().map(|&k| &self.all[k]).filter(|e| e.is_dir).map(|e| e.path.clone()).collect()
        };
        // mesma lista e a conta ainda rodando (a thread guarda uma cópia do Arc): não recomeça do zero
        let rodando = self.sizes_job.as_ref().is_some_and(|j| std::sync::Arc::strong_count(j) > 1);
        if rodando && self.sizes_dirs == dirs {
            return;
        }
        if let Some(c) = self.sizes_job.take() {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.sizes_dirs = dirs.clone();
        if dirs.is_empty() {
            return;
        }
        let hwnd = self.hwnd.0 as isize;
        self.sizes_job = Some(sizes::start(dirs, move || unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_SIZES, WPARAM(0), LPARAM(0));
        }));
    }
}

fn normalize(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if s.len() == 2 && s.ends_with(':') {
        return PathBuf::from(format!("{s}\\"));
    }
    p.to_path_buf()
}
