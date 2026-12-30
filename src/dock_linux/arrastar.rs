//! Arrastar: reordenar os ícones (e juntar dois numa pasta) e soltar arquivos em cima.

use super::*;

impl Dock {
    /// Índice do arrastado: a lista muda durante o arrasto, então acha pela chave. Se o app
    /// sumiu, cancela.
    pub(super) fn drag_idx(&mut self) -> Option<usize> {
        let k = &self.drag.as_ref()?.key;
        let i = self.apps.iter().position(|a| a.key == *k && !a.leaving);
        if i.is_none() {
            self.drag = None;
        }
        i
    }

    pub(super) fn drag_move(&mut self, x: f32, y: f32, cx: &mut Cx) {
        let Some(dr) = self.drag.as_mut() else { return };
        if !dr.active {
            if (x - dr.start.0).hypot(y - dr.start.1) < 7.0 * cx.s {
                return;
            }
            dr.active = true;
            self.pressed = None;
            self.fechar_painel();
        }
        let m = self.metrics(cx.s);
        let Some(ai) = self.drag_idx() else { return };
        // no meio de outro ícone: vira pasta em vez de trocar de lugar
        let alvo = self.merge_target(ai, x, y, &m);
        let Some(dr) = self.drag.as_mut() else { return };
        if let Some(k) = alvo {
            dr.out = false;
            if dr.merge.as_ref().is_none_or(|m| m.0 != k) {
                dr.merge = Some((k, Instant::now()));
                cx.timer(T_JUNTA, JUNTA_MS as u32 + 20);
            }
            return;
        }
        dr.merge = None;
        let pinned = self.apps[ai].pinned;
        let out = pinned && y < self.bar.y - m.icon * 0.9;
        let (mut centros, mut sep_x) = (Vec::new(), f32::INFINITY);
        for ((k, a), rc) in self.slots().iter().zip(&self.rects) {
            let c = rc.x + rc.w / 2.0;
            match (k, a) {
                (Kind::App | Kind::Space, Some(j)) if *j != ai => centros.push(c),
                // a primeira divisória é a que separa os fixados
                (Kind::Sep, _) => sep_x = sep_x.min(c),
                _ => {}
            }
        }
        let t = dock::drop_index(&centros, x);
        let fixos = self.apps.iter().enumerate().filter(|(j, a)| *j != ai && a.pinned).count();
        let fixa = pinned || (!self.apps[ai].path.is_empty() && x < sep_x);
        let p = if fixa { t.min(fixos) } else { t.max(fixos) };
        let mudou = p != ai || fixa != pinned;
        if mudou {
            let mut a = self.apps.remove(ai);
            a.pinned = fixa;
            self.apps.insert(p.min(self.apps.len()), a);
            self.place(cx);
        }
        if let Some(dr) = self.drag.as_mut() {
            dr.out = out;
            dr.changed |= mudou;
        }
    }

    /// App em cima do qual o ícone `ai` arrastado pode virar pasta.
    fn merge_target(&self, ai: usize, x: f32, y: f32, m: &Metrics) -> Option<String> {
        let a = &self.apps[ai];
        if a.path.is_empty() || a.appfolder() || a.folder || a.spacer() || y < self.bar.y - m.icon * 0.5 {
            return None;
        }
        let em = |rc: &Rect| (x - (rc.x + rc.w / 2.0)).abs() <= rc.w * 0.28;
        let (j, _) = self.slots().iter().zip(&self.rects).filter_map(|((k, j), rc)| Some((j.filter(|j| *k == Kind::App && *j != ai)?, rc))).find(|(_, rc)| em(rc))?;
        let t = &self.apps[j];
        (t.pinned && !t.leaving && !t.folder && !t.path.is_empty()).then(|| t.key.clone())
    }

    /// Posição do alvo da pasta quando já está "armado" (para acender).
    pub(super) fn merge_slot(&self) -> Option<usize> {
        let (k, t) = self.drag.as_ref()?.merge.as_ref()?;
        (t.elapsed().as_millis() >= JUNTA_MS).then_some(())?;
        self.slot_of(self.apps.iter().position(|a| a.key == *k)?)
    }

    /// Soltou o ícone arrastado.
    pub(super) fn drag_end(&mut self, cx: &mut Cx) {
        cx.parar_timer(T_JUNTA);
        let junta = self.merge_slot().and_then(|i| self.app_at(i));
        let Some(ai) = self.drag_idx() else { return };
        let Some(dr) = self.drag.take().filter(|d| d.active) else { return };
        if let Some(to) = junta {
            return self.merge_apps(ai, to, cx);
        }
        if dr.out {
            let a = &mut self.apps[ai];
            a.pinned = false;
            a.leaving = a.wins.is_empty();
            self.apps.sort_by_key(|a| !a.pinned);
        }
        if dr.out || dr.changed {
            self.save_pins(cx);
        }
    }

    // ---------- soltar arquivos ----------

    /// O que recebe arquivos na posição `i`: a lixeira, uma pasta ou um app.
    fn recebe(&self, i: usize) -> bool {
        self.kinds()[i] == Kind::Trash || self.app_at(i).map(|a| &self.apps[a]).is_some_and(|a| !a.leaving && (a.folder || a.prog.is_some()))
    }

    pub(super) fn arquivo_sobre(&mut self, x: f32, y: f32, cx: &mut Cx) {
        self.mouse = Some((x, y));
        self.reveal = true;
        cx.parar_timer(T_SOME);
        let alvo = self.em(x, y).filter(|i| self.recebe(*i));
        if alvo != self.file_over {
            self.file_over = alvo;
            cx.parar_timer(T_MOLA);
            if alvo.and_then(|i| self.app_at(i)).is_some_and(|a| !self.apps[a].wins.is_empty()) {
                cx.timer(T_MOLA, 1000);
            }
        }
        cx.redesenhar();
    }

    pub(super) fn largou(&mut self, x: f32, y: f32, arquivos: Vec<PathBuf>, cx: &mut Cx) {
        let alvo = self.em(x, y).filter(|i| self.recebe(*i));
        self.saiu(cx);
        let Some(i) = alvo.filter(|_| !arquivos.is_empty()) else { return };
        let Some(ai) = self.app_at(i) else { return sistema::para_lixeira(arquivos) };
        let a = &mut self.apps[ai];
        if a.folder {
            return sistema::copiar_para(PathBuf::from(&a.path), arquivos);
        }
        a.launched = a.wins.is_empty().then(Instant::now);
        if let Some(p) = a.prog.clone() {
            self.executar(&p, &p.exec, &arquivos);
        }
    }
}
