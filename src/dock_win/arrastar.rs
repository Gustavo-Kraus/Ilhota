//! Arrastar: reordenar os ícones (e juntar dois numa pasta), soltar arquivos em cima
//! de um app e o alvo de soltar do OLE.

use super::*;

impl Dock {
    // ---------- arrastar para reordenar ----------

    pub(super) fn drag_move(&mut self, x: f32, y: f32) {
        let Some(dr) = self.drag.as_mut() else { return };
        if !dr.active {
            let (sx, sy) = dr.start;
            if ((x - sx).powi(2) + (y - sy).powi(2)).sqrt() < 7.0 * self.scale {
                return;
            }
            dr.active = true;
            self.pressed = None;
            unsafe {
                let _ = KillTimer(self.hwnd, T_PEEK);
            }
            self.close_panel();
        }
        let m = self.metrics();
        let Some(ai) = self.drag_idx() else { return };
        // no meio de outro ícone: vira pasta em vez de trocar de lugar
        if let Some(tkey) = self.merge_target(ai, x, y) {
            if let Some(dr) = self.drag.as_mut() {
                dr.out = false;
                if dr.merge.as_ref().is_none_or(|m| m.0 != tkey) {
                    dr.merge = Some((tkey, Instant::now()));
                    unsafe {
                        SetTimer(self.hwnd, T_MERGE, MERGE_MS as u32 + 20, None);
                    }
                }
            }
            return;
        }
        if let Some(dr) = self.drag.as_mut() {
            dr.merge = None;
        }
        let pinned = self.apps[ai].pinned;
        let out = pinned && y < self.bar.y - m.icon * 0.9;
        // centros dos outros ícones de app
        let slots = self.slots();
        let mut centers = Vec::new();
        let mut sep_x = f32::INFINITY;
        for (i, (k, a)) in slots.iter().enumerate() {
            let Some(rc) = self.rects.get(i) else { continue };
            match (k, a) {
                (Kind::App | Kind::Space, Some(j)) if *j != ai => centers.push(rc.x + rc.w / 2.0),
                (Kind::Sep, _) => sep_x = rc.x + rc.w / 2.0,
                _ => {}
            }
        }
        let t = dock::drop_index(&centers, x);
        let np_other = self.apps.iter().enumerate().filter(|(j, a)| *j != ai && a.pinned).count();
        let can_pin = !self.apps[ai].path.is_empty();
        let want_pinned = pinned || (can_pin && x < sep_x && !out);
        let p = if want_pinned { t.min(np_other) } else { t.max(np_other) };
        let mut changed = false;
        if p != ai || want_pinned != pinned {
            let mut a = self.apps.remove(ai);
            a.pinned = want_pinned;
            let p = p.min(self.apps.len());
            self.apps.insert(p, a);
            changed = true;
            if let Some(dr) = self.drag.as_mut() {
                dr.ai = p;
            }
        }
        if let Some(dr) = self.drag.as_mut() {
            dr.out = out;
            dr.changed |= changed;
        }
        if changed {
            self.place();
        }
    }

    /// App em cima do qual o ícone `ai` arrastado pode virar pasta.
    fn merge_target(&self, ai: usize, x: f32, y: f32) -> Option<String> {
        let a = self.apps.get(ai)?;
        if a.path.is_empty() || a.appfolder() || !a.group.is_empty() || a.folder || a.spacer() {
            return None;
        }
        if y < self.bar.y - self.metrics().icon * 0.5 {
            return None;
        }
        for (i, (k, j)) in self.slots().iter().enumerate() {
            let (Kind::App, Some(j)) = (k, j) else { continue };
            if *j == ai {
                continue;
            }
            let rc = self.rects.get(i)?;
            if (x - (rc.x + rc.w / 2.0)).abs() > rc.w * 0.28 {
                continue;
            }
            let t = &self.apps[*j];
            let ok = t.pinned && !t.leaving && !t.spacer() && !t.folder && !t.path.is_empty() && (t.appfolder() || t.group.is_empty());
            return ok.then(|| t.key.clone());
        }
        None
    }

    /// Slot do alvo da pasta quando já está "armado" (para acender).
    pub(super) fn merge_slot(&self) -> Option<usize> {
        let (k, t) = self.drag.as_ref()?.merge.as_ref()?;
        if t.elapsed().as_millis() < MERGE_MS {
            return None;
        }
        let ai = self.apps.iter().position(|a| a.key == *k)?;
        self.slot_of(ai)
    }

    /// Índice do arrastado em `apps`: a lista muda durante o arrasto (um app que fecha antes dele),
    /// então acha pela chave. Se o app sumiu, cancela o arrasto.
    pub(super) fn drag_idx(&mut self) -> Option<usize> {
        let key = self.drag.as_ref()?.key.clone();
        match self.apps.iter().position(|a| a.key == key) {
            Some(ai) => {
                if let Some(dr) = self.drag.as_mut() {
                    dr.ai = ai;
                }
                Some(ai)
            }
            None => {
                self.drag = None;
                unsafe {
                    let _ = ReleaseCapture();
                    let _ = KillTimer(self.hwnd, T_MERGE);
                }
                None
            }
        }
    }

