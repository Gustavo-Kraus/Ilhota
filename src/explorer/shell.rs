//! Integração com o shell do Windows: ícones e nomes de tipo, menu de contexto
//! de verdade (o mesmo do Explorer), abrir arquivos, miniaturas e prévias.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use windows::core::{w, Interface, GUID, HSTRING, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---------- ícones e tipos ----------

/// Ícone (precisa de DestroyIcon) e nome do tipo ("Documento PDF").
/// Para extensões comuns não toca no disco (rápido e não baixa nada do OneDrive).
pub fn icon_and_type(path: &Path, is_dir: bool, real: bool) -> (Option<HICON>, String) {
    unsafe {
        let mut fi = SHFILEINFOW::default();
        let attrs = if is_dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        let mut flags = SHGFI_ICON | SHGFI_LARGEICON | SHGFI_TYPENAME;
        if !real {
            flags |= SHGFI_USEFILEATTRIBUTES;
        }
        let p = HSTRING::from(path.as_os_str());
        let r = SHGetFileInfoW(&p, attrs, Some(&mut fi), std::mem::size_of::<SHFILEINFOW>() as u32, flags);
        if r == 0 {
            return (None, String::new());
        }
        let n = fi.szTypeName.iter().position(|c| *c == 0).unwrap_or(fi.szTypeName.len());
        let ty = String::from_utf16_lossy(&fi.szTypeName[..n]);
        ((!fi.hIcon.is_invalid()).then_some(fi.hIcon), ty)
    }
}

/// Arquivos cujo ícone é do próprio arquivo (precisa ler o disco).
pub fn has_own_icon(ext: &str) -> bool {
    matches!(ext, "exe" | "lnk" | "ico" | "url" | "msc" | "appref-ms")
}

pub fn destroy_icon(h: HICON) {
    unsafe {
        let _ = DestroyIcon(h);
    }
}

/// Miniatura do shell (imagens, vídeos, PDFs...). `cached_only` não gera nem baixa nada.
pub fn thumbnail(path: &Path, size: i32, cached_only: bool) -> Option<HBITMAP> {
    // shortcut: sem miniaturas dentro de celular/câmera (cada uma lê o aparelho); só o ícone do tipo
    if super::fs::is_shell(path) {
        return None;
    }
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).ok()?;
        let mut flags = SIIGBF_BIGGERSIZEOK | SIIGBF_RESIZETOFIT;
        if cached_only {
            flags |= SIIGBF_INCACHEONLY;
        }
        item.GetImage(SIZE { cx: size, cy: size }, flags).ok()
    }
}

// ---------- abrir ----------

pub fn open(path: &Path) {
    if super::fs::is_shell(path) {
        return open_shell(path);
    }
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(path.as_os_str()), None, None, SW_SHOWNORMAL);
    }
}

/// Item de celular/câmera: abre pelo PIDL (o shell copia para uma pasta temporária).
fn open_shell(path: &Path) {
    let Some(pidl) = parse(path) else { return };
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_IDLIST,
            lpVerb: w!("open"),
            lpIDList: pidl as *mut _,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let _ = ShellExecuteExW(&mut info);
        CoTaskMemFree(Some(pidl as _));
    }
}

/// Há arquivos (do disco ou de aparelho) copiados?
pub fn pode_colar() -> bool {
    (unsafe { windows::Win32::System::DataExchange::IsClipboardFormatAvailable(15).is_ok() }) || clipboard_shell()
}

/// A área de transferência tem itens do shell (Copiar num celular não põe CF_HDROP).
pub fn clipboard_shell() -> bool {
    use windows::Win32::System::DataExchange::{IsClipboardFormatAvailable, RegisterClipboardFormatW};
    // o id do formato não muda na sessão: registra só na primeira vez (a pintura chama isto)
    static FORMATO: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let id = *FORMATO.get_or_init(|| unsafe { RegisterClipboardFormatW(w!("Shell IDList Array")) });
    unsafe { IsClipboardFormatAvailable(id).is_ok() }
}

/// Dentro de celular/câmera não há Lixeira: Excluir, Recortar, Renomear e Colar
/// no menu seriam definitivos (ou não teriam Desfazer). Tira esses comandos.
fn tira_verbos_do_aparelho(cm: &IContextMenu, menu: HMENU) {
    unsafe {
        for pos in (0..GetMenuItemCount(menu)).rev() {
            let id = GetMenuItemID(menu, pos);
            if id < ID_FIRST || id == u32::MAX {
                continue; // separador ou submenu
            }
            let mut verb = [0u8; 64];
            let _ = cm.GetCommandString((id - ID_FIRST) as usize, GCS_VERBA, None, PSTR(verb.as_mut_ptr()), verb.len() as u32);
            let verb = String::from_utf8_lossy(&verb[..verb.iter().position(|c| *c == 0).unwrap_or(0)]).to_lowercase();
            if matches!(verb.as_str(), "delete" | "cut" | "rename" | "paste" | "pastelink") {
                let _ = DeleteMenu(menu, pos as u32, MF_BYPOSITION);
            }
        }
    }
}

