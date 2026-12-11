//! Caminhos e apps da dock: a chave que casa fixado com janela aberta, apps da Loja
//! (família do pacote, id no manifesto), fixados e pastas de apps, consertar caminho
//! de versão, nomes e ícones, ativar e lançar, lixeira e arquivos recentes das pilhas.

use super::*;

pub(super) fn norm(p: &str) -> String {
    p.trim().trim_matches('"').replace('/', "\\").to_lowercase()
}

/// App da Microsoft Store: a família do pacote ("Claude_pzs8sxrjxfjjc"), igual em
/// todas as versões. Aceita o caminho do exe (com a pasta da versão) ou
/// "shell:AppsFolder\Família!Id".
pub fn appx_family(p: &str) -> Option<String> {
    let p = p.trim().trim_matches('"').replace('/', "\\");
    // minúsculas só no ASCII: o to_lowercase muda o tamanho de algumas letras ("İ", o "K" do
    // Kelvin), e o índice achado em `low` cortaria `p` fora do lugar (ou no meio de uma letra: pânico)
    let low = p.to_ascii_lowercase();
    if let Some(rest) = low.strip_prefix("shell:appsfolder\\") {
        let fam = &p[p.len() - rest.len()..];
        return fam.split('!').next().filter(|f| f.contains('_')).map(|f| f.to_string());
    }
    let i = low.find("\\windowsapps\\")? + "\\windowsapps\\".len();
    let dir = p[i..].split('\\').next()?;
    // "Claude_18.35363.2.0_x64__pzs8sxrjxfjjc" → nome + editor
    let (left, publisher) = dir.split_once("__")?;
    let name = left.split('_').next()?;
    (!name.is_empty() && !publisher.is_empty()).then(|| format!("{name}_{publisher}"))
}

/// Chave para casar fixado com janela aberta (a mesma para qualquer versão).
pub(super) fn app_key(p: &str) -> String {
    match appx_family(p) {
        Some(f) => format!("appx:{}", f.to_lowercase()),
        None => norm(p),
    }
}

/// Id do app no manifesto do pacote (o `<Application>` cujo exe é este).
pub fn manifest_app_id(manifest: &str, rel_exe: &str) -> Option<String> {
    let rel = rel_exe.replace('/', "\\").to_lowercase();
    let mut first = None;
    for part in manifest.split("<Application ").skip(1) {
        let tag = part.split('>').next().unwrap_or("");
        let attr = |name: &str| {
            let k = format!("{name}=\"");
            let i = tag.find(&k)? + k.len();
            Some(tag[i..].split('"').next()?.to_string())
        };
        let Some(id) = attr("Id") else { continue };
        if attr("Executable").is_some_and(|e| e.replace('/', "\\").to_lowercase() == rel) {
            return Some(id);
        }
        first.get_or_insert(id);
    }
    first
}

/// Exe dentro de WindowsApps → "shell:AppsFolder\Família!Id" (não quebra quando atualiza).
pub(super) fn appx_shell_path(exe: &str) -> Option<String> {
    let fam = appx_family(exe)?;
    if exe.to_lowercase().starts_with("shell:") {
        return None;
    }
    let low = exe.to_ascii_lowercase(); // mesmo tamanho de `exe`: o índice serve nos dois
    let i = low.find("\\windowsapps\\")? + "\\windowsapps\\".len();
    let dir_len = exe[i..].find('\\')?;
    let pkg = &exe[..i + dir_len];
    let rel = &exe[i + dir_len + 1..];
    let manifest = std::fs::read_to_string(Path::new(pkg).join("AppxManifest.xml")).ok()?;
    let id = manifest_app_id(&manifest, rel)?;
    Some(format!("shell:AppsFolder\\{fam}!{id}"))
}

/// Pasta de apps na lista de fixados: "@Nome>app1>app2".
pub(super) fn folder_parse(p: &str) -> Option<(String, Vec<String>)> {
    let rest = p.strip_prefix('@')?;
    let mut it = rest.split('>');
    let name = it.next()?.trim().to_string();
    let items: Vec<String> = it.map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
    (!name.is_empty()).then_some((name, items))
}

