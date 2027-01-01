//! Comandos do shell sobre os arquivos: verbos, renomear (um ou em lote),
//! marcadores, cesta e as ações do menu de contexto.

use super::arquivos::{self, Formato, Pedido};
use super::*;
use std::collections::HashSet;

impl Explorer {
    // ---------- comandos do shell ----------

    #[cfg(windows)]
    pub(super) fn verb(&mut self, verb: &str, on_selection: bool) {
        let Some(folder) = self.path.clone() else { return };
        // dentro de celular: recortar, excluir e renomear não têm volta (sem Lixeira)
        if fs::is_shell(&folder) && matches!(verb, "cut" | "delete" | "rename") {
            return;
        }
        let items: Vec<PathBuf> = if on_selection {
            let v = self.selected_paths();
            if v.is_empty() {
                return;
            }
            v
        } else {
            Vec::new()
        };
        if !shell::mesma_pasta(&items) {
            self.error = Some("Os itens estão em pastas diferentes".into());
            self.invalidate();
            return;
        }
        if shell::invoke_verb(self.hwnd, &folder, &items, verb) {
            self.timer(T_REFRESH, 300);
        }
    }

    pub(super) fn begin_rename(&mut self) {
        if self.path.as_deref().is_some_and(fs::is_shell) {
            return;
        }
        #[cfg(target_os = "linux")]
        if self.path.as_deref().is_some_and(|p| lixeira::base_de(p).is_some()) {
            return;
        }
        let Some(i) = self.sel else { return };
        let Some(e) = self.focused().cloned() else { return };
        self.desistir_de_abrir();
        self.set_single(i);
        self.text = e.name.clone();
        // cursor antes da extensão (como o Windows)
        self.caret = if e.is_dir { self.text.chars().count() } else { e.name.rfind('.').filter(|p| *p > 0).map(|p| e.name[..p].chars().count()).unwrap_or(self.text.chars().count()) };
        self.edit = Some(Edit::Rename(i));
        self.invalidate();
    }

