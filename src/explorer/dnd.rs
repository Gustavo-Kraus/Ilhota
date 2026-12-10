//! Arrastar e soltar. Quem decide copiar/mover/criar atalho é o próprio Windows:
//! para fora, entregamos o "objeto de dados" do shell; para dentro, repassamos
//! o arrasto para o alvo de soltar da pasta (a mesma lógica do Explorer).

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use windows::core::{implement, Result, GUID, HRESULT};
use windows::Win32::Foundation::{BOOL, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, HWND, POINT, POINTL, S_OK};
use windows::Win32::System::Com::IDataObject;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;

use crate::render::Rect;

use super::pares;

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

/// Timer da janela que confere o que um soltar fez (o Windows pode copiar em
/// segundo plano e terminar bem depois do `Drop`).
pub const T_DROP: usize = 7;
pub const WATCH_MS: u32 = 400;
/// Quantas conferidas seguidas sem mudança contam como "terminou".
const STABLE_TICKS: u32 = 3;
/// Sem mudança por tanto tempo (ou faltando itens): decide com o que tem.
const IDLE_SECS: u64 = 15;
/// Desiste de vez (cópia gigante ainda andando).
const MAX_SECS: u64 = 180;
/// Soltar com mais itens que isso não é acompanhado: conferir tudo a cada
/// passo travaria a janela (e o `Drop`, que confere as origens antes).
const MAX_SRCS: usize = 300;
/// Itens novos demais no destino (outra coisa escrevendo lá): desiste.
const MAX_NEW: usize = 2000;

/// O que conta como "mudou": pares, como estão as origens e cada item novo
/// (tamanho/data), para uma cópia lenta andando não parecer parada.
type Key = (Vec<(PathBuf, usize)>, Vec<Option<bool>>, Vec<(PathBuf, pares::Meta)>);

/// Um soltar sendo acompanhado.
struct Pending {
    dest: PathBuf,
    before: std::collections::HashSet<PathBuf>,
    srcs: Vec<pares::Src>,
    /// Itens novos que já casaram: não precisam ser lidos de novo.
    done: std::collections::HashMap<PathBuf, pares::Meta>,
    last: Option<Key>,
    same: u32,
    changed: std::time::Instant,
    started: std::time::Instant,
}

thread_local! {
    /// Soltares ainda sendo conferidos, por janela, na ordem em que aconteceram.
    static WATCH: RefCell<std::collections::HashMap<isize, Vec<Pending>>> = RefCell::new(std::collections::HashMap::new());
}

pub enum Watch {
    /// Ainda mudando: confira de novo daqui a pouco.
    Wait,
    /// Terminou: o que oferecer para desfazer (e onde caiu), se der para saber.
    Done(Option<(pares::Outcome, PathBuf)>),
}

/// Já dá para decidir? `stable`: nada mudou nas últimas conferidas; `wait`:
/// tem item com nome de origem ainda chegando (aí só o limite total corta).
fn finished(stable: bool, complete: bool, wait: bool, idle: bool, late: bool) -> bool {
    stable && (complete || late || (idle && !wait))
}

/// Confere a pasta de destino de um soltar. Só decide quando parou de mudar.
pub fn watch_tick(hwnd: HWND) -> Watch {
    let h = hwnd.0 as isize;
    WATCH.with(|w| {
        let mut w = w.borrow_mut();
        // só o primeiro da fila é conferido agora; os outros esperam o timer seguinte
        let Some(p) = w.get_mut(&h).and_then(|v| v.first_mut()) else { return Watch::Done(None) };
        let Some(list) = pares::listing(&p.dest) else {
            tira_primeiro(&mut w, h);
            return Watch::Done(None);
        };
        let mut fresh = pares::new_items(&p.before, &list);
        if fresh.len() > MAX_NEW {
            tira_primeiro(&mut w, h);
            return Watch::Done(None);
        }
        fresh.sort();
        // quem já casou não muda mais: só lê de novo os que faltam
        let new: Vec<(PathBuf, pares::Meta)> = fresh.into_iter().filter_map(|x| p.done.get(&x).cloned().or_else(|| pares::Meta::of(&x)).map(|m| (x, m))).collect();
        // origem que já sumiu (movida) não volta
        p.srcs.iter_mut().filter(|s| s.still != Some(false)).for_each(|s| s.recheck());
        let (pairs, wait) = pares::pair_wait(&p.srcs, &new);
        let paired: std::collections::HashSet<&PathBuf> = pairs.iter().map(|(n, _)| n).collect();
        p.done = new.iter().filter(|(x, _)| paired.contains(x)).cloned().collect();
        let key: Key = (pairs.clone(), p.srcs.iter().map(|s| s.still).collect(), new);
        if p.last.as_ref() == Some(&key) {
            p.same += 1;
        } else {
            p.last = Some(key);
            p.same = 0;
            p.changed = std::time::Instant::now();
        }
        let complete = pairs.len() == p.srcs.len();
        let idle = p.changed.elapsed().as_secs() >= IDLE_SECS;
        let late = p.started.elapsed().as_secs() >= MAX_SECS;
        if finished(p.same >= STABLE_TICKS, complete, wait, idle, late) {
            let out = pares::decide(&p.srcs, &pairs).map(|o| (o, p.dest.clone()));
            tira_primeiro(&mut w, h);
            return Watch::Done(out);
        }
        if late {
            tira_primeiro(&mut w, h);
            return Watch::Done(None);
        }
        Watch::Wait
    })
}