pub(super) fn folder_pin(name: &str, items: &[String]) -> String {
    let mut s = format!("@{}", name.replace(['>', '|', '@'], " "));
    for i in items {
        s.push('>');
        s.push_str(i);
    }
    s
}

/// Como guardar um fixado: apps da loja pelo id do pacote, o resto como está.
pub(super) fn pin_form(p: &str) -> String {
    if p.starts_with('@') {
        return p.to_string();
    }
    appx_shell_path(p).unwrap_or_else(|| p.to_string())
}

/// Exe que sumiu (o app atualizou e mudou de pasta, ex. "Discord\app-1.0.9187"):
/// procura a pasta irmã mais nova com o mesmo arquivo.
pub(super) fn repair_path(p: &str) -> Option<String> {
    let path = Path::new(p);
    if path.exists() || p.to_lowercase().starts_with("shell:") {
        return None;
    }
    let file = path.file_name()?;
    let dir = path.parent()?;
    let root = dir.parent()?;
    let dname = dir.file_name()?.to_string_lossy().to_lowercase();
    let prefix: String = dname.chars().take_while(|c| !c.is_ascii_digit()).collect();
    if prefix.is_empty() || prefix.len() == dname.len() {
        return None;
    }
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for e in std::fs::read_dir(root).ok()?.flatten() {
        let n = e.file_name().to_string_lossy().to_lowercase();
        let cand = e.path().join(file);
        if n.starts_with(&prefix) && cand.is_file() {
            let t = e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            if best.as_ref().is_none_or(|b| t > b.0) {
                best = Some((t, cand));
            }
        }
    }
    best.map(|b| b.1.display().to_string())
}

/// Fixados da config ("C:\...\app.exe|C:\...\atalho.lnk").
pub fn pins(s: &str) -> Vec<String> {
    s.split('|').map(|p| p.trim().trim_matches('"').to_string()).filter(|p| !p.is_empty()).collect()
}

/// Liga/desliga o fixado `path` na lista.
pub fn toggle_pin(list: &str, path: &str) -> String {
    let mut v = pins(list);
    let k = norm(path);
    if let Some(i) = v.iter().position(|p| norm(p) == k) {
        v.remove(i);
    } else {
        v.push(path.to_string());
    }
    v.join("|")
}

/// Destino de um atalho .lnk (para casar com o exe aberto).
pub(super) fn lnk_target(path: &str) -> Option<String> {
    unsafe {
        let link: IShellLinkW = windows::Win32::System::Com::CoCreateInstance(&ShellLink, None, windows::Win32::System::Com::CLSCTX_INPROC_SERVER).ok()?;
        let pf: windows::Win32::System::Com::IPersistFile = link.cast().ok()?;
        pf.Load(&HSTRING::from(path), windows::Win32::System::Com::STGM_READ).ok()?;
        let mut buf = [0u16; 520];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
        (n > 0).then(|| String::from_utf16_lossy(&buf[..n]))
    }
}

/// Nome que o Explorer mostra ("Documentos" para C:\Users\x\Documents).
fn display_name(path: &str) -> Option<String> {
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let p = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok()?;
        let s = p.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

/// Nome bonito do programa ("Google Chrome"), da descrição do exe.
pub(crate) fn app_name(path: &str) -> String {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let stem = Path::new(path).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    if path.to_lowercase().starts_with("shell:") {
        return display_name(path).unwrap_or_else(|| appx_family(path).map(|f| f.split('_').next().unwrap_or("").rsplit('.').next().unwrap_or("").to_string()).unwrap_or(stem));
    }
    if Path::new(path).is_dir() {
        return display_name(path).unwrap_or(stem);
    }
    if path.to_lowercase().ends_with(".lnk") {
        return stem;
    }
    unsafe {
        let p = HSTRING::from(path);
        let n = GetFileVersionInfoSizeW(&p, None);
        if n > 0 {
            let mut buf = vec![0u8; n as usize];
            if GetFileVersionInfoW(&p, 0, n, buf.as_mut_ptr() as *mut _).is_ok() {
                let mut ptr: *mut core::ffi::c_void = std::ptr::null_mut();
                let mut len = 0u32;
                let mut langs: Vec<String> = Vec::new();
                if VerQueryValueW(buf.as_ptr() as *const _, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() && len >= 4 {
                    let t = std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize);
                    for pair in t.chunks(2).filter(|c| c.len() == 2) {
                        langs.push(format!("{:04x}{:04x}", pair[0], pair[1]));
                    }
                }
                langs.extend(["040904b0".to_string(), "041604b0".to_string()]);
                for l in langs {
                    let q = HSTRING::from(format!("\\StringFileInfo\\{l}\\FileDescription"));
                    if VerQueryValueW(buf.as_ptr() as *const _, &q, &mut ptr, &mut len).as_bool() && len > 1 {
                        let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize - 1));
                        // há exe com o tamanho errado na versão: o texto acaba no primeiro zero
                        let s = s.split('\0').next().unwrap_or("").trim().to_string();
                        if !s.is_empty() && s.len() < 40 {
                            return s;
                        }
                    }
                }
            }
        }
    }
    let mut c = stem.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or(stem)
}

