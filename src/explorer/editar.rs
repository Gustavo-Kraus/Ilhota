//! Excluir, colar (copiar/mover), pasta nova e a barra "Desfazer".

use super::*;

impl Explorer {
    // ---------- excluir, colar e desfazer ----------

    pub(super) fn offer_undo(&mut self, text: String, op: UndoOp) {
        self.undo = Some((text, op, std::time::Instant::now()));
        self.timer(T_UNDO, 500);
        self.invalidate();
    }

    /// Delete: vai para a Lixeira e dá para desfazer.
    #[cfg(windows)]
    pub(super) fn delete_selected(&mut self) {
        if self.path.as_deref().is_some_and(fs::is_shell) {
            return; // celular: exclusão seria definitiva, sem Desfazer
        }
        let items = self.selected_paths();
        if items.is_empty() {
            return;
        }
        match shell::recycle(self.hwnd, &items) {
            Ok(sumidos) => {
                if !sumidos.is_empty() {
                    self.error = Some(format!("Não encontrado: {}", sumidos.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")));
                }
                let still: Vec<PathBuf> = items.iter().filter(|p| !p.exists() && !sumidos.contains(p)).cloned().collect();
                if !still.is_empty() {
                    let text = if still.len() == 1 {
                        format!("\"{}\" foi para a Lixeira", still[0].file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())
                    } else {
                        format!("{} foram para a Lixeira", plural(still.len(), "item", "itens"))
                    };
                    self.offer_undo(text, UndoOp::Trashed(still));
                }
            }
            Err(e) if e == "Cancelado" => {}
            Err(e) => self.error = Some(format!("Não deu para excluir: {e}")),
        }
        self.refresh();
    }

    /// Ctrl+V: cola o que foi copiado/recortado (no Explorer também) e dá para desfazer.
    #[cfg(windows)]
    pub(super) fn paste(&mut self) {
        let Some(dest) = self.path.clone() else { return };
        if fs::is_shell(&dest) {
            return; // colar dentro do celular ainda não é suportado
        }
        let Some((files, mv)) = shell::clipboard_files(self.hwnd) else {
            self.verb("paste", false); // outra coisa (imagem, texto): o Windows decide
            return;
        };
        self.paste_files(&files, &dest, mv);
    }

    /// Devolve as origens que o shell de fato copiou/moveu (a cesta tira só essas).
    #[cfg(windows)]
    pub(super) fn paste_files(&mut self, files: &[PathBuf], dest: &Path, mv: bool) -> Vec<PathBuf> {
        let before: std::collections::HashSet<PathBuf> = pares::listing(dest).unwrap_or_default().into_iter().collect();
        // como eram as origens (para casar pelo conteúdo se o shell não contar nada)
        let mut srcs: Vec<pares::Src> = files.iter().filter_map(|f| pares::Src::new(f.clone())).collect();
        let t = shell::transfer(self.hwnd, files, dest, mv);
        if let Err(e) = &t.result {
            if e != "Cancelado" {
                self.error = Some(format!("Não deu para colar: {e}"));
            }
        }
        let feitos: Vec<PathBuf>;
        let outcome = if !t.done.is_empty() {
            feitos = t.done.iter().map(|(a, _)| a.clone()).collect();
            Some(if mv { pares::Outcome::Moved(t.done.into_iter().map(|(a, b)| (b, a)).collect()) } else { pares::Outcome::Copied(t.done.into_iter().map(|(_, b)| b).collect()) })
        } else {
            // o shell não contou: compara a pasta antes e depois
            let new: Vec<(PathBuf, pares::Meta)> = pares::new_items(&before, &pares::listing(dest).unwrap_or_default()).into_iter().filter_map(|p| pares::Meta::of(&p).map(|m| (p, m))).collect();
            srcs.iter_mut().for_each(|s| s.recheck());
            let o = pares::decide(&srcs, &pares::pair(&srcs, &new));
            // shortcut: sem a lista do shell, tudo que foi pedido conta como feito (como antes)
            feitos = if o.is_some() { files.to_vec() } else { Vec::new() };
            o
        };
        if let Some(o) = outcome {
            self.offer_transfer_undo(o, None);
        }
        self.refresh();
        feitos
    }

    /// Barra "Desfazer" para o que foi copiado/movido. `to`: nome da pasta,
    /// quando não é a que está aberta.
    #[cfg(windows)]
    fn offer_transfer_undo(&mut self, o: pares::Outcome, to: Option<String>) {
        let place = to.map(|n| format!("para {n}")).unwrap_or_else(|| "para cá".into());
        match o {
            pares::Outcome::Moved(pairs) => self.offer_undo(format!("{} {place}", plural(pairs.len(), "item movido", "itens movidos")), UndoOp::Moved(pairs)),
            pares::Outcome::Copied(made) => self.offer_undo(format!("{} {place}", plural(made.len(), "item copiado", "itens copiados")), UndoOp::Created(made)),
        }
    }

    /// Algo foi solto aqui (arrastado de fora ou de outra pasta) e já terminou.
    #[cfg(windows)]
    pub(super) fn dropped(&mut self, o: pares::Outcome, dest: &Path) {
        let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
        let here = self.path.as_deref().is_some_and(|p| norm(p) == norm(dest));
        let to = (!here).then(|| shell::display_name(dest));
        self.offer_transfer_undo(o, to);
    }

    #[cfg(windows)]
    pub(super) fn do_undo(&mut self) {
        let Some((_, op, _)) = self.undo.take() else { return };
        self.parar_timer(T_UNDO);
        let ok = match op {
            UndoOp::Renamed(pairs) => batch::rename_pairs(&pairs).len() == pairs.len(),
            UndoOp::Trashed(paths) => shell::restore(self.hwnd, &paths) == paths.len(),
            UndoOp::Created(paths) => shell::recycle(self.hwnd, &paths).is_ok(),
            UndoOp::Info => true,
            UndoOp::Moved(pairs) => {
                // o que sumiu de onde foi parar não volta (e não mexe em mais nada)
                let here: Vec<(PathBuf, PathBuf)> = pairs.iter().filter(|(now, _)| now.exists()).cloned().collect();
                let t = shell::move_back(self.hwnd, &here);
                // compara com o que ainda estava lá: sem nada lá, não há o que desfazer
                t.result.is_ok() && !here.is_empty() && t.done.len() == here.len()
            }
        };
        if !ok {
            self.error = Some("Não deu para desfazer tudo".into());
        }
        self.refresh();
    }

    pub(super) fn undo_tick(&mut self) {
        if self.undo.as_ref().is_none_or(|(_, _, t)| t.elapsed().as_secs() >= UNDO_SECS) {
            self.undo = None;
            self.parar_timer(T_UNDO);
        } else {
            self.timer(T_UNDO, 250);
        }
        self.invalidate(); // a barrinha do tempo anda
    }

    pub(super) fn new_folder(&mut self) {
        let Some(dir) = self.path.clone() else { return };
        if fs::is_shell(&dir) {
            return;
        }
        #[cfg(target_os = "linux")]
        if lixeira::base_de(&dir).is_some() {
            return;
        }
        // a pasta nova fica na pasta aberta, não entre os resultados da busca
        self.end_deep();
        let mut name = "Nova pasta".to_string();
        let mut n = 2;
        while fs::existe(&dir.join(&name)) {
            name = format!("Nova pasta ({n})");
            n += 1;
        }
        #[cfg(target_os = "linux")]
        if let Err(e) = std::fs::create_dir(dir.join(&name)) {
            self.error = Some(format!("Não deu para criar a pasta: {}", fs::motivo(&e)));
            return;
        }
        #[cfg(windows)]
        let _ = std::fs::create_dir(dir.join(&name));
        if dir.join(&name).is_dir() {
            self.offer_undo("Pasta nova criada".into(), UndoOp::Created(vec![dir.join(&name)]));
            self.refresh();
            if let Some(i) = self.view.iter().position(|&k| self.all[k].name == name) {
                self.set_single(i);
                self.begin_rename();
            }
        }
    }
}
