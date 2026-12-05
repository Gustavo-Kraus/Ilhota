//! Arrastar e soltar. Quem decide copiar/mover/criar atalho é o próprio Windows:
//! para fora, entregamos o "objeto de dados" do shell; para dentro, repassamos
//! o arrasto para o alvo de soltar da pasta (a mesma lógica do Explorer).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use windows::core::{implement, Result, GUID, HRESULT, HSTRING};
use windows::Win32::Foundation::{BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, POINT, POINTL, S_OK};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;

use crate::render::Rect;

/// BHID_SFUIObject: pede ao item do shell um objeto de interface (aqui, o IDropTarget).
const BHID_SFUIOBJECT: GUID = GUID::from_u128(0x3981e225_f559_11d3_8e3a_00c04f6837d5);

thread_local! {
    /// Onde soltar cai: (área na janela, pasta). Atualizado a cada desenho, sem
    /// precisar do estado do explorador (que pode estar ocupado no meio do arrasto).
    /// Por janela (podem ser duas lado a lado).
    static DROP_MAP: RefCell<std::collections::HashMap<isize, Vec<(Rect, PathBuf)>>> = RefCell::new(std::collections::HashMap::new());
    /// Pasta atual (soltar no vazio da lista), por janela.
    static DROP_DEFAULT: RefCell<std::collections::HashMap<isize, (Rect, PathBuf)>> = RefCell::new(std::collections::HashMap::new());
    /// Pasta sob o ponteiro durante um arrasto (para destacar a linha).
    pub static DROP_HOVER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    /// Arrasto que começou aqui: pasta de origem (soltar nela mesma não faz nada).
    static DRAG_FROM: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

pub fn publish(hwnd: HWND, map: Vec<(Rect, PathBuf)>, default: Option<(Rect, PathBuf)>) {
    let h = hwnd.0 as isize;
    DROP_MAP.with(|m| m.borrow_mut().insert(h, map));
    DROP_DEFAULT.with(|d| match default {
        Some(x) => d.borrow_mut().insert(h, x),
        None => d.borrow_mut().remove(&h),
    });
}

/// A janela fechou.
pub fn forget(hwnd: HWND) {
    let h = hwnd.0 as isize;
    DROP_MAP.with(|m| m.borrow_mut().remove(&h));
    DROP_DEFAULT.with(|d| d.borrow_mut().remove(&h));
}

fn folder_at(hwnd: HWND, pt: &POINTL) -> Option<PathBuf> {
    let mut p = POINT { x: pt.x, y: pt.y };
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut p);
    }
    let (x, y) = (p.x as f32, p.y as f32);
    let h = hwnd.0 as isize;
    if let Some(f) = DROP_MAP.with(|m| m.borrow().get(&h).and_then(|v| v.iter().find(|(r, _)| r.contains(x, y)).map(|(_, f)| f.clone()))) {
        return Some(f);
    }
    DROP_DEFAULT.with(|d| d.borrow().get(&h).filter(|(r, _)| r.contains(x, y)).map(|(_, f)| f.clone()))
}

fn shell_target(hwnd: HWND, folder: &Path) -> Option<IDropTarget> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(folder.as_os_str()), None).ok()?;
        let _ = hwnd;
        item.BindToHandler(None, &BHID_SFUIOBJECT).ok()
    }
}

// ---------- para fora ----------

#[implement(IDropSource)]
struct Source;

impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, esc: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if esc.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & (MK_LBUTTON.0 | MK_RBUTTON.0) == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }
    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// Objeto de dados do shell para estes arquivos (todos na mesma pasta).
fn data_object(hwnd: HWND, items: &[PathBuf]) -> Option<IDataObject> {
    unsafe {
        let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
        for p in items {
            let mut pidl = std::ptr::null_mut();
            if SHParseDisplayName(&HSTRING::from(p.as_os_str()), None, &mut pidl, 0, None).is_ok() {
                pidls.push(pidl);
            }
        }
        if pidls.is_empty() {
            return None;
        }
        let mut child = std::ptr::null_mut();
        let res = SHBindToParent::<IShellFolder>(pidls[0], Some(&mut child)).and_then(|sf| {
            let children: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| ILFindLastID(*p) as *const ITEMIDLIST).collect();
            sf.GetUIObjectOf::<_, IDataObject>(hwnd, &children, None)
        });
        for p in pidls {
            windows::Win32::System::Com::CoTaskMemFree(Some(p as _));
        }
        res.ok()
    }
}