pub fn show_properties(hwnd: HWND, path: &Path) {
    unsafe {
        let _ = SHObjectProperties(hwnd, SHOP_FILEPATH, &HSTRING::from(path.as_os_str()), None);
    }
}

// ---------- menu de contexto ----------

thread_local! {
    /// Menu aberto agora: a janela repassa mensagens de submenus (Abrir com, Enviar para).
    static ACTIVE_MENU: RefCell<Option<(Option<IContextMenu2>, Option<IContextMenu3>)>> = const { RefCell::new(None) };
}

/// Repassa WM_INITMENUPOPUP / WM_DRAWITEM / WM_MEASUREITEM / WM_MENUCHAR para o menu do shell.
pub fn forward_menu_msg(msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !matches!(msg, WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR | WM_MENUSELECT) {
        return None;
    }
    ACTIVE_MENU.with(|m| {
        let g = m.borrow();
        let (cm2, cm3) = g.as_ref()?;
        unsafe {
            if let Some(c3) = cm3 {
                let mut res = LRESULT(0);
                if c3.HandleMenuMsg2(msg, wp, lp, Some(&mut res)).is_ok() {
                    return Some(res);
                }
            }
            if let Some(c2) = cm2 {
                if c2.HandleMenuMsg(msg, wp, lp).is_ok() {
                    return Some(LRESULT(0));
                }
            }
        }
        None
    })
}

fn parse(path: &Path) -> Option<*mut ITEMIDLIST> {
    super::fs::pidl_de(path)
}

pub enum MenuResult {
    None,
    /// O usuário escolheu "Renomear": a lista faz a edição no lugar.
    Rename,
    /// Algo pode ter mudado na pasta (excluir, colar, novo...).
    Changed,
    /// Um dos nossos itens (`MenuExtra`).
    Custom(u32),
    /// "Excluir": a lista manda para a Lixeira (e deixa desfazer).
    Delete,
    /// "Colar": a lista cola (e deixa desfazer).
    Paste,
}

/// Itens nossos no topo do menu do Windows (ids a partir de `EXTRA_FIRST`).
pub enum MenuExtra {
    Item(u32, String),
    Sub(String, Vec<(u32, String)>),
}

pub const EXTRA_FIRST: u32 = 0x8000;

const CMIC_MASK_UNICODE: u32 = 0x4000;
const CMIC_MASK_PTINVOKE: u32 = 0x2000_0000;
const ID_FIRST: u32 = 1;
const ID_LAST: u32 = 0x7FFF;

/// Os itens estão todos numa mesma pasta? (Um menu do shell resolve os filhos
/// dentro do pai do primeiro; itens de outra pasta agiriam sobre o arquivo errado.)
/// Compara o PIDL pai, porque `parent()` do caminho é None para aparelho.
pub fn mesma_pasta(items: &[PathBuf]) -> bool {
    let pai = |p: &PathBuf| -> Option<Vec<u8>> {
        let pidl = parse(p)?;
        let bytes = unsafe {
            let n = ILFindLastID(pidl) as usize - pidl as usize;
            std::slice::from_raw_parts(pidl as *const u8, n).to_vec()
        };
        unsafe { CoTaskMemFree(Some(pidl as _)) };
        Some(bytes)
    };
    let mut pais = items.iter().filter_map(pai);
    match pais.next() {
        None => true,
        Some(primeiro) => pais.all(|x| x == primeiro),
    }
}

/// Menu de contexto do Windows para estes itens (todos na mesma pasta), ou do
/// fundo da pasta quando `items` está vazio (Novo, Colar, ...).
fn make_menu(hwnd: HWND, folder: &Path, items: &[PathBuf]) -> Option<IContextMenu> {
    if !mesma_pasta(items) {
        return None;
    }
    unsafe {
        Some(if items.is_empty() {
            let pidl = parse(folder)?;
            let desktop = match SHGetDesktopFolder() {
                Ok(d) => d,
                Err(_) => {
                    CoTaskMemFree(Some(pidl as _));
                    return None;
                }
            };
            let sf: windows::core::Result<IShellFolder> = if (*pidl).mkid.cb == 0 { Ok(desktop.clone()) } else { desktop.BindToObject(pidl, None) };
            CoTaskMemFree(Some(pidl as _));
            sf.ok()?.CreateViewObject(hwnd).ok()?
        } else {
            let pidls: Vec<*mut ITEMIDLIST> = items.iter().filter_map(|p| parse(p)).collect();
            if pidls.is_empty() {
                return None;
            }
            let mut child = std::ptr::null_mut();
            let parent: windows::core::Result<IShellFolder> = SHBindToParent(pidls[0], Some(&mut child));
            let res = parent.and_then(|sf| {
                let children: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| ILFindLastID(*p) as *const ITEMIDLIST).collect();
                sf.GetUIObjectOf::<_, IContextMenu>(hwnd, &children, None)
            });
            for p in pidls {
                CoTaskMemFree(Some(p as _));
            }
            res.ok()?
        })
    }
}