    /// Começou a editar (ou abriu um menu) aqui: a pasta que ainda ia abrir não toma mais
    /// o lugar desta, senão o comando cairia na seleção dela.
    pub(super) fn desistir_de_abrir(&mut self) {
        self.procura = None;
        self.lendo.take_if(|l| l.abrir.is_some());
        self.esquece_espera();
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
        #[cfg(windows)]
        let r = shell::rename(self.hwnd, &e.path, &new);
        #[cfg(target_os = "linux")]
        let r = shell::rename(&e.path, &new);
        match r {
            Ok(()) => {
                let novo = e.path.with_file_name(&new);
                self.offer_undo(format!("\"{}\" virou \"{new}\"", e.name), UndoOp::Renamed(vec![(novo.clone(), e.path.clone())]));
                // na busca nas subpastas a lista não é relida: troca o caminho do resultado aqui
                if self.deep.is_some() {
                    self.all[k].path = novo.clone();
                    self.all[k].name = new.clone();
                }
                self.refresh();
                self.quando_listar(Depois { foco: Some(novo), ..Default::default() });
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
        self.show_list(basket_raw(), "na cesta (escolha uma pasta e use \"Mover para cá\")".into(), "cesta".into());
    }

    /// "Mover/Copiar para cá": vê numa thread o que ainda existe e então age. Se demorar,
    /// segue quando a resposta chegar (`lista_chegou`), para a pasta pedida agora.
    pub(super) fn basket_drop(&mut self, mv: bool) {
        let Some(dest) = self.path.clone() else { return };
        match self.em_fundo(basket) {
            Ok(c) => self.soltar_cesta(c, dest, mv),
            Err(rx) => {
                self.cesta_vai = Some((rx, dest, mv));
                self.timer(T_LISTA, 500);
                self.invalidate();
            }
        }
    }

    #[cfg(windows)]
    pub(super) fn soltar_cesta(&mut self, cesta: Vec<PathBuf>, dest: PathBuf, mv: bool) {
        // sem diferença de caixa no Windows (a barra de endereço mantém a caixa digitada)
        let items: Vec<PathBuf> = cesta.into_iter().filter(|p| !p.parent().is_some_and(|d| d.to_string_lossy().eq_ignore_ascii_case(&dest.to_string_lossy()))).collect();
        if items.is_empty() {
            return;
        }
        // tira da cesta só o que foi feito: o que falhou continua lá
        let feitos = self.paste_files(&items, &dest, mv);
        basket_remove(&feitos);
        self.refresh_caches();
        self.invalidate();
    }

    /// Mostra estes arquivos (de pastas quaisquer) como uma lista à parte;
    /// `what` completa a barra de status ("12 itens {what}").
    pub(super) fn show_list(&mut self, paths: Vec<PathBuf>, what: String, query: String) {
        if self.path.is_none() {
            // a lista é trocada logo abaixo: não precisa ler a pasta
            self.entrar(fs::casa(), true, Ok(Vec::new()));
        }
        self.procura = None;
        self.lendo = None;
        self.stop_deep();
        let filtra = |mut list: Vec<Entry>, want: Vec<PathBuf>| {
            let want: HashSet<String> = want.iter().map(|w| fs::chave(w)).collect();
            list.retain(|e| want.contains(&fs::chave(&e.path)));
            list
        };
        let mut by_dir: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
        for p in paths {
            if let Some(d) = p.parent() {
                by_dir.entry(d.to_path_buf()).or_default().push(p);
            }
        }
        // as pastas da rede por último: um servidor desligado não segura as outras
        // celular: o shell só responde na thread da janela
        let (celular, mut by_dir): (Vec<_>, Vec<_>) = by_dir.into_iter().partition(|(d, _)| fs::is_shell(d));
        let prontos: Vec<Entry> = celular.into_iter().filter_map(|(d, want)| Some(filtra(fs::list(&d, &self.onedrive_roots).ok()?, want))).flatten().collect();
        by_dir.sort_by_cached_key(|(d, _)| fs::de_rede(d));
        self.watch_gen += 1;
        let gen = self.watch_gen;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let inbox = std::sync::Arc::new(std::sync::Mutex::new((prontos, 0, false)));
        let (c2, i2, roots, avisa) = (cancel.clone(), inbox.clone(), self.onedrive_roots.clone(), self.avisador());
        let _ = self.em_fundo(move || {
            let mut avisou = std::time::Instant::now();
            for (dir, want) in by_dir {
                if c2.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
                // antes de um servidor, que pode prender aqui, entrega o que já tem
                if avisou.elapsed().as_millis() > 120 || fs::de_rede(&dir) {
                    avisa(WM_SEARCH, gen as usize);
                    avisou = std::time::Instant::now();
                }
                let Ok(list) = fs::list(&dir, &roots) else { continue };
                i2.lock().unwrap().0.append(&mut filtra(list, want));
            }
            i2.lock().unwrap().2 = true;
            avisa(WM_SEARCH, gen as usize);
        });
        self.deep = Some(Deep {
            query,
            gen,
            cancel,
            inbox,
            scanned: 0,
            done: false,
            conferindo: None,
            label: Some(what),
        });
        self.search.clear();
        self.filtros.clear();
        self.painel_filtros = false;
        self.subpastas = false;
        self.all.clear();
        self.clear_sel();
        self.scroll = 0.0;
        self.close_preview();
        self.deep_arrived(gen);
    }

    /// Começa a renomear os selecionados em lote (o nome vai na barra de endereço).
    fn begin_batch(&mut self) {
        let items = self.selected_paths();
        if items.len() < 2 {
            return;
        }
        self.text = items[0].file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        self.caret = self.text.chars().count();
        self.desistir_de_abrir();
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
                if n < items.len() {
                    self.error = Some(format!("{} de {} não deu para renomear", items.len() - n, items.len()));
                }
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
        // dentro de celular, os comandos do app mexem em arquivos do disco: nenhum
        if items.is_empty() || self.path.as_deref().is_some_and(fs::is_shell) {
            return v;
        }
        let mut tags: Vec<(u32, String)> = batch::TAGS.iter().enumerate().map(|(k, (n, _))| (EXTRA_FIRST + k as u32, format!("●  {n}"))).collect();
        if items.iter().any(|p| batch::tag_of(p).is_some()) {
            tags.push((EXTRA_FIRST + 9, "Sem marcador".into()));
        }
        v.push(MenuExtra::Sub("Marcador".into(), tags));
        let b = basket_raw();
        if items.iter().all(|p| b.contains(p)) {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x41, "Tirar da cesta".into()));
        } else {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x40, "Pôr na cesta (Ctrl+B)".into()));
        }
        // o que é pasta vem da lista: perguntar a um servidor desligado travaria o menu
        let lidos: HashMap<&Path, bool> = self.all.iter().map(|e| (e.path.as_path(), e.is_dir)).collect();
        let e_pasta = |p: &Path| !fs::is_shell(p) && lidos.get(p).copied().unwrap_or_else(|| fs::pasta_ou_rede(p));
        if let Some(label) = pin_label(items, &batch::pinned_folders(), &e_pasta) {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x50, label.into()));
        }
        if items.len() >= 2 {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x10, format!("Renomear {} itens em lote…", items.len())));
        }
        if items.len() == 1 && Formato::de(&items[0]).is_some() {
            v.push(MenuExtra::Item(EXTRA_FIRST + 0x12, "Extrair aqui".into()));
        } else {
            for (k, f) in Formato::TODOS.iter().enumerate() {
                v.push(MenuExtra::Item(EXTRA_FIRST + 0x60 + k as u32, format!("Compactar em .{}", f.ext())));
            }
        }
        if items.iter().all(|p| !fs::is_shell(p) && !e_pasta(p)) {
            for (k, (_, name)) in phones().iter().take(4).enumerate() {
                v.push(MenuExtra::Item(EXTRA_FIRST + 0x30 + k as u32, format!("Enviar para {name}")));
            }
        }
        if items.iter().any(|p| batch::is_image(p)) {
            v.push(MenuExtra::Sub("Converter imagem".into(), vec![(EXTRA_FIRST + 0x20, "Para PNG".into()), (EXTRA_FIRST + 0x21, "Para JPG".into())]));
        }
        v
    }

    /// Compacta ou extrai numa thread, para a janela seguir respondendo.
    /// Um comando novo espera o anterior terminar.
    fn arquivar(&mut self, pedido: Pedido, folder: &Path, items: &[PathBuf]) {
        if self.arquivo.is_some() {
            self.error = Some("Espere a compactação, extração ou conversão anterior terminar".into());
            return;
        }
        if items.is_empty() {
            return;
        }
        #[cfg(target_os = "linux")]
        if !matches!(pedido, Pedido::Converter(_)) && items.iter().any(|p| p.parent() != Some(folder)) {
            self.error = Some("Os itens estão em pastas diferentes".into());
            return;
        }
        let slot = std::sync::Arc::new(std::sync::Mutex::new(None));
        self.arquivo = Some(slot.clone());
        self.error = Some(
            match pedido {
                Pedido::Compactar(_) => "Compactando…",
                Pedido::Extrair => "Extraindo…",
                Pedido::Converter(_) => "Convertendo…",
            }
            .into(),
        );
        let (avisa, folder, items) = (self.avisador(), folder.to_path_buf(), items.to_vec());
        let th = std::thread::Builder::new().name("explorer-arquivo".into()).spawn(move || {
            let r = match pedido {
                Pedido::Compactar(f) => arquivos::compactar(f, &folder, &items),
                Pedido::Extrair => arquivos::extrair(&items[0]),
                Pedido::Converter(png) => batch::converter(&items, png),
            };
            if let Ok(mut g) = slot.lock() {
                *g = Some((pedido, r));
            }
            // se a janela já fechou, a mensagem se perde e o Arc cai junto com o explorador
            avisa(WM_ARQUIVO, 0);
        });
        if let Err(e) = th {
            self.arquivo = None; // senão nenhum outro comando começaria
            self.error = Some(format!("Não deu para começar: {e}"));
        }
    }

    /// Chega o resultado de compactar/extrair (na thread da janela).
    pub(super) fn arquivo_chegou(&mut self) {
        let Some(slot) = self.arquivo.clone() else { return };
        let Some((pedido, r)) = slot.lock().ok().and_then(|mut g| g.take()) else { return };
        self.arquivo = None;
        self.error = None;
        match (pedido, r) {
            (Pedido::Compactar(_), Ok(z)) => {
                crate::log(&format!("explorador: compactado em {}", z.display()));
                let name = z.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                self.offer_undo(format!("Criado {name}"), UndoOp::Created(vec![z]));
            }
            (Pedido::Compactar(_), Err(e)) => self.error = Some(format!("Não deu para compactar: {e}")),
            (Pedido::Extrair, Ok(d)) => {
                crate::log(&format!("explorador: extraído em {}", d.display()));
                self.offer_undo("Extraído".into(), UndoOp::Created(vec![d]));
            }
            (Pedido::Extrair, Err(e)) => self.error = Some(format!("Não deu para extrair: {e}")),
            (Pedido::Converter(_), Ok(_)) => {}
            (Pedido::Converter(_), Err(e)) => self.error = Some(e),
        }
        self.rebuild_side();
        self.refresh();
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
            0x12 => {
                self.arquivar(Pedido::Extrair, folder, items);
                return;
            }
            0x60..=0x6F => {
                if let Some(f) = Formato::TODOS.get((k - 0x60) as usize) {
                    self.arquivar(Pedido::Compactar(*f), folder, items);
                }
                return;
            }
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
                let pin = !batch::is_pinned(&items[0]);
                match batch::set_pinned(&items[0], pin) {
                    Ok(()) => crate::log(&format!("explorador: {} {}", if pin { "fixada" } else { "desafixada" }, items[0].display())),
                    Err(e) => self.error = Some(format!("Não deu para salvar os fixados: {e}")),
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
                self.arquivar(Pedido::Converter(k == 0x20), folder, items);
                return;
            }
            _ => {}
        }
        self.rebuild_side();
        self.refresh();
    }
}