    /// Soltou o ícone arrastado.
    pub(super) fn drag_end(&mut self) {
        let Some(ai) = self.drag_idx() else { return };
        let Some(dr) = self.drag.take() else { return };
        unsafe {
            let _ = ReleaseCapture();
            let _ = KillTimer(self.hwnd, T_MERGE);
        }
        if !dr.active {
            return;
        }
        if let Some((k, t)) = &dr.merge {
            if t.elapsed().as_millis() >= MERGE_MS {
                if let Some(to) = self.apps.iter().position(|a| a.key == *k) {
                    if dr.changed {
                        self.save_pins();
                    }
                    self.merge_apps(ai, to);
                    return;
                }
            }
        }
        if dr.out {
            if let Some(a) = self.apps.get_mut(ai) {
                a.pinned = false;
                a.folder = false;
                if a.wins.is_empty() {
                    a.leaving = true;
                }
            }
            // abertos não fixados ficam depois dos fixados
            self.apps.sort_by_key(|a| !a.pinned);
            self.save_pins();
        } else if dr.changed {
            self.save_pins();
        }
        self.place();
        self.kick();
    }

    // ---------- soltar arquivos ----------

    /// Arquivo arrastado em (x, y) da tela: aceita? E a janela a trazer para frente (parado 1 s em cima).
    fn file_hover(&mut self, sx: i32, sy: i32) -> (bool, Option<HWND>) {
        let (x, y) = ((sx - self.pos.0) as f32, (sy - self.pos.1) as f32);
        let kinds = self.kinds();
        let slot = dock::hit(&self.rects, &kinds, x, y, &self.bar);
        let ok = slot.and_then(|i| self.app_at(i).map(|ai| (i, ai))).filter(|(_, ai)| {
            let a = &self.apps[*ai];
            !a.leaving && !a.path.is_empty() && !a.spacer() && !a.appfolder()
        });
        self.reveal = true;
        self.left_at = None;
        if let Some(i) = slot.filter(|i| kinds.get(*i) == Some(&Kind::Trash)) {
            self.file_over = Some((i, Instant::now(), true));
            self.mouse = Some((x, y));
            self.kick();
            return (true, None);
        }
        let mut spring = None;
        match ok {
            Some((i, ai)) => {
                let cur = match self.file_over {
                    Some((j, t, sprung)) if j == i => (j, t, sprung),
                    _ => (i, Instant::now(), false),
                };
                let a = &self.apps[ai];
                if !cur.2 && !a.folder && cur.1.elapsed().as_millis() > 1000 && !a.wins.is_empty() {
                    spring = a.wins.first().copied();
                    self.file_over = Some((cur.0, cur.1, true));
                } else {
                    self.file_over = Some(cur);
                }
            }
            None => self.file_over = None,
        }
        self.mouse = Some((x, y));
        self.kick();
        (ok.is_some(), spring)
    }

    /// Soltou arquivos em (x, y) da tela: (caminho do app, é pasta).
    fn file_drop(&mut self, sx: i32, sy: i32, has_files: bool) -> Option<(String, bool)> {
        let (x, y) = ((sx - self.pos.0) as f32, (sy - self.pos.1) as f32);
        self.file_over = None;
        self.mouse = None;
        self.kick();
        let kinds = self.kinds();
        let i = dock::hit(&self.rects, &kinds, x, y, &self.bar)?;
        if kinds.get(i) == Some(&Kind::Trash) {
            return Some((RECYCLE.to_string(), false));
        }
        let ai = self.app_at(i)?;
        let a = &mut self.apps[ai];
        if a.leaving || a.path.is_empty() || a.spacer() || a.appfolder() {
            return None;
        }
        // só pula o ícone quando algo foi de fato aberto (texto solto não abre nada)
        if !a.folder && has_files {
            a.launched = Some(Instant::now());
        }
        Some((a.path.clone(), a.folder))
    }
}

// ---------- soltar arquivos (OLE) ----------

#[implement(IDropTarget)]
pub(super) struct DropT {
    pub(super) ok: Cell<bool>,
}

impl IDropTarget_Impl for DropT_Impl {
    fn DragEnter(&self, data: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        self.ok.set(data.is_some_and(crate::shelf::has_files));
        self.DragOver(keys, pt, effect)
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let (ok, spring) = if self.ok.get() { with(|d| d.file_hover(pt.x, pt.y)).unwrap_or((false, None)) } else { (false, None) };
        unsafe { *effect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if let Some(h) = spring {
            activate(h);
        }
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        with(|d| {
            d.file_over = None;
            d.mouse = None;
            d.kick();
        });
        Ok(())
    }

    fn Drop(&self, data: Option<&IDataObject>, _: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> windows::core::Result<()> {
        let files = if self.ok.get() { data.map(crate::shelf::files_of).unwrap_or_default() } else { Vec::new() };
        let target = with(|d| d.file_drop(pt.x, pt.y, !files.is_empty())).flatten();
        let ok = target.is_some() && !files.is_empty();
        unsafe { *effect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE } };
        if let (Some((path, folder)), true) = (target, ok) {
            if path == RECYCLE {
                let hwnd = with(|d| d.hwnd.0 as isize).unwrap_or(0);
                to_trash(files, hwnd);
            } else if folder {
                copy_into(Path::new(&path), &files);
            } else {
                open_with(&path, &files);
            }
        }
        Ok(())
    }
}