/// Ícone grande do arquivo (com transparência).
pub(super) fn big_icon(path: &str, px: i32) -> Option<HBITMAP> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        item.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()
    }
}

/// Miniatura (foto, vídeo, PDF) se o Windows já tem pronta; senão o ícone.
pub(super) fn file_image(path: &str, px: i32) -> Option<HBITMAP> {
    unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let sz = SIZE { cx: px, cy: px };
        item.GetImage(sz, SIIGBF_BIGGERSIZEOK | SIIGBF_INCACHEONLY).or_else(|_| item.GetImage(sz, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)).ok()
    }
}

pub(super) fn window_icon(h: HWND) -> Option<HICON> {
    unsafe {
        let mut res = 0usize;
        for kind in [ICON_BIG, ICON_SMALL2] {
            if SendMessageTimeoutW(h, WM_GETICON, WPARAM(kind as usize), LPARAM(0), SMTO_ABORTIFHUNG, 100, Some(&mut res)).0 != 0 && res != 0 {
                return Some(HICON(res as _));
            }
        }
        let c = GetClassLongPtrW(h, GCLP_HICON);
        (c != 0).then(|| HICON(c as _))
    }
}

pub(super) fn window_title(h: HWND) -> String {
    let mut t = [0u16; 256];
    let n = unsafe { GetWindowTextW(h, &mut t) } as usize;
    String::from_utf16_lossy(&t[..n])
}

pub(super) fn activate(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            // restaurar já (o foco vem logo depois); só um app travado fica sem esperar
            if IsHungAppWindow(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            } else {
                let _ = ShowWindow(h, SW_RESTORE);
            }
        }
        // o Windows só deixa trocar o foco logo depois de uma tecla: um Alt solto
        keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
        keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        let _ = SetForegroundWindow(h);
        // o Windows recusou (trava de foco): o que o Alt+Tab usa não tem essa trava
        if GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) != h {
            crate::log("dock: SetForegroundWindow não pegou; usando SwitchToThisWindow");
            SwitchToThisWindow(h, true);
        }
    }
}

pub(super) fn launch(path: &str) {
    launch_args(path, "");
}