/// Começa a arrastar estes arquivos. Bloqueia até soltar (o Windows roda o laço).
/// Chame fora de qualquer empréstimo do estado do explorador.
pub fn drag_out(hwnd: HWND, folder: &Path, items: &[PathBuf]) -> DROPEFFECT {
    let Some(data) = data_object(hwnd, items) else { return DROPEFFECT_NONE };
    let src: IDropSource = Source.into();
    DRAG_FROM.with(|d| *d.borrow_mut() = Some(folder.to_path_buf()));
    let mut eff = DROPEFFECT_NONE;
    unsafe {
        let _ = DoDragDrop(&data, &src, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK, &mut eff);
    }
    DRAG_FROM.with(|d| *d.borrow_mut() = None);
    eff
}

// ---------- para dentro ----------

#[implement(IDropTarget)]
pub struct Target {
    hwnd: isize,
    data: RefCell<Option<IDataObject>>,
    current: RefCell<Option<(PathBuf, IDropTarget)>>,
}

impl Target {
    pub fn new(hwnd: HWND) -> IDropTarget {
        Target { hwnd: hwnd.0 as isize, data: RefCell::new(None), current: RefCell::new(None) }.into()
    }
}

impl Target_Impl {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as _)
    }

    /// Troca o alvo quando o ponteiro passa para outra pasta.
    fn retarget(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let folder = folder_at(self.hwnd(), pt);
        // soltar na própria pasta de onde saiu: nada a fazer
        let same = folder.is_some() && DRAG_FROM.with(|d| d.borrow().as_ref() == folder.as_ref());
        let changed = self.current.borrow().as_ref().map(|(p, _)| Some(p) != folder.as_ref()).unwrap_or(folder.is_some());
        if changed {
            if let Some((_, t)) = self.current.borrow_mut().take() {
                unsafe {
                    let _ = t.DragLeave();
                }
            }
            if let (Some(f), false) = (&folder, same) {
                if let (Some(t), Some(data)) = (shell_target(self.hwnd(), f), self.data.borrow().clone()) {
                    unsafe {
                        if t.DragEnter(&data, keys, *pt, effect).is_ok() {
                            *self.current.borrow_mut() = Some((f.clone(), t));
                        }
                    }
                }
            }
            DROP_HOVER.with(|h| *h.borrow_mut() = folder.clone().filter(|_| !same));
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::InvalidateRect(self.hwnd(), None, false);
            }
        }
        match self.current.borrow().as_ref() {
            Some((_, t)) if !changed => unsafe { t.DragOver(keys, *pt, effect) },
            Some(_) => Ok(()),
            None => {
                unsafe {
                    *effect = DROPEFFECT_NONE;
                }
                Ok(())
            }
        }
    }

    fn clear(&self) {
        *self.data.borrow_mut() = None;
        DROP_HOVER.with(|h| *h.borrow_mut() = None);
        unsafe {
            let _ = windows::Win32::Graphics::Gdi::InvalidateRect(self.hwnd(), None, false);
        }
    }
}

impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(&self, data: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        *self.data.borrow_mut() = data.cloned();
        *self.current.borrow_mut() = None;
        self.retarget(keys, pt, effect)
    }

    fn DragOver(&self, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.retarget(keys, pt, effect)
    }

    fn DragLeave(&self) -> Result<()> {
        if let Some((_, t)) = self.current.borrow_mut().take() {
            unsafe {
                let _ = t.DragLeave();
            }
        }
        self.clear();
        Ok(())
    }

    fn Drop(&self, data: Option<&IDataObject>, keys: MODIFIERKEYS_FLAGS, pt: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let _ = self.retarget(keys, pt, effect);
        let cur = self.current.borrow_mut().take();
        let r = match (cur, data) {
            (Some((_, t)), Some(d)) => unsafe { t.Drop(d, keys, *pt, effect) },
            _ => {
                unsafe {
                    *effect = DROPEFFECT_NONE;
                }
                Ok(())
            }
        };
        self.clear();
        r
    }
}