/// Executa um comando do shell pelo nome ("delete", "copy", "cut", "paste",
/// "properties"), exatamente como o Explorer faria (lixeira, confirmação, desfazer).
pub fn invoke_verb(hwnd: HWND, folder: &Path, items: &[PathBuf], verb: &str) -> bool {
    let Some(cm) = make_menu(hwnd, folder, items) else { return false };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return false };
        let _ = cm.QueryContextMenu(menu, 0, ID_FIRST, ID_LAST, CMF_NORMAL);
        let va = std::ffi::CString::new(verb).unwrap_or_default();
        let vw = HSTRING::from(verb);
        let dir = HSTRING::from(folder.as_os_str());
        let info = CMINVOKECOMMANDINFOEX {
            cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: CMIC_MASK_UNICODE,
            hwnd,
            lpVerb: PCSTR(va.as_ptr() as *const u8),
            lpVerbW: PCWSTR(vw.as_ptr()),
            lpDirectoryW: PCWSTR(dir.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let ok = cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO).is_ok();
        let _ = DestroyMenu(menu);
        ok
    }
}

/// Renomeia pelo shell (aparece no Ctrl+Z do Explorer, avisa conflitos).
pub fn rename(hwnd: HWND, path: &Path, new_name: &str) -> Result<(), String> {
    if new_name.chars().any(|c| r#"\/:*?"<>|"#.contains(c)) {
        return Err(r#"Um nome de arquivo não pode conter \ / : * ? " < > |"#.into());
    }
    // o shell recusa "." e ".." e apaga o ponto final em silêncio: avisa antes
    if new_name.ends_with('.') {
        return Err("Nome de arquivo inválido".into());
    }
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, windows::Win32::System::Com::CLSCTX_ALL).map_err(|e| e.to_string())?;
        let _ = op.SetOwnerWindow(hwnd);
        let _ = op.SetOperationFlags(FOF_ALLOWUNDO | FOFX_SHOWELEVATIONPROMPT);
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None).map_err(|e| e.to_string())?;
        op.RenameItem(&item, &HSTRING::from(new_name), None).map_err(|e| e.to_string())?;
        op.PerformOperations().map_err(|_| "Não foi possível renomear".to_string())?;
        if op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false) {
            return Err("Renomear cancelado".into());
        }
    }
    Ok(())
}

pub fn context_menu(hwnd: HWND, folder: &Path, items: &[PathBuf], pt: POINT, extended: bool, extra: &[MenuExtra]) -> MenuResult {
    let Some(cm) = make_menu(hwnd, folder, items) else { return MenuResult::None };
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return MenuResult::None };
        let mut flags = CMF_NORMAL | CMF_CANRENAME;
        if extended {
            flags |= CMF_EXTENDEDVERBS;
        }
        if cm.QueryContextMenu(menu, 0, ID_FIRST, ID_LAST, flags).is_err() {
            let _ = DestroyMenu(menu);
            return MenuResult::None;
        }
        if super::fs::is_shell(folder) {
            tira_verbos_do_aparelho(&cm, menu);
        }
        if !extra.is_empty() {
            let mut pos = 0u32;
            for x in extra {
                match x {
                    MenuExtra::Item(id, label) => {
                        let _ = InsertMenuW(menu, pos, MF_BYPOSITION | MF_STRING, *id as usize, &HSTRING::from(label.as_str()));
                    }
                    MenuExtra::Sub(label, list) => {
                        if let Ok(sub) = CreatePopupMenu() {
                            for (id, l) in list {
                                let _ = AppendMenuW(sub, MF_STRING, *id as usize, &HSTRING::from(l.as_str()));
                            }
                            let _ = InsertMenuW(menu, pos, MF_BYPOSITION | MF_POPUP, sub.0 as usize, &HSTRING::from(label.as_str()));
                        }
                    }
                }
                pos += 1;
            }
            let _ = InsertMenuW(menu, pos, MF_BYPOSITION | MF_SEPARATOR, 0, PCWSTR::null());
        }
        ACTIVE_MENU.with(|m| *m.borrow_mut() = Some((cm.cast().ok(), cm.cast().ok())));
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, pt.x, pt.y, hwnd, None).0 as u32;
        ACTIVE_MENU.with(|m| *m.borrow_mut() = None);
        let mut result = MenuResult::None;
        if cmd >= EXTRA_FIRST {
            let _ = DestroyMenu(menu);
            return MenuResult::Custom(cmd);
        }
        if cmd >= ID_FIRST {
            let id = (cmd - ID_FIRST) as usize;
            let mut verb = [0u8; 64];
            let _ = cm.GetCommandString(id, GCS_VERBA, None, PSTR(verb.as_mut_ptr()), verb.len() as u32);
            let verb = String::from_utf8_lossy(&verb[..verb.iter().position(|c| *c == 0).unwrap_or(0)]).to_lowercase();
            let shift = windows::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0;
            if verb == "rename" {
                result = MenuResult::Rename;
            } else if verb == "delete" && !shift {
                result = MenuResult::Delete;
            } else if verb == "paste" {
                result = MenuResult::Paste;
            } else {
                let dir = HSTRING::from(folder.as_os_str());
                let info = CMINVOKECOMMANDINFOEX {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
                    fMask: CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE,
                    hwnd,
                    lpVerb: PCSTR(id as *const u8),
                    lpVerbW: PCWSTR(id as *const u16),
                    lpDirectoryW: PCWSTR(dir.as_ptr()),
                    nShow: SW_SHOWNORMAL.0,
                    ptInvoke: pt,
                    ..Default::default()
                };
                let _ = cm.InvokeCommand(&info as *const _ as *const CMINVOKECOMMANDINFO);
                result = MenuResult::Changed;
            }
        }
        let _ = DestroyMenu(menu);
        result
    }
}