fn tira_primeiro(w: &mut std::collections::HashMap<isize, Vec<Pending>>, h: isize) {
    if let Some(v) = w.get_mut(&h) {
        v.remove(0);
        if v.is_empty() {
            w.remove(&h);
        }
    }
}

/// Ainda há soltar sendo conferido nesta janela (o timer tem que continuar).
pub fn pendente(hwnd: HWND) -> bool {
    WATCH.with(|w| w.borrow().get(&(hwnd.0 as isize)).is_some_and(|v| !v.is_empty()))
}

/// Caminhos de arquivo no objeto de dados (CF_HDROP). Itens virtuais (celular,
/// dentro de zip, navegador) não têm: aí não há o que desfazer.
fn hdrop_paths(data: &IDataObject) -> Vec<PathBuf> {
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    let fmt = FORMATETC { cfFormat: 15, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    let mut out = Vec::new();
    unsafe {
        let Ok(mut med) = data.GetData(&fmt) else { return out };
        if med.tymed == TYMED_HGLOBAL.0 as u32 {
            let hdrop = HDROP(med.u.hGlobal.0);
            let n = DragQueryFileW(hdrop, u32::MAX, None);
            for i in 0..n {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                out.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
            }
        }
        ReleaseStgMedium(&mut med);
    }
    out
}

/// Antes de repassar o soltar: como estão o destino e as origens.
fn prepare(dest: &Path, data: &IDataObject) -> Option<Pending> {
    let paths = hdrop_paths(data);
    if paths.is_empty() || paths.len() > MAX_SRCS {
        return None;
    }
    let before = pares::listing(dest)?.into_iter().collect();
    let srcs: Vec<pares::Src> = paths.into_iter().filter_map(pares::Src::new).collect();
    if srcs.is_empty() {
        return None;
    }
    let now = std::time::Instant::now();
    Some(Pending { dest: dest.to_path_buf(), before, srcs, done: std::collections::HashMap::new(), last: None, same: 0, changed: now, started: now })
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
    WATCH.with(|w| w.borrow_mut().remove(&h));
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

fn shell_target(folder: &Path) -> Option<IDropTarget> {
    unsafe {
        let item: IShellItem = super::fs::item_shell(folder)?;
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
            if let Some(pidl) = super::fs::pidl_de(p) {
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
    /// Última pasta sob o ponteiro (inclusive a de origem e a que falhou): só muda quando ela muda.
    ultima: RefCell<Option<PathBuf>>,
}

impl Target {
    pub fn new(hwnd: HWND) -> IDropTarget {
        Target { hwnd: hwnd.0 as isize, data: RefCell::new(None), current: RefCell::new(None), ultima: RefCell::new(None) }.into()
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
        // sem alvo (origem ou falha), antes repintava a cada DragOver; agora só quando a pasta muda
        let changed = *self.ultima.borrow() != folder;
        *self.ultima.borrow_mut() = folder.clone();
        if changed {
            if let Some((_, t)) = self.current.borrow_mut().take() {
                unsafe {
                    let _ = t.DragLeave();
                }
            }
            if let (Some(f), false) = (&folder, same) {
                if let (Some(t), Some(data)) = (shell_target(f), self.data.borrow().clone()) {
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
        *self.ultima.borrow_mut() = None;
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
        *self.ultima.borrow_mut() = None;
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
            (Some((folder, t)), Some(d)) => {
                // quem copia/move é o Windows; a gente só olha o antes e o depois
                let watch = prepare(&folder, d);
                let r = unsafe { t.Drop(d, keys, *pt, effect) };
                if let (Ok(()), Some(w)) = (&r, watch) {
                    // soltar anterior ainda sendo conferido continua na fila (não perde o desfazer dele)
                    WATCH.with(|x| x.borrow_mut().entry(self.hwnd).or_default().push(w));
                    unsafe {
                        let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(self.hwnd(), T_DROP, WATCH_MS, None);
                    }
                }
                r
            }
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

#[cfg(test)]
mod tests {
    use super::finished;

    #[test]
    fn quando_decide() {
        // tudo casou e parou de mudar
        assert!(finished(true, true, false, false, false));
        // ainda mudando: espera
        assert!(!finished(false, true, false, true, true));
        // parado há tempo, nada chegando: decide com o que tem
        assert!(finished(true, false, false, true, false));
        // parado há tempo, mas um arquivo grande ainda está chegando: espera
        assert!(!finished(true, false, true, true, false));
        // até o limite total
        assert!(finished(true, false, true, true, true));
    }
}
