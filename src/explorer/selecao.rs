//! Seleção dos itens (clique, Ctrl/Shift, teclado) e as medidas da lista e da
//! grade: linhas, grupos e rolagem até o item focado.

use super::*;

impl Explorer {
    // ---------- seleção ----------

    pub(super) fn focused(&self) -> Option<&Entry> {
        self.sel.and_then(|i| self.view.get(i)).map(|&k| &self.all[k])
    }

    pub(super) fn selected_paths(&self) -> Vec<PathBuf> {
        self.multi.iter().filter_map(|&i| self.view.get(i)).map(|&k| self.all[k].path.clone()).collect()
    }

    pub(super) fn clear_sel(&mut self) {
        self.sel = None;
        self.multi.clear();
        self.anchor = None;
    }

    pub(super) fn set_single(&mut self, i: usize) {
        self.esquece_espera();
        self.multi.clear();
        self.multi.insert(i);
        self.sel = Some(i);
        self.anchor = Some(i);
        self.ensure_visible();
        self.timer(T_PREVIEW, 140);
        self.invalidate();
    }

    /// Seleciona o item deste caminho. Devolve se ele está na lista.
    pub(super) fn selecionar_caminho(&mut self, alvo: &Path) -> bool {
        let exato = self.view.iter().position(|&k| self.all[k].path.as_os_str() == alvo.as_os_str());
        // "Mostrar na pasta" e colar: a caixa do caminho pode vir diferente
        let i = exato.or_else(|| {
            let want = alvo.to_string_lossy().to_lowercase();
            self.view.iter().position(|&k| self.all[k].path.to_string_lossy().to_lowercase() == want)
        });
        if let Some(i) = i {
            self.set_single(i);
        }
        i.is_some()
    }

    /// O usuário escolheu (ou largou) um item: o que ia ser selecionado quando a pasta
    /// lenta chegasse não toma o lugar, senão o próximo comando pegaria o arquivo errado.
    pub(super) fn esquece_espera(&mut self) {
        self.procura = None;
        if let Some(l) = &mut self.lendo {
            l.depois = Depois::default();
        }
    }

    /// Clique num item: sozinho, Ctrl (alterna) ou Shift (intervalo).
    pub(super) fn click_item(&mut self, i: usize, ctrl: bool, shift: bool) {
        self.esquece_espera();
        if self.path.is_none() {
            self.set_single(i);
            return;
        }
        if shift && self.no_mapa() {
            // vizinhos no mapa não são vizinhos na lista: o intervalo pegaria o que não está à vista
            self.multi.insert(i);
            (self.sel, self.anchor) = (Some(i), Some(i));
        } else if shift {
            let a = self.anchor.unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            if !ctrl {
                self.multi.clear();
            }
            self.multi.extend(lo..=hi);
            self.sel = Some(i);
        } else if ctrl {
            if !self.multi.remove(&i) {
                self.multi.insert(i);
            }
            self.sel = Some(i);
            self.anchor = Some(i);
        } else {
            self.set_single(i);
            return;
        }
        self.ensure_visible();
        self.timer(T_PREVIEW, 140);
        self.invalidate();
    }

    /// Setas: move o foco; com Shift estende a seleção.
    pub(super) fn move_focus(&mut self, to: usize, shift: bool) {
        if shift && self.path.is_some() {
            self.click_item(to, false, true);
        } else {
            self.set_single(to);
        }
    }

    pub(super) fn select_all(&mut self) {
        if self.path.is_none() {
            return;
        }
        self.esquece_espera();
        self.multi = (0..self.view.len()).collect();
        if self.sel.is_none() && !self.view.is_empty() {
            self.sel = Some(0);
        }
        self.timer(T_PREVIEW, 140);
        self.invalidate();
    }

    pub(super) fn inverter_selecao(&mut self) {
        if self.path.is_none() {
            return;
        }
        self.esquece_espera();
        self.multi = (0..self.view.len()).filter(|i| !self.multi.contains(i)).collect();
        (self.sel, self.anchor) = (self.multi.first().copied(), None);
        self.timer(T_PREVIEW, 140);
        self.invalidate();
    }

