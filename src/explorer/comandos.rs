//! Comandos do shell sobre os arquivos: verbos, renomear (um ou em lote),
//! marcadores, cesta e as ações do menu de contexto.

use super::*;

impl Explorer {
    // ---------- comandos do shell ----------

    pub(super) fn verb(&mut self, verb: &str, on_selection: bool) {
        let Some(folder) = self.path.clone() else { return };
        let items: Vec<PathBuf> = if on_selection {
            let v = self.selected_paths();
            if v.is_empty() {
                return;
            }
            v
        } else {
            Vec::new()
        };
        if shell::invoke_verb(self.hwnd, &folder, &items, verb) {
            unsafe { SetTimer(self.hwnd, T_REFRESH, 300, None) };
        }
    }

    pub(super) fn begin_rename(&mut self) {
        let Some(i) = self.sel else { return };
        let Some(e) = self.focused().cloned() else { return };
        self.set_single(i);
        self.text = e.name.clone();
        // cursor antes da extensão (como o Windows)
        self.caret = if e.is_dir { self.text.chars().count() } else { e.name.rfind('.').filter(|p| *p > 0).map(|p| e.name[..p].chars().count()).unwrap_or(self.text.chars().count()) };
        self.edit = Some(Edit::Rename(i));
        self.invalidate();
    }

    pub(super) fn commit_rename(&mut self) {
        let Some(Edit::Rename(i)) = self.edit.take() else { return };
        let new = self.text.trim().to_string();
        let Some(&k) = self.view.get(i) else { return };
        let e = self.all[k].clone();
        if new.is_empty() || new == e.name {
            self.invalidate();
            return;
        }
        match shell::rename(self.hwnd, &e.path, &new) {
            Ok(()) => {
                self.offer_undo(format!("\"{}\" virou \"{new}\"", e.name), UndoOp::Renamed(vec![(e.path.with_file_name(&new), e.path.clone())]));
                self.refresh();
                if let Some(i) = self.view.iter().position(|&k| self.all[k].name == new) {
                    self.set_single(i);
                }
            }
            Err(msg) => self.error = Some(msg),
        }
        self.invalidate();
    }

    /// Lista o que tem o marcador `c` (como uma busca: Esc ou digitar volta à pasta).
    pub(super) fn show_tag(&mut self, c: u8) {
        let name = batch::TAGS[c as usize].0.to_lowercase();
        self.show_list(batch::tagged(c), format!("com o marcador {name}"), name);
    }

    pub(super) fn show_basket(&mut self) {
        self.show_list(basket(), "na cesta (escolha uma pasta e use \"Mover para cá\")".into(), "cesta".into());
    }

    pub(super) fn basket_drop(&mut self, mv: bool) {
        let Some(dest) = self.path.clone() else { return };
        let items: Vec<PathBuf> = basket().into_iter().filter(|p| p.parent() != Some(dest.as_path())).collect();
        if items.is_empty() {
            return;
        }
        self.paste_files(&items, &dest, mv);
        if mv {
            basket_remove(&items);
        } else {
            basket_clear();
        }
        self.refresh_caches();
        self.invalidate();
    }