use windows::core::PSTR;

// ---------- prévia (os mesmos manipuladores do painel de visualização do Explorer) ----------

const PREVIEW_HANDLER_IID: &str = "{8895b1c6-b41f-4c1c-a562-0d564250836f}";

fn handler_clsid(ext: &str) -> Option<GUID> {
    unsafe {
        let mut buf = [0u16; 64];
        let mut len = buf.len() as u32;
        let assoc = HSTRING::from(format!(".{ext}"));
        let hr = AssocQueryStringW(ASSOCF_INIT_DEFAULTTOSTAR, ASSOCSTR_SHELLEXTENSION, &assoc, &HSTRING::from(PREVIEW_HANDLER_IID), PWSTR(buf.as_mut_ptr()), &mut len);
        if hr.is_err() {
            return None;
        }
        let s = String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]);
        GUID::try_from(s.trim_matches(|c| c == '{' || c == '}')).ok()
    }
}

/// A prévia vive numa janela-caixa própria, filha do explorador. O manipulador
/// do Windows (às vezes em outro processo, com outra configuração de DPI) só
/// enxerga essa caixa: não sai do lugar ao redimensionar, não se espalha pela
/// janela toda e some junto com a caixa.
pub struct Preview {
    handler: IPreviewHandler,
    host: HWND,
}

unsafe extern "system" fn host_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    DefWindowProcW(h, m, w, l)
}

fn host_class() -> PCWSTR {
    use std::sync::Once;
    static ONCE: Once = Once::new();
    let name = w!("IlhotaPreviewHost");
    ONCE.call_once(|| unsafe {
        let hinst: windows::Win32::Foundation::HINSTANCE = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default().into();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(host_proc),
            hInstance: hinst,
            lpszClassName: name,
            hbrBackground: windows::Win32::Graphics::Gdi::CreateSolidBrush(windows::Win32::Foundation::COLORREF(0x001B1818)),
            ..Default::default()
        };
        RegisterClassW(&wc);
    });
    name
}

fn inner(rect: &RECT) -> RECT {
    RECT { left: 0, top: 0, right: (rect.right - rect.left).max(1), bottom: (rect.bottom - rect.top).max(1) }
}

impl Preview {
    /// Cria a prévia do arquivo dentro da janela `parent`, na área `rect` (coordenadas do cliente).
    pub fn open(parent: HWND, path: &Path, ext: &str, rect: RECT) -> Option<Preview> {
        let clsid = handler_clsid(ext)?;
        unsafe {
            // permite filhos de outro processo com DPI diferente (prevhost.exe)
            let old = windows::Win32::UI::HiDpi::SetThreadDpiHostingBehavior(windows::Win32::UI::HiDpi::DPI_HOSTING_BEHAVIOR_MIXED);
            let host = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                host_class(),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                rect.left,
                rect.top,
                (rect.right - rect.left).max(1),
                (rect.bottom - rect.top).max(1),
                parent,
                None,
                None,
                None,
            );
            windows::Win32::UI::HiDpi::SetThreadDpiHostingBehavior(old);
            let host = host.ok()?;
            let fail = |h: HWND| {
                let _ = DestroyWindow(h);
                None
            };
            let Ok(handler) = CoCreateInstance::<_, IPreviewHandler>(&clsid, None, CLSCTX_LOCAL_SERVER | CLSCTX_INPROC_SERVER) else { return fail(host) };
            let p = HSTRING::from(path.as_os_str());
            let mut ok = false;
            if let Ok(i) = handler.cast::<IInitializeWithFile>() {
                ok = i.Initialize(&p, 0 /* STGM_READ */).is_ok();
            }
            if !ok {
                if let Ok(i) = handler.cast::<IInitializeWithItem>() {
                    if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(&p, None) {
                        ok = i.Initialize(&item, 0).is_ok();
                    }
                }
            }
            if !ok {
                if let Ok(i) = handler.cast::<IInitializeWithStream>() {
                    if let Ok(stream) = SHCreateStreamOnFileEx(&p, 0x40 /* STGM_READ | STGM_SHARE_DENY_NONE */, 0, false, None) {
                        ok = i.Initialize(&stream, 0).is_ok();
                    }
                }
            }
            if !ok || handler.SetWindow(host, &inner(&rect)).is_err() || handler.DoPreview().is_err() {
                let _ = handler.Unload();
                return fail(host);
            }
            Some(Preview { handler, host })
        }
    }

    pub fn set_rect(&self, rect: RECT) {
        unsafe {
            let _ = SetWindowPos(self.host, None, rect.left, rect.top, (rect.right - rect.left).max(1), (rect.bottom - rect.top).max(1), SWP_NOZORDER | SWP_NOACTIVATE);
            let _ = self.handler.SetRect(&inner(&rect));
        }
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        unsafe {
            let _ = self.handler.Unload();
            // leva junto qualquer janela que o manipulador tenha deixado
            let _ = DestroyWindow(self.host);
        }
    }
}