/// Texto do item de fixar no menu: só para uma pasta (não um disco).
fn pin_label(items: &[PathBuf], pinned: &[PathBuf], e_pasta: &dyn Fn(&Path) -> bool) -> Option<&'static str> {
    let [p] = items else { return None };
    if p.parent().is_none() || !e_pasta(p) {
        return None;
    }
    let k = fs::chave(p);
    Some(if pinned.iter().any(|x| fs::chave(x) == k) { "Desafixar da lateral" } else { "Fixar na lateral" })
}

#[cfg(test)]
mod testes_fixar {
    use super::*;

    #[test]
    fn rotulo_de_fixar() {
        let dir = std::env::temp_dir();
        let file = std::env::current_exe().unwrap();
        let pin_label = |i: &[PathBuf], f: &[PathBuf]| super::pin_label(i, f, &|p| p.is_dir());
        assert_eq!(pin_label(&[dir.clone()], &[]), Some("Fixar na lateral"));
        assert_eq!(pin_label(&[dir.clone()], &[dir.clone()]), Some("Desafixar da lateral"));
        assert_eq!(pin_label(&[file], &[]), None);
        assert_eq!(pin_label(&[dir.clone(), dir.clone()], &[]), None);
        assert_eq!(pin_label(&[PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" })], &[]), None);
        assert_eq!(pin_label(&[], &[]), None);
    }
}