    pub(super) fn open_selected(&mut self) {
        if self.path.is_none() {
            if let Some(d) = self.sel.and_then(|i| self.drives.get(i)) {
                let root = d.root.clone();
                self.navigate(Some(root), true);
            }
            return;
        }
        let Some(e) = self.focused().cloned() else {
            // Enter sem nada marcado, salvando ou escolhendo pasta: confirma
            if self.pick.is_some_and(|p| p.tipo != super::seletor::Tipo::Abrir) {
                self.pick_confirmar();
            }
            return;
        };
        if e.is_dir {
            self.navigate(Some(e.path), true);
        } else if self.pick.is_some() {
            self.pick_seguir();
            self.pick_confirmar();
        } else {
            // vários selecionados: abre todos os arquivos (como o Explorer)
            let files: Vec<PathBuf> = self.multi.iter().filter_map(|&i| self.view.get(i)).map(|&k| &self.all[k]).filter(|x| !x.is_dir).map(|x| x.path.clone()).collect();
            if files.len() > 1 && files.len() <= 15 {
                for f in files {
                    shell::open(&f);
                }
            } else {
                if files.len() > 15 {
                    self.error = Some("Muitos arquivos selecionados (o máximo é 15): só o item em foco foi aberto".into());
                    self.invalidate();
                }
                shell::open(&e.path);
            }
        }
    }

    pub(super) fn item_count(&self) -> usize {
        if self.path.is_none() {
            self.drives.len()
        } else {
            self.view.len()
        }
    }

    pub(super) fn grid(&self) -> bool {
        self.mode == ViewMode::Grid && self.path.is_some() && !self.no_mapa()
    }

    fn grid_cols(&self, l: &Layout) -> usize {
        ((l.list.w - 12.0 * self.s) / (TILE_W * self.s)).floor().max(1.0) as usize
    }

    /// Altura de uma "linha" da rolagem e quantos itens cabem nela.
    pub(super) fn row_metrics(&self, l: &Layout) -> (f32, usize) {
        if self.path.is_none() {
            // Este Computador: cartões de disco
            let per = ((l.list.w - 16.0 * self.s) / (280.0 * self.s)).floor().max(1.0) as usize;
            (96.0 * self.s, per)
        } else if self.grid() {
            (TILE_H * self.s, self.grid_cols(l))
        } else {
            (ROW_H * self.s, 1)
        }
    }

    /// Linha do tempo à mostra (lista, ordem por data).
    pub(super) fn grouped(&self) -> bool {
        !self.grid() && !self.no_mapa() && self.path.is_some() && !self.groups.is_empty()
    }

    pub(super) fn group_h(&self) -> f32 {
        34.0 * self.s
    }

    /// Linha do tempo na grade (ordem por data): título de cada data na largura
    /// toda e os cartões do grupo começando numa linha nova. None = grade de sempre.
    pub(super) fn grid_groups(&self, l: &Layout) -> Option<grade::GradeGrupos> {
        if !self.grid() || self.groups.is_empty() {
            return None;
        }
        let starts: Vec<usize> = self.groups.iter().map(|g| g.0).collect();
        let sizes = grade::GradeGrupos::sizes(&starts, self.view.len());
        Some(grade::GradeGrupos::new(&sizes, self.grid_cols(l), TILE_H * self.s, self.group_h(), 6.0 * self.s))
    }

    /// Topo do item `i` na lista (sem a rolagem).
    pub(super) fn row_top(&self, i: usize, rh: f32, per: usize) -> f32 {
        if self.grouped() {
            let g = self.groups.partition_point(|(start, _)| *start <= i);
            i as f32 * rh + g as f32 * self.group_h()
        } else {
            (i / per) as f32 * rh
        }
    }

    pub(super) fn content_h(&self, l: &Layout, rh: f32, per: usize) -> f32 {
        let n = self.item_count();
        if self.no_mapa() {
            return 0.0; // cabe todo na tela
        }
        if let Some(gg) = self.grid_groups(l) {
            gg.height()
        } else if self.grouped() {
            n as f32 * rh + self.groups.len() as f32 * self.group_h()
        } else {
            n.div_ceil(per) as f32 * rh
        }
    }

    pub(super) fn ensure_visible(&mut self) {
        let Some(i) = self.sel.filter(|_| !self.no_mapa()) else { return };
        let l = self.layout();
        let (rh, per) = self.row_metrics(&l);
        if let Some(gg) = self.grid_groups(&l) {
            // na primeira linha do grupo mostra o título junto
            let (Some(top), Some((y, _))) = (gg.reveal_top(i), gg.pos(i)) else { return };
            if top < self.scroll {
                self.scroll = top;
            } else if y + rh > self.scroll + l.list.h {
                self.scroll = y + rh - l.list.h;
            }
            return;
        }
        let mut top = self.row_top(i, rh, per);
        // na primeira linha de um grupo, mostra o título junto (como na grade)
        if self.grouped() && self.groups.iter().any(|g| g.0 == i) {
            top -= self.group_h();
        }
        if top < self.scroll {
            self.scroll = top;
        } else if top + rh > self.scroll + l.list.h {
            self.scroll = top + rh - l.list.h;
        }
    }

    pub(super) fn max_scroll(&self) -> f32 {
        let l = self.layout();
        let (rh, per) = self.row_metrics(&l);
        (self.content_h(&l, rh, per) + 8.0 * self.s - l.list.h).max(0.0)
    }
}