// ---------- lixeira, colar e desfazer ----------

/// Avisa (e pergunta) se algo não couber na Lixeira e fosse apagado de vez.
const FOFX_WANTNUKEWARNING: FILEOPERATION_FLAGS = FILEOPERATION_FLAGS(0x4000);

fn file_op(hwnd: HWND, flags: FILEOPERATION_FLAGS) -> Result<IFileOperation, String> {
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, windows::Win32::System::Com::CLSCTX_ALL).map_err(|e| e.to_string())?;
        let _ = op.SetOwnerWindow(hwnd);
        op.SetOperationFlags(flags).map_err(|e| e.to_string())?;
        Ok(op)
    }
}

fn shell_item(p: &Path) -> Result<IShellItem, String> {
    if super::fs::is_shell(p) {
        return super::fs::item_shell(p).ok_or_else(|| "Item do aparelho não encontrado".to_string());
    }
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(p.as_os_str()), None).map_err(|e| e.to_string()) }
}

fn run(op: &IFileOperation) -> Result<(), String> {
    unsafe {
        op.PerformOperations().map_err(|e| e.message().to_string())?;
        if op.GetAnyOperationsAborted().map(|b| b.as_bool()).unwrap_or(false) {
            return Err("Cancelado".into());
        }
    }
    Ok(())
}

/// Manda para a Lixeira (sem perguntar, como o Explorer; pergunta só se
/// algum item fosse apagado de vez). Devolve os itens que já não existiam: o resto vai mesmo assim.
pub fn recycle(hwnd: HWND, items: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let op = file_op(hwnd, FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOFX_WANTNUKEWARNING | FOFX_SHOWELEVATIONPROMPT)?;
    let mut sumidos = Vec::new();
    let mut na_fila = 0;
    unsafe {
        for p in items {
            match shell_item(p) {
                Ok(it) => {
                    op.DeleteItem(&it, None).map_err(|e| e.to_string())?;
                    na_fila += 1;
                }
                Err(_) => sumidos.push(p.clone()),
            }
        }
    }
    // sem nenhum item na fila, não há o que o shell executar
    if na_fila > 0 {
        run(&op)?;
    }
    if na_fila == 0 {
        let nomes: Vec<String> = sumidos.iter().map(|p| p.display().to_string()).collect();
        return Err(format!("Não encontrado: {}", nomes.join(", ")));
    }
    Ok(sumidos)
}

/// Anota o que o shell copiou/moveu de verdade: (origem, onde foi parar).
/// É o único jeito de saber o nome final quando houve colisão ("foto (2).jpg").
#[windows::core::implement(IFileOperationProgressSink)]
struct Sink {
    done: std::sync::Arc<std::sync::Mutex<Vec<(PathBuf, PathBuf)>>>,
}

fn item_path(it: Option<&IShellItem>) -> Option<PathBuf> {
    unsafe {
        let p = it?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.filter(|s| !s.is_empty()).map(PathBuf::from)
    }
}

/// Deu certo e criou um item novo? Pular, mesclar numa pasta que já
/// existia ou "já feito" não contam (desfazer mexeria no que não é nosso).
fn really_done(hr: windows::core::HRESULT) -> bool {
    hr == windows::Win32::Foundation::S_OK || hr == COPYENGINE_S_COLLISIONRESOLVED || hr == COPYENGINE_S_KEEP_BOTH || hr == COPYENGINE_S_DONT_PROCESS_CHILDREN
}

impl Sink_Impl {
    fn note(&self, src: Option<&IShellItem>, hr: windows::core::HRESULT, made: Option<&IShellItem>) {
        if !really_done(hr) {
            return;
        }
        if let (Some(a), Some(b)) = (item_path(src), item_path(made)) {
            if let Ok(mut d) = self.done.lock() {
                d.push((a, b));
            }
        }
    }
}

