//! Busca nas subpastas (uma thread entrega lotes), filtro e ordem da lista.

use super::*;

impl Explorer {
    // ---------- busca nas subpastas ----------

    pub(super) fn start_deep(&mut self) {
        let q = self.search.trim().to_lowercase();
        let Some(root) = self.path.clone() else { return };
        if q.is_empty() {
            return;
        }
        self.stop_deep();
        self.watch_gen += 1;
        let gen = self.watch_gen;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let inbox = std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), 0usize, false)));
        let (c2, i2, roots) = (cancel.clone(), inbox.clone(), self.onedrive_roots.clone());
        let (avisa, q2) = (self.avisador(), q.clone());
        let _ = std::thread::Builder::new().name("explorer-search".into()).spawn(move || {
            use std::sync::atomic::Ordering;
            let mut stack = vec![root];
            let mut found = 0usize;
            let mut last_post = std::time::Instant::now();
            let mut batch: Vec<Entry> = Vec::new();
            let mut scanned = 0usize;
            while let Some(dir) = stack.pop() {
                if c2.load(Ordering::Relaxed) {
                    return;
                }
                scanned += 1;
                if let Ok(list) = fs::list(&dir, &roots) {
                    for e in list {
                        // não segue atalhos de pasta (junções) para não andar em círculo
                        if e.is_dir && e.attrs & 0x400 == 0 {
                            stack.push(e.path.clone());
                        }
                        if e.name.to_lowercase().contains(&q2) && found < 5000 {
                            found += 1;
                            batch.push(e);
                        }
                    }
                }
                if last_post.elapsed().as_millis() > 120 {
                    let mut g = i2.lock().unwrap();
                    g.0.append(&mut batch);
                    g.1 = scanned;
                    drop(g);
                    avisa(WM_SEARCH, gen as usize);
                    last_post = std::time::Instant::now();
                }
            }
            let mut g = i2.lock().unwrap();
            g.0.append(&mut batch);
            g.1 = scanned;
            g.2 = true;
            drop(g);
            avisa(WM_SEARCH, gen as usize);
        });
        self.all.clear();
        self.clear_sel();
        self.scroll = 0.0;
        self.close_preview();
        self.deep = Some(Deep { query: q, gen, cancel, inbox, scanned: 0, done: false, label: None });
        self.resort();
        self.invalidate();
    }

    pub(super) fn stop_deep(&mut self) {
        if let Some(d) = self.deep.take() {
            d.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// Sai da busca nas subpastas e volta para a pasta.
    pub(super) fn end_deep(&mut self) {
        if self.deep.is_some() {
            self.stop_deep();
            self.refresh();
        }
    }

    pub(super) fn deep_arrived(&mut self, gen: u64) {
        let Some(d) = self.deep.as_mut().filter(|d| d.gen == gen) else { return };
        let (mut new, scanned, done) = {
            let mut g = d.inbox.lock().unwrap();
            (std::mem::take(&mut g.0), g.1, g.2)
        };
        d.scanned = scanned;
        d.done = done;
        let focus = self.focused().map(|e| e.path.clone());
        self.all.append(&mut new);
        self.resort();
        self.sel = focus.and_then(|f| self.view.iter().position(|&k| self.all[k].path == f));
        self.invalidate();
    }

    pub(super) fn type_of(&mut self, k: usize) -> String {
        let e = &self.all[k];
        if e.is_dir {
            return "Pasta de arquivos".into();
        }
        if let Some(t) = self.types.get(&e.ext) {
            return t.clone();
        }
        #[cfg(target_os = "linux")]
        let ty = shell::nome_do_tipo(&e.path);
        #[cfg(windows)]
        let (icon, ty) = shell::icon_and_type(&e.path, false, false);
        #[cfg(windows)]
        if let Some(h) = icon {
            let key = format!("e:{}", e.ext);
            if !self.r.has_image(&key) {
                self.r.add_hicon(&key, h);
            }
            shell::destroy_icon(h);
        }
        let ty = if ty.is_empty() { format!("Arquivo {}", e.ext.to_uppercase()) } else { ty };
        self.types.insert(e.ext.clone(), ty.clone());
        ty
    }

    pub(super) fn resort(&mut self) {
        if self.sort == SortKey::Type {
            for k in 0..self.all.len() {
                let _ = self.type_of(k);
            }
        }
        let types = &self.types;
        let ty = |e: &Entry| if e.is_dir { String::new() } else { types.get(&e.ext).cloned().unwrap_or_default() };
        fs::sort(&mut self.all, self.sort, self.desc, &ty);
        // mesmo corte do início da busca nas subpastas (start_deep), senão a lista esvazia
        let q = self.search.trim().to_lowercase();
        self.view = (0..self.all.len()).filter(|&k| (self.show_hidden || !self.all[k].hidden()) && (q.is_empty() || self.all[k].name.to_lowercase().contains(&q))).collect();
        self.groups.clear();
        if self.sort == SortKey::Modified && self.path.is_some() {
            let st = crate::platform::local_time();
            let today = (st.wYear as i32, st.wMonth as u32, st.wDay as u32);
            for (i, &k) in self.view.iter().enumerate() {
                let g = fs::local_ymd(self.all[k].modified).map(|d| fs::date_group(d, today)).unwrap_or_else(|| "Sem data".into());
                if self.groups.last().is_none_or(|(_, l)| *l != g) {
                    self.groups.push((i, g));
                }
            }
        }
        let n = self.view.len();
        self.multi.retain(|&i| i < n);
        self.anchor = self.anchor.filter(|&a| a < n); // senão o shift+clique usa índice fora da lista
        if self.sel.is_some_and(|s| s >= n) {
            self.sel = None;
        }
    }
}
