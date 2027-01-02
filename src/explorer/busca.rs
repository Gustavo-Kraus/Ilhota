//! Busca nas subpastas (uma thread entrega lotes), filtro e ordem da lista.

use super::*;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};

/// A busca nas subpastas para aqui.
pub(super) const MAX_ACHADOS: usize = 5000;

/// Seleção, foco e edição pelo caminho do item: a posição muda a cada releitura e a
/// cada ordem nova, e um índice velho agiria sobre o arquivo errado.
pub(super) struct Marcas {
    multi: HashSet<OsString>,
    sel: Option<OsString>,
    anchor: Option<OsString>,
    press: Option<OsString>,
    rename: Option<OsString>,
}

impl Explorer {
    // ---------- busca nas subpastas ----------

    pub(super) fn start_deep(&mut self) {
        let busca = self.busca();
        let q = busca.nome.clone();
        let Some(root) = self.path.clone() else { return };
        if busca.vazia() {
            return;
        }
        self.stop_deep();
        self.procura = None;
        self.lendo = None; // a lista agora é a dos resultados
        self.watch_gen += 1;
        let gen = self.watch_gen;
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let inbox = std::sync::Arc::new(std::sync::Mutex::new((Vec::new(), 0usize, false)));
        let (c2, i2, roots) = (cancel.clone(), inbox.clone(), self.onedrive_roots.clone());
        let avisa = self.avisador();
        let _ = std::thread::Builder::new().name("explorer-search".into()).spawn(move || {
            use std::sync::atomic::Ordering;
            fs::prioridade_baixa();
            let mut stack = vec![root];
            let mut found = 0usize;
            let mut last_post = std::time::Instant::now();
            let mut batch: Vec<Entry> = Vec::new();
            let mut scanned = 0usize;
            while let Some(dir) = stack.pop().filter(|_| found < MAX_ACHADOS) {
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
                        if found < MAX_ACHADOS && busca.casa(&e) {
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
        self.deep = Some(Deep { query: q, gen, cancel, inbox, scanned: 0, done: false, conferindo: None, label: None });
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
            self.watch(); // a busca trocou a geração: o vigia antigo já não é ouvido
            self.refresh();
            if self.lendo.is_some() {
                // a pasta demora: os resultados não podem passar por conteúdo dela
                self.all.clear();
                self.resort();
            }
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
        self.all.append(&mut new);
        self.resort();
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

    pub(super) fn marcas(&self) -> Marcas {
        let nome = |i: usize| self.view.get(i).and_then(|&k| self.all.get(k)).map(|e| e.path.clone().into_os_string());
        Marcas {
            multi: self.multi.iter().filter_map(|&i| nome(i)).collect(),
            sel: self.sel.and_then(nome),
            anchor: self.anchor.and_then(nome),
            press: self.press.and_then(|p| nome(p.2)),
            rename: if let Some(Edit::Rename(i)) = self.edit { nome(i) } else { None },
        }
    }

    /// Acha de novo os itens marcados. O que saiu da lista deixa de estar marcado.
    pub(super) fn remarca(&mut self, m: Marcas) {
        let (press, renomeando) = (self.press.take(), matches!(self.edit, Some(Edit::Rename(_))));
        self.clear_sel();
        if renomeando {
            self.edit = None;
        }
        if m.multi.is_empty() && [&m.sel, &m.anchor, &m.press, &m.rename].iter().all(|x| x.is_none()) {
            return;
        }
        for (i, &k) in self.view.iter().enumerate() {
            let p: &OsStr = self.all[k].path.as_os_str();
            let este = |x: &Option<OsString>| x.as_deref() == Some(p);
            if m.multi.contains(p) {
                self.multi.insert(i);
            }
            if este(&m.sel) {
                self.sel = Some(i);
            }
            if este(&m.anchor) {
                self.anchor = Some(i);
            }
            if este(&m.press) {
                self.press = press.map(|(x, y, _)| (x, y, i));
            }
            if este(&m.rename) {
                self.edit = Some(Edit::Rename(i));
            }
        }
    }

    /// Refaz a ordem e o filtro; seleção, foco e edição seguem nos mesmos arquivos.
    pub(super) fn resort(&mut self) {
        let m = self.marcas();
        self.reordena();
        self.remarca(m);
    }

    /// Ordem e filtro, sem olhar a seleção (quem trocou `all` guarda as `marcas` antes).
    pub(super) fn reordena(&mut self) {
        if self.sort == SortKey::Type {
            for k in 0..self.all.len() {
                let _ = self.type_of(k);
            }
        }
        let types = &self.types;
        let ty = |e: &Entry| types.get(&e.ext).filter(|_| !e.is_dir).map_or("", |t| t.as_str());
        fs::sort(&mut self.all, self.sort, self.desc, &ty);
        // mesmo corte do início da busca nas subpastas (start_deep), senão a lista esvazia
        let busca = self.busca();
        self.mapa_lugares.clear(); // são índices da `view` antiga
        // no mapa os ocultos também contam: ocupam espaço
        let ocultos = self.show_hidden || self.no_mapa();
        self.view = (0..self.all.len()).filter(|&k| (ocultos || !self.all[k].hidden()) && (busca.vazia() || busca.casa(&self.all[k]))).collect();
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
    }
}