#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: windows::core::HRESULT) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Option<&IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Option<&IShellItem>, _: &PCWSTR, _: windows::core::HRESULT, _: Option<&IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Option<&IShellItem>, _: Option<&IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, item: Option<&IShellItem>, _: Option<&IShellItem>, _: &PCWSTR, hr: windows::core::HRESULT, made: Option<&IShellItem>) -> windows::core::Result<()> {
        self.note(item, hr, made);
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Option<&IShellItem>, _: Option<&IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, item: Option<&IShellItem>, _: Option<&IShellItem>, _: &PCWSTR, hr: windows::core::HRESULT, made: Option<&IShellItem>) -> windows::core::Result<()> {
        self.note(item, hr, made);
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Option<&IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, _: Option<&IShellItem>, _: windows::core::HRESULT, _: Option<&IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Option<&IShellItem>, _: &PCWSTR) -> windows::core::Result<()> {
        Ok(())
    }
    fn PostNewItem(&self, _: u32, _: Option<&IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: windows::core::HRESULT, _: Option<&IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

/// Resultado de copiar/mover: pares (origem, destino) do que foi feito de
/// verdade (mesmo se no fim deu erro ou foi cancelado no meio) e o erro.
pub struct Transfer {
    pub done: Vec<(PathBuf, PathBuf)>,
    pub result: Result<(), String>,
}

/// Copia ou move. Cada pedido: (item, pasta de destino, nome novo). Nome
/// repetido nunca sobrescreve: vira "(2)" / "- Cópia".
fn transfer_each(hwnd: HWND, jobs: &[(PathBuf, PathBuf, Option<String>)], mv: bool) -> Transfer {
    let fail = |e: String| Transfer { done: Vec::new(), result: Err(e) };
    let op = match file_op(hwnd, FOF_ALLOWUNDO | FOF_RENAMEONCOLLISION | FOFX_SHOWELEVATIONPROMPT) {
        Ok(op) => op,
        Err(e) => return fail(e),
    };
    // o que já existia em cada destino não pode ser tomado como "criado agora"
    // (cada pasta lida uma vez só, mesmo com milhares de itens indo para ela)
    let mut before = std::collections::HashSet::new();
    let mut listed = std::collections::HashSet::new();
    for (_, d, _) in jobs {
        if listed.insert(d.as_path()) {
            before.extend(super::pares::listing(d).unwrap_or_default());
        }
    }
    let done = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink: IFileOperationProgressSink = Sink { done: done.clone() }.into();
    unsafe {
        let cookie = op.Advise(&sink).ok();
        // item cuja origem ou pasta sumiu fica de fora; o resto vai mesmo assim
        let mut asked = Vec::new();
        let mut skipped = None;
        for (p, d, name) in jobs {
            let (it, di) = match (shell_item(p), shell_item(d)) {
                (Ok(it), Ok(di)) => (it, di),
                (Err(e), _) | (_, Err(e)) => {
                    skipped.get_or_insert(e);
                    continue;
                }
            };
            let name = name.as_deref().map(HSTRING::from);
            let name = name.as_ref().map(|h| PCWSTR(h.as_ptr())).unwrap_or(PCWSTR::null());
            let r = if mv { op.MoveItem(&it, &di, name, None) } else { op.CopyItem(&it, &di, name, None) };
            match r {
                Ok(()) => asked.push((p.clone(), d.clone())),
                Err(e) => {
                    skipped.get_or_insert(e.to_string());
                }
            }
        }
        if asked.is_empty() {
            if let Some(c) = cookie {
                let _ = op.Unadvise(c);
            }
            return fail(skipped.unwrap_or_else(|| "Nada a fazer".into()));
        }
        let result = run(&op).and(skipped.map_or(Ok(()), Err));
        if let Some(c) = cookie {
            let _ = op.Unadvise(c);
        }
        let got = std::mem::take(&mut *done.lock().unwrap_or_else(|e| e.into_inner()));
        let kept = super::pares::keep_top_level(&asked, &before, got);
        Transfer { done: kept.into_iter().filter(|(_, d)| d.exists()).collect(), result }
    }
}

/// Copia ou move `items` para `dest` (nomes repetidos viram "- Cópia" / "(2)").
pub fn transfer(hwnd: HWND, items: &[PathBuf], dest: &Path, mv: bool) -> Transfer {
    let jobs: Vec<(PathBuf, PathBuf, Option<String>)> = items.iter().map(|p| (p.clone(), dest.to_path_buf(), None)).collect();
    transfer_each(hwnd, &jobs, mv)
}

/// Desfaz um mover: cada (onde está, onde estava) volta com o nome de antes.
/// Se o nome antigo já foi tomado, o Windows dá outro ("(2)"): nunca sobrescreve.
pub fn move_back(hwnd: HWND, pairs: &[(PathBuf, PathBuf)]) -> Transfer {
    let jobs: Vec<(PathBuf, PathBuf, Option<String>)> = pairs
        .iter()
        .filter_map(|(now, before)| Some((now.clone(), before.parent()?.to_path_buf(), before.file_name().map(|n| n.to_string_lossy().to_string()))))
        .collect();
    let mut t = transfer_each(hwnd, &jobs, true);
    if jobs.len() < pairs.len() && t.result.is_ok() {
        t.result = Err("Caminho sem pasta".into());
    }
    t
}

/// Arquivos na área de transferência (Copiar/Recortar do Explorer) e se é para mover.
pub fn clipboard_files(hwnd: HWND) -> Option<(Vec<PathBuf>, bool)> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW};
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows::Win32::Foundation::HGLOBAL;
    const CF_HDROP: u32 = 15;
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP).is_err() {
            return None;
        }
        OpenClipboard(hwnd).ok()?;
        let mut files = Vec::new();
        let mut mv = false;
        if let Ok(h) = GetClipboardData(CF_HDROP) {
            let hdrop = HDROP(h.0);
            let n = DragQueryFileW(hdrop, u32::MAX, None);
            for i in 0..n {
                let len = DragQueryFileW(hdrop, i, None) as usize;
                let mut buf = vec![0u16; len + 1];
                DragQueryFileW(hdrop, i, Some(&mut buf));
                files.push(PathBuf::from(String::from_utf16_lossy(&buf[..len])));
            }
        }
        let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        if let Ok(h) = GetClipboardData(fmt) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u32;
            if !p.is_null() {
                mv = *p & 2 != 0; // DROPEFFECT_MOVE
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        (!files.is_empty()).then_some((files, mv))
    }
}