/// O ShellExecute pode demorar (antivírus, rede, app da Loja): numa thread a dock não congela,
/// e se falhar fica no log em vez de o clique "não fazer nada".
pub(super) fn launch_args(path: &str, args: &str) {
    let (path, args) = (path.to_string(), args.to_string());
    std::thread::spawn(move || unsafe {
        use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        // NOASYNC: a thread acaba logo, e Loja/associações terminam o trabalho depois da chamada
        use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW};
        let (file, par) = (HSTRING::from(path.as_str()), HSTRING::from(args.as_str()));
        let mut info = SHELLEXECUTEINFOW { cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOASYNC, lpVerb: w!("open"), lpFile: PCWSTR(file.as_ptr()), lpParameters: PCWSTR(par.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
        if let Err(e) = ShellExecuteExW(&mut info) {
            crate::log(&format!("dock: não consegui abrir {path}: {e}"));
        }
        if com {
            CoUninitialize();
        }
    });
}

/// Aperta Win+`key` (Win+A, Win+N, Win+B).
pub(super) fn win_key(key: u8) {
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_LWIN;
    unsafe {
        keybd_event(VK_LWIN.0 as u8, 0, Default::default(), 0);
        keybd_event(key, 0, Default::default(), 0);
        keybd_event(key, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_LWIN.0 as u8, 0, KEYEVENTF_KEYUP, 0);
    }
}

/// A Lixeira tem alguma coisa?
pub(super) fn trash_has_items() -> bool {
    unsafe {
        let mut q = SHQUERYRBINFO { cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        SHQueryRecycleBinW(PCWSTR::null(), &mut q).is_ok() && q.i64NumItems > 0
    }
}

/// Ícone da lixeira vazia/cheia no tamanho `px`.
pub(super) fn trash_icon(full: bool, px: i32) -> Option<HICON> {
    unsafe {
        let mut info = SHSTOCKICONINFO { cbSize: std::mem::size_of::<SHSTOCKICONINFO>() as u32, ..Default::default() };
        SHGetStockIconInfo(if full { SIID_RECYCLERFULL } else { SIID_RECYCLER }, SHGSI_ICONLOCATION, &mut info).ok()?;
        let n = info.szPath.iter().position(|c| *c == 0).unwrap_or(0);
        let path = String::from_utf16_lossy(&info.szPath[..n]);
        let mut big = HICON::default();
        let size = (px as u32 & 0xffff) | (16u32 << 16);
        SHDefExtractIconW(&HSTRING::from(path), info.iIcon, 0, Some(&mut big), None, size).ok().ok()?;
        (!big.is_invalid()).then_some(big)
    }
}

/// Manda os arquivos para a Lixeira (com desfazer; o Windows avisa se não der).
pub(super) fn to_trash(files: Vec<PathBuf>, hwnd: isize) {
    std::thread::spawn(move || {
        let mut from: Vec<u16> = Vec::new();
        for f in &files {
            from.extend(f.display().to_string().encode_utf16());
            from.push(0);
        }
        from.push(0);
        let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(from.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING).0 as u16, ..Default::default() };
        unsafe {
            let r = SHFileOperationW(&mut op);
            super::lista::BG_TRASH.store(trash_has_items(), std::sync::atomic::Ordering::Relaxed); // o ícone muda na hora
            if r != 0 {
                crate::log(&format!("dock: lixeira falhou ({r})"));
            }
        }
        unsafe {
            let _ = PostMessageW(HWND(hwnd as _), WM_TRASH, WPARAM(0), LPARAM(0));
        }
    });
}

/// Abre os arquivos com o programa (`"a.txt" "b.png"`).
pub(super) fn open_with(app: &str, files: &[PathBuf]) {
    let args = files.iter().map(|f| format!("\"{}\"", f.display())).collect::<Vec<_>>().join(" ");
    launch_args(app, &args);
}

/// Copia os arquivos para a pasta (nunca sobrescreve).
pub(super) fn copy_into(dir: &Path, files: &[PathBuf]) {
    let (dir, files) = (dir.to_path_buf(), files.to_vec());
    std::thread::spawn(move || copy_now(&dir, &files)); // arquivo grande ou de rede não trava a dock
}

fn copy_now(dir: &Path, files: &[PathBuf]) {
    for f in files.iter().filter(|f| f.is_file()) {
        let Some(name) = f.file_name() else { continue };
        let dest = dir.join(name);
        if !dest.exists() && f.parent() != Some(dir) {
            if let Err(e) = std::fs::copy(f, &dest) {
                crate::log(&format!("dock: não copiei {}: {e}", f.display()));
            }
        }
    }
}

/// Arquivos mais recentes da pasta (para a pilha).
pub(super) fn recent_files(dir: &Path, n: usize) -> Vec<(PathBuf, String)> {
    const TEMP: &[&str] = &["crdownload", "part", "partial", "download", "opdownload", "tmp"];
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with('.') || name.starts_with('~') || name == "desktop.ini" || name == "thumbs.db" {
                return None;
            }
            let ext = Path::new(&name).extension().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
            if TEMP.contains(&ext.as_str()) {
                return None;
            }
            let md = e.metadata().ok()?;
            let t = md.modified().or_else(|_| md.created()).ok()?;
            Some((t, e.path()))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(n).map(|(_, p)| (p.clone(), p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default())).collect()
}