    /// Mostra estes arquivos (de pastas quaisquer) como uma lista à parte;
    /// `what` completa a barra de status ("12 itens {what}").
    pub(super) fn show_list(&mut self, paths: Vec<PathBuf>, what: String, query: String) {
        if self.path.is_none() {
            let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
            self.navigate(home, true);
        }
        self.stop_deep();
        let mut entries: Vec<Entry> = Vec::new();
        let mut by_dir: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        for p in paths {
            if let Some(d) = p.parent() {
                by_dir.entry(d.to_path_buf()).or_default().push(p);
            }
        }
        for (dir, want) in by_dir {
            if let Ok(list) = fs::list(&dir, &self.onedrive_roots) {
                entries.extend(list.into_iter().filter(|e| want.iter().any(|w| w.to_string_lossy().eq_ignore_ascii_case(&e.path.to_string_lossy()))));
            }
        }
        self.watch_gen += 1;
        self.deep = Some(Deep {
            query,
            gen: self.watch_gen,
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            inbox: std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), 0, true))),
            scanned: 0,
            done: true,
            label: Some(what),
        });
        self.search.clear();
        self.all = entries;
        self.clear_sel();
        self.scroll = 0.0;
        self.close_preview();
        self.resort();
        self.invalidate();
    }

    /// Começa a renomear os selecionados em lote (o nome vai na barra de endereço).
    fn begin_batch(&mut self) {
        let items = self.selected_paths();
        if items.len() < 2 {
            return;
        }
        self.text = items[0].file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        self.caret = self.text.chars().count();
        self.edit = Some(Edit::Batch);
        self.invalidate();
    }

    pub(super) fn commit_batch(&mut self) {
        self.edit = None;
        let mut items = self.selected_paths();
        items.sort_by(|a, b| fs::natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
        match batch::batch_rename(&items, &self.text) {
            Ok(done) => {
                self.error = None;
                crate::log(&format!("explorador: {} itens renomeados em lote", done.len()));
                let n = done.len();
                self.offer_undo(format!("{} renomeados", plural(n, "item", "itens")), UndoOp::Renamed(done.into_iter().map(|(a, b)| (b, a)).collect()));
            }
            Err(e) => self.error = Some(e),
        }
        self.refresh();
    }

    /// Nossos itens do clique direito.
    pub(super) fn menu_extras(&self, items: &[PathBuf]) -> Vec<shell::MenuExtra> {
        use shell::{MenuExtra, EXTRA_FIRST};
        let mut v = Vec::new();
        if items.is_empty() {
            return v;
        }
        let mut tags: Vec<(u32, String)> = batch::TAGS.iter().enumerate().map(|(k, (n, _))| (EXTRA_FIRST + k as u32, format!("●  {n}"))).collect();
        if items.iter().any(|p| batch::tag_of(p).is_some()) {
            tags.push((EXTRA_FIRST + 9, "Sem marcador".into()));
        }
        v.push(MenuExtra::Sub("Marcador".into(), tags));
        let b = basket();
        if items.iter().all(|p| b.contains(p)) {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x41, "Tirar da cesta".into()));
        } else {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x40, "Pôr na cesta (Ctrl+B)".into()));
        }
        if let Some(label) = pin_label(items, &self.pinned_quick) {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x50, label.into()));
        }
        if items.len() >= 2 {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x10, format!("Renomear {} itens em lote…", items.len())));
        }
        if items.len() == 1 && batch::is_zip(&items[0]) {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x12, "Extrair aqui".into()));
        } else {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x11, "Compactar em .zip".into()));
        }
        if items.iter().all(|p| p.is_file()) {
            for (k, (_, name)) in phones().iter().take(4).enumerate() {
                v.push(MenuExtra::Item(EXTRA_FIRST + 0x30 + k as u32, format!("Enviar para {name}")));
            }
        }
        if items.iter().any(|p| batch::is_image(p)) {
            v.push(MenuExtra::Sub("Converter imagem".into(), vec![(EXTRA_FIRST + 0x20, "Para PNG".into()), (EXTRA_FIRST + 0x21, "Para JPG".into())]));
        }
        v
    }

    pub(super) fn menu_action(&mut self, id: u32, folder: &Path, items: &[PathBuf]) {
        let k = id - shell::EXTRA_FIRST;
        match k {
            0..=5 => batch::set_tag(items, Some(k as u8)),
            9 => batch::set_tag(items, None),
            0x10 => {
                self.begin_batch();
                return;
            }
            0x11 => match batch::zip(folder, items) {
                Ok(z) => {
                    crate::log(&format!("explorador: compactado em {}", z.display()));
                    let name = z.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    self.offer_undo(format!("Criado {name}"), UndoOp::Created(vec![z]));
                }
                Err(e) => self.error = Some(format!("Não deu para compactar: {e}")),
            },
            0x12 => match batch::unzip(&items[0]) {
                Ok(d) => {
                    crate::log(&format!("explorador: extraído em {}", d.display()));
                    self.offer_undo("Extraído".into(), UndoOp::Created(vec![d]));
                }
                Err(e) => self.error = Some(format!("Não deu para extrair: {e}")),
            },
            0x40 => {
                basket_add(items);
                self.refresh_caches();
                self.invalidate();
                return;
            }
            0x41 => {
                basket_remove(items);
                self.refresh_caches();
                if self.deep.as_ref().is_some_and(|d| d.query == "cesta") {
                    self.show_basket();
                }
                self.invalidate();
                return;
            }
            0x50 => {
                let pin = !self.pinned_quick.contains(&items[0]);
                if shell::pin_quick(self.hwnd, &items[0], pin) {
                    crate::log(&format!("explorador: {} {}", if pin { "fixada no Acesso rápido" } else { "desafixada do Acesso rápido" }, items[0].display()));
                    // mostra já; a leitura do Windows confirma logo depois
                    if pin {
                        self.pinned_quick.push(items[0].clone());
                    } else {
                        self.pinned_quick.retain(|p| *p != items[0]);
                    }
                    self.quick_loading = false;
                    self.load_quick_async();
                } else {
                    self.error = Some(if pin { "Não deu para fixar no Acesso rápido".into() } else { "Não deu para desafixar do Acesso rápido".into() });
                }
                self.rebuild_side();
                self.invalidate();
                return;
            }
            0x30..=0x33 => {
                let list = phones();
                let h = PHONE.lock().ok().and_then(|p| p.clone());
                if let (Some((id, name)), Some(h)) = (list.get((k - 0x30) as usize), h) {
                    for p in items {
                        h.send(crate::phone::Cmd::Share { device: id.clone(), path: p.clone() });
                    }
                    let what = if items.len() == 1 { items[0].file_name().map(|n| format!("\"{}\"", n.to_string_lossy())).unwrap_or_default() } else { plural(items.len(), "arquivo", "arquivos") };
                    self.offer_undo(format!("Enviando {what} para {name}…"), UndoOp::Info);
                }
                return;
            }
            0x20 | 0x21 => {
                let mut bad = None;
                for p in items.iter().filter(|p| batch::is_image(p)) {
                    if let Err(e) = batch::convert_image(p, k == 0x20) {
                        bad = Some(e);
                    }
                }
                self.error = bad;
            }
            _ => {}
        }
        self.rebuild_side();
        self.refresh();
    }
}

/// Texto do item de fixar no menu: só para uma pasta (não um disco).
fn pin_label(items: &[PathBuf], pinned: &[PathBuf]) -> Option<&'static str> {
    let [p] = items else { return None };
    if p.parent().is_none() || !p.is_dir() {
        return None;
    }
    Some(if pinned.contains(p) { "Desafixar do Acesso rápido" } else { "Fixar no Acesso rápido" })
}

#[cfg(test)]
mod testes_fixar {
    use super::*;

    #[test]
    fn rotulo_de_fixar() {
        let dir = std::env::temp_dir();
        let file = std::env::current_exe().unwrap();
        assert_eq!(pin_label(&[dir.clone()], &[]), Some("Fixar no Acesso rápido"));
        assert_eq!(pin_label(&[dir.clone()], &[dir.clone()]), Some("Desafixar do Acesso rápido"));
        assert_eq!(pin_label(&[file], &[]), None);
        assert_eq!(pin_label(&[dir.clone(), dir.clone()], &[]), None);
        assert_eq!(pin_label(&[PathBuf::from("C:\\")], &[]), None);
        assert_eq!(pin_label(&[], &[]), None);
    }
}