/// Tira da Lixeira o que estava em `paths` (o mais recente de cada nome).
/// Devolve quantos voltaram.
pub fn restore(hwnd: HWND, paths: &[PathBuf]) -> usize {
    use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
    // System.Recycle.DeletedFrom / System.Recycle.DateDeleted
    let fmtid = GUID::from_u128(0x9b174b33_40ff_11d2_a27e_00c04fc30871);
    let from_key = PROPERTYKEY { fmtid, pid: 2 };
    let date_key = PROPERTYKEY { fmtid, pid: 3 };
    let norm = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    unsafe {
        let Ok(bin) = SHGetKnownFolderItem::<_, IShellItem>(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None) else { return 0 };
        let Ok(en) = bin.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return 0 };
        // para cada caminho pedido: (item, data) do apagado mais recente
        let mut best: Vec<Option<(IShellItem, u64)>> = vec![None; paths.len()];
        loop {
            let mut got = [None];
            let mut n = 0u32;
            if en.Next(&mut got, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(item) = got[0].take() else { break };
            let Ok(i2) = item.cast::<IShellItem2>() else { continue };
            let Ok(from) = i2.GetString(&from_key) else { continue };
            let folder = from.to_string().unwrap_or_default().to_lowercase();
            CoTaskMemFree(Some(from.0 as _));
            let Ok(name) = item.GetDisplayName(SIGDN_NORMALDISPLAY) else { continue };
            let name_s = name.to_string().unwrap_or_default().to_lowercase();
            CoTaskMemFree(Some(name.0 as _));
            let when = i2.GetFileTime(&date_key).map(|f| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64).unwrap_or(0);
            for (k, p) in paths.iter().enumerate() {
                let parent = p.parent().map(norm).unwrap_or_default();
                if parent != folder.trim_end_matches('\\') {
                    continue;
                }
                let full = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                let stem = p.file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
                // o nome de exibição às vezes é o caminho inteiro de antes
                if (name_s == full || name_s == stem || name_s == norm(p)) && best[k].as_ref().is_none_or(|(_, w)| when > *w) {
                    best[k] = Some((item.clone(), when));
                }
            }
        }
        let mut ok = 0;
        for (item, _) in best.into_iter().flatten() {
            let Ok(cm) = item.BindToHandler::<_, IContextMenu>(None, &BHID_SFUIObject) else { continue };
            let info = CMINVOKECOMMANDINFO {
                cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                fMask: 0x400, // CMIC_MASK_FLAG_NO_UI
                hwnd,
                lpVerb: PCSTR(c"undelete".as_ptr() as *const u8),
                nShow: SW_SHOWNORMAL.0,
                ..Default::default()
            };
            if cm.InvokeCommand(&info).is_ok() {
                ok += 1;
            }
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mexe na Lixeira de verdade (só com um arquivo temporário): rodar à mão.
    #[test]
    #[ignore]
    fn recycle_and_restore() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let dir = std::env::temp_dir().join(format!("ilhota-lixeira-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("volta.txt");
        std::fs::write(&f, "oi").unwrap();
        recycle(HWND::default(), &[f.clone()]).unwrap();
        assert!(!f.exists());
        assert_eq!(restore(HWND::default(), &[f.clone()]), 1);
        assert!(f.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Copia e move arquivos de verdade (numa pasta temporária) com nomes
    /// repetidos e confere os pares que o shell devolve: rodar à mão.
    #[test]
    #[ignore]
    fn transfer_with_collisions() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let dir = std::env::temp_dir().join(format!("ilhota-colisao-{}", std::process::id()));
        let (src, dst) = (dir.join("origem"), dir.join("destino"));
        std::fs::create_dir_all(src.join("pasta")).unwrap();
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(src.join("a.txt"), "origem a").unwrap();
        std::fs::write(src.join("b.txt"), "origem b").unwrap();
        std::fs::write(src.join("pasta").join("x.txt"), "x").unwrap();
        std::fs::write(dst.join("a.txt"), "ja estava").unwrap();
        std::fs::create_dir_all(dst.join("pasta")).unwrap();
        let h = HWND::default();

        // mover com colisão: o par aponta para o nome novo, nada sobrescrito
        let t = transfer(h, &[src.join("a.txt"), src.join("pasta")], &dst, true);
        println!("mover: {:?} {:?}", t.done, t.result);
        assert!(t.result.is_ok());
        assert_eq!(t.done.len(), 2);
        for (s, d) in &t.done {
            assert!(!s.exists() && d.exists() && d.parent() == Some(dst.as_path()));
        }
        let (_, a2) = t.done.iter().find(|(s, _)| s.ends_with("a.txt")).unwrap();
        assert_ne!(a2, &dst.join("a.txt"));
        assert_eq!(std::fs::read_to_string(a2).unwrap(), "origem a");
        assert_eq!(std::fs::read_to_string(dst.join("a.txt")).unwrap(), "ja estava");
        let (_, p2) = t.done.iter().find(|(s, _)| s.ends_with("pasta")).unwrap();
        assert_ne!(p2, &dst.join("pasta"));
        assert!(p2.join("x.txt").exists());

        // copiar duas vezes: a segunda vira outro nome
        let c1 = transfer(h, &[src.join("b.txt")], &dst, false);
        let c2 = transfer(h, &[src.join("b.txt")], &dst, false);
        println!("copiar: {:?} / {:?}", c1.done, c2.done);
        assert_eq!(c1.done, vec![(src.join("b.txt"), dst.join("b.txt"))]);
        assert_eq!(c2.done.len(), 1);
        assert_ne!(c2.done[0].1, dst.join("b.txt"));
        assert!(src.join("b.txt").exists() && c2.done[0].1.exists());

        // desfazer o mover com o nome antigo já tomado: volta com outro nome
        std::fs::write(src.join("a.txt"), "novo no lugar").unwrap();
        let back: Vec<(PathBuf, PathBuf)> = t.done.iter().map(|(s, d)| (d.clone(), s.clone())).collect();
        let u = move_back(h, &back);
        println!("desfazer: {:?} {:?}", u.done, u.result);
        assert!(u.result.is_ok());
        assert_eq!(u.done.len(), 2);
        assert_eq!(std::fs::read_to_string(src.join("a.txt")).unwrap(), "novo no lugar");
        let (_, a3) = u.done.iter().find(|(s, _)| s == a2).unwrap();
        assert_ne!(a3, &src.join("a.txt"));
        assert_eq!(std::fs::read_to_string(a3).unwrap(), "origem a");
        assert!(src.join("pasta").join("x.txt").exists());

        // uma das pastas de antes sumiu: o resto volta mesmo assim
        let (b1, b2) = (c1.done[0].1.clone(), c2.done[0].1.clone());
        let u2 = move_back(h, &[(b2.clone(), dir.join("sumiu").join("b.txt")), (b1, src.join("b1.txt"))]);
        println!("desfazer sem pasta: {:?} {:?}", u2.done, u2.result);
        assert!(u2.result.is_err());
        assert_eq!(u2.done.len(), 1);
        assert!(src.join("b1.txt").exists() && b2.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------- nomes de exibição ----------

thread_local! {
    static DISPLAY: RefCell<std::collections::HashMap<PathBuf, String>> = RefCell::new(std::collections::HashMap::new());
}

/// Nome que o Windows mostra para a pasta ("Imagens" para Pictures, "Disco
/// Local (C:)" para C:\). Guardado depois da primeira vez.
pub fn display_name(path: &Path) -> String {
    if super::fs::is_shell(path) {
        return super::fs::shell_name(path);
    }
    if let Some(n) = DISPLAY.with(|d| d.borrow().get(path).cloned()) {
        return n;
    }
    let fallback = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| path.to_string_lossy().trim_end_matches('\\').to_string());
    // o shell iria até o servidor, e um desligado travaria o desenho
    if super::fs::de_rede(path) {
        return fallback;
    }
    let name = unsafe {
        let mut fi = SHFILEINFOW::default();
        let p = HSTRING::from(path.as_os_str());
        let r = SHGetFileInfoW(&p, FILE_ATTRIBUTE_DIRECTORY, Some(&mut fi), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_DISPLAYNAME);
        let n = fi.szDisplayName.iter().position(|c| *c == 0).unwrap_or(0);
        if r != 0 && n > 0 {
            String::from_utf16_lossy(&fi.szDisplayName[..n])
        } else {
            fallback
        }
    };
    DISPLAY.with(|d| d.borrow_mut().insert(path.to_path_buf(), name.clone()));
    name
}
