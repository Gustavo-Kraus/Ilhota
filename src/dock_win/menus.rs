//! Menus: o menu simples, os da bandeja, da lixeira e do relógio, os apps em segundo
//! plano (e fechar à força) e o menu do botão direito de cada app.

use super::*;

/// Menu simples: mostra e devolve o id escolhido (0 = nada).
pub(super) fn popup(hwnd: HWND, items: &[(usize, &str, bool)]) -> usize {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return 0 };
        for (id, text, enabled) in items {
            if *id == 0 && text.is_empty() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            } else {
                let _ = AppendMenuW(menu, if *enabled { MF_STRING } else { MF_STRING | MF_GRAYED }, *id, &HSTRING::from(*text));
            }
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        cmd
    }
}

/// Corta o texto com "…" para caber em `max` pixels.
pub(super) fn fit_text(r: &mut Renderer, t: &str, max: f32, size: f32, bold: bool) -> String {
    if r.text_width(t, size, bold) <= max {
        return t.to_string();
    }
    let mut v: Vec<char> = t.chars().collect();
    while v.len() > 1 {
        v.pop();
        let c = format!("{}…", v.iter().collect::<String>().trim_end());
        if r.text_width(&c, size, bold) <= max {
            return c;
        }
    }
    "…".into()
}

/// Botão da bandeja: atalhos do Windows (a barra de tarefas está escondida).
pub(super) fn tray_menu(hwnd: HWND) {
    with(|d| d.close_panel());
    let cmd = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let item = |m: HMENU, id: usize, text: &str, checked: bool| {
            let f = if checked { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(m, f, id, &HSTRING::from(text));
        };
        item(menu, 1, "Configurações rápidas (Wi-Fi, som…)", false);
        item(menu, 2, "Notificações e calendário", false);
        item(menu, 3, "Ícones da bandeja do Windows", false);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        item(menu, 4, "Gerenciador de Tarefas", false);
        item(menu, 5, "Configurações de som", false);
        item(menu, 6, "Configurações do Windows", false);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let c = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        c
    };
    match cmd {
        1 => win_key(b'A'),
        2 => win_key(b'N'),
        3 => {
            // mostra a barra do Windows um pouco e pula para os ícones escondidos
            *TRAY_PEEK.lock().unwrap() = Some(Instant::now());
            set_taskbar(false);
            win_key(b'B');
        }
        4 => launch("taskmgr.exe"),
        5 => launch("ms-settings:sound"),
        6 => launch("ms-settings:"),
        _ => {}
    }
}

/// Apps rodando com ícone na bandeja (o Windows guarda a lista em
/// `Control Panel\NotifyIconSettings`): (nome, exe).
pub(super) fn tray_apps() -> Vec<(String, String)> {
    use windows::core::PWSTR;
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    // caminhos de tudo que está rodando
    let mut running: HashSet<String> = HashSet::new();
    let own = unsafe { GetCurrentProcessId() };
    unsafe {
        if let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) {
            let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                if e.th32ProcessID != own {
                    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                        let mut buf = [0u16; 1024];
                        let mut n = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                            running.insert(app_key(&String::from_utf16_lossy(&buf[..n as usize])));
                        }
                        let _ = CloseHandle(h);
                    }
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
    }
    let folder = |g: &str| -> Option<String> {
        let id = match g.to_uppercase().as_str() {
            "{6D809377-6AF0-444B-8957-A3773F02200E}" => FOLDERID_ProgramFilesX64,
            "{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}" => FOLDERID_ProgramFilesX86,
            "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}" => FOLDERID_System,
            "{F38BF404-1D43-42F2-9305-67DE0B28FC23}" => FOLDERID_Windows,
            _ => return None,
        };
        crate::explorer::fs::known_folder(&id).map(|p| p.display().to_string())
    };
    let base = r"Control Panel\NotifyIconSettings";
    let mut out: Vec<(String, String)> = Vec::new();
    let mut seen = HashSet::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(base), 0, KEY_READ, &mut key).is_err() {
            return out;
        }
        let mut name = [0u16; 256];
        for i in 0.. {
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, PWSTR(name.as_mut_ptr()), &mut len, None, PWSTR::null(), None, None).is_err() {
                break;
            }
            let sub = format!("{base}\\{}", String::from_utf16_lossy(&name[..len as usize]));
            let mut buf = [0u16; 1024];
            let mut bytes = (buf.len() * 2) as u32;
            if RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(sub), w!("ExecutablePath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut bytes)).is_err() {
                continue;
            }
            let raw = String::from_utf16_lossy(&buf[..(bytes as usize / 2).saturating_sub(1)]);
            // "{GUID}\pasta\app.exe" → caminho de verdade
            let exe = match raw.strip_prefix('{').and_then(|r| r.split_once('}')) {
                Some((g, rest)) => match folder(&format!("{{{g}}}")) {
                    Some(f) => format!("{f}{rest}"),
                    None => continue,
                },
                None => raw,
            };
            let k = app_key(&exe);
            if !running.contains(&k) || !seen.insert(k) {
                continue;
            }
            let low = exe.to_lowercase();
            if low.ends_with("\\explorer.exe") || low.contains("\\system32\\") || low.contains("ilhota") {
                continue;
            }
            out.push((app_name(&exe), exe));
        }
        let _ = RegCloseKey(key);
    }
    out.sort_by_key(|a| fold(&a.0));
    // a própria Ilhota sempre aparece primeiro (clicar abre o menu dela)
    if let Some(me) = own_exe() {
        out.insert(0, ("Ilhota".into(), me));
    }
    out
}

/// Caminho do exe da Ilhota que está rodando.
fn own_exe() -> Option<String> {
    std::env::current_exe().ok().map(|p| p.display().to_string())
}

pub(super) fn is_own_exe(exe: &str) -> bool {
    own_exe().is_some_and(|me| app_key(&me) == app_key(exe))
}

/// Confirma antes de forçar o encerramento: o trabalho não salvo se perde.
pub(super) fn confirma_forcar(owner: HWND, nome: &str) -> bool {
    let texto = format!("Forçar o encerramento de {nome} fecha todas as janelas dele e o trabalho não salvo se perde. Continuar?");
    unsafe { MessageBoxW(owner, &HSTRING::from(texto), w!("Forçar encerrar"), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES }
}

/// Fecha à força um app de segundo plano (todos os processos com esse exe).
pub(super) fn kill_exe(exe: &str) {
    use windows::core::PWSTR;
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, TerminateProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE};
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    let want = app_key(exe);
    let file = Path::new(exe).file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let n = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..n]).to_lowercase() == file {
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, e.th32ProcessID) {
                    let mut buf = [0u16; 1024];
                    let mut len = buf.len() as u32;
                    if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok() && app_key(&String::from_utf16_lossy(&buf[..len as usize])) == want {
                        let _ = TerminateProcess(h, 1);
                    }
                    let _ = CloseHandle(h);
                }
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    crate::log(&format!("dock: encerrou {file}"));
}

fn trash_menu(hwnd: HWND) {
    with(|d| d.close_panel());
    let full = trash_has_items();
    match popup(hwnd, &[(1, "Abrir Lixeira", true), (2, "Esvaziar Lixeira…", full)]) {
        1 => launch("shell:RecycleBinFolder"),
        // o Windows pergunta antes de apagar
        2 => {
            let h = hwnd.0 as isize;
            std::thread::spawn(move || unsafe {
                let hwnd = HWND(h as _);
                let _ = SHEmptyRecycleBinW(hwnd, PCWSTR::null(), 0);
                super::lista::BG_TRASH.store(trash_has_items(), std::sync::atomic::Ordering::Relaxed);
                let _ = PostMessageW(hwnd, WM_TRASH, WPARAM(0), LPARAM(0));
            });
        }
        _ => {}
    }
}

fn clock_menu(hwnd: HWND) {
    let (focusing, main) = with(|d| (d.focusing(), d.main)).unwrap_or_default();
    let focus = if focusing { "Pausar o foco" } else { "Começar foco (esconde a dock e silencia avisos)" };
    match popup(hwnd, &[(4, focus, true), (1, "Calendário", true), (2, "Notificações e calendário do Windows", true), (3, "Ajustar data e hora", true)]) {
        4 => unsafe {
            let _ = PostMessageW(main, WM_DOCK, WPARAM(9), LPARAM(0));
        },
        1 => {
            with(|d| d.show_calendar());
        }
        2 => win_key(b'N'),
        3 => launch("ms-settings:dateandtime"),
        _ => {}
    }
}

/// O Explorer do Windows fixado, com a opção de usar o nosso ligada.
pub(super) fn own_explorer(a: &App) -> bool {
    a.stem() == "explorer" && crate::explorer::OWN.load(Ordering::Relaxed)
}

/// Minimiza todas as janelas que não são destas.
fn minimize_others(keep: &[HWND]) {
    let own = unsafe { GetCurrentProcessId() };
    for l in crate::layouts::live_windows() {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(l.hwnd, Some(&mut pid)) };
        if pid != own && !keep.contains(&l.hwnd) {
            unsafe {
                let _ = ShowWindowAsync(l.hwnd, SW_MINIMIZE);
            }
        }
    }
    if let Some(h) = keep.first() {
        activate(*h);
    }
}

/// Fecha à força os processos destas janelas (o app travou).
fn force_close(wins: &[HWND]) {
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    let own = unsafe { GetCurrentProcessId() };
    let mut done = HashSet::new();
    for w in wins {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(*w, Some(&mut pid)) };
        if pid == 0 || pid == own || !done.insert(pid) {
            continue;
        }
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_TERMINATE, false, pid) {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
        crate::log(&format!("dock: forçou fechar o processo {pid}"));
    }
}

/// Liga/desliga a prévia ao vivo do Windows (só a janela `target` aparece).
pub(super) fn live_preview(on: bool, target: HWND, keep: HWND) {
    unsafe {
        let Ok(dwm) = GetModuleHandleW(w!("dwmapi.dll")) else { return };
        // DwmpActivateLivePreview (sem nome, ordinal 113) — o mesmo que a barra de tarefas usa
        let Some(f) = GetProcAddress(dwm, windows::core::PCSTR(113usize as *const u8)) else { return };
        let f: unsafe extern "system" fn(BOOL, HWND, HWND, u32, usize) -> windows::core::HRESULT = std::mem::transmute(f);
        let _ = f(BOOL::from(on), target, keep, 1, 0);
    }
}

/// Programa que o Windows usa para abrir arquivos `.ext` (minúsculas).
fn assoc_exe(ext: &str) -> Option<String> {
    use windows::Win32::UI::Shell::{AssocQueryStringW, ASSOCF_NONE, ASSOCSTR_EXECUTABLE};
    let mut buf = [0u16; 520];
    let mut n = buf.len() as u32;
    unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_EXECUTABLE, &HSTRING::from(format!(".{ext}")), PCWSTR::null(), windows::core::PWSTR(buf.as_mut_ptr()), &mut n).ok().ok()? };
    let s = String::from_utf16_lossy(&buf[..(n as usize).saturating_sub(1).min(buf.len())]);
    (!s.is_empty()).then(|| norm(&s))
}

/// Arquivos abertos há pouco (pasta Recentes do Windows) que abrem com `exe`.
/// Último resultado de `recent_for`: clique direito repetido não refaz a varredura da pasta Recent.
static RECENT_CACHE: Mutex<Option<(Instant, String, usize, Vec<PathBuf>)>> = Mutex::new(None);

fn recent_for(exe: &str, max: usize) -> Vec<PathBuf> {
    if let Some((t, e, m, v)) = RECENT_CACHE.lock().unwrap().as_ref() {
        if e == exe && *m == max && t.elapsed() < std::time::Duration::from_secs(5) {
            return v.clone();
        }
    }
    let v = recent_disco(exe, max);
    *RECENT_CACHE.lock().unwrap() = Some((Instant::now(), exe.to_string(), max, v.clone()));
    v
}

fn recent_disco(exe: &str, max: usize) -> Vec<PathBuf> {
    let Some(dir) = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(r"Microsoft\Windows\Recent")) else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut lnks: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    lnks.sort_by(|a, b| b.0.cmp(&a.0));
    let want = norm(exe);
    let mut by_ext: std::collections::HashMap<String, bool> = std::collections::HashMap::new();
    let mut out = Vec::new();
    for (_, l) in lnks.into_iter().take(80) {
        // "relatorio.docx.lnk": a extensão vem do nome (sem abrir o atalho)
        let stem = l.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let Some(ext) = Path::new(&stem).extension().map(|x| x.to_string_lossy().to_lowercase()) else { continue };
        let ok = *by_ext.entry(ext.clone()).or_insert_with(|| assoc_exe(&ext).is_some_and(|e| e == want));
        if !ok {
            continue;
        }
        let Some(t) = lnk_target(&l.display().to_string()).filter(|t| Path::new(t).is_file()) else { continue };
        let t = PathBuf::from(t);
        if !out.contains(&t) {
            out.push(t);
        }
        if out.len() >= max {
            break;
        }
    }
    out
}

/// Ações rápidas do app: (rótulo, programa, argumentos).
pub(super) fn quick_actions(stem: &str, path: &str) -> Vec<(String, String, String)> {
    let mut v = Vec::new();
    let private = match stem {
        "msedge" => Some("--inprivate"),
        "firefox" => Some("-private-window"),
        "chrome" | "brave" | "vivaldi" | "opera" | "arc" => Some("--incognito"),
        _ => None,
    };
    if let Some(flag) = private {
        let label = if stem == "msedge" { "Nova janela InPrivate" } else { "Nova janela anônima" };
        v.push((label.to_string(), path.to_string(), flag.to_string()));
        v.push(("Nova janela".to_string(), path.to_string(), if stem == "firefox" { "-new-window" } else { "--new-window" }.to_string()));
    }
    if stem == "explorer" {
        for (name, id) in [("Downloads", &FOLDERID_Downloads), ("Documentos", &FOLDERID_Documents), ("Imagens", &FOLDERID_Pictures), ("Área de Trabalho", &FOLDERID_Desktop)] {
            if let Some(p) = crate::explorer::fs::known_folder(id) {
                v.push((name.to_string(), "explorer.exe".to_string(), format!("\"{}\"", p.display())));
            }
        }
    }
    v
}

/// Menu do botão direito em cima da posição `i`.
pub(super) fn context_menu(hwnd: HWND, i: usize) {
    match with(|d| d.kinds().get(i).copied()).flatten() {
        Some(Kind::Trash) => return trash_menu(hwnd),
        Some(Kind::Tray) => return tray_menu(hwnd),
        Some(Kind::Clock) => return clock_menu(hwnd),
        Some(Kind::Desktop | Kind::Tasks | Kind::Paginas | Kind::Papeis) => return,
        Some(Kind::App) if with(|d| d.app_at(i).is_some_and(|ai| d.apps[ai].appfolder())).unwrap_or(false) => {
            with(|d| d.close_panel());
            let key = with(|d| d.app_at(i).map(|ai| d.apps[ai].key.clone())).flatten().unwrap_or_default();
            match popup(hwnd, &[(1, "Abrir pasta", true), (2, "Desfazer pasta", true)]) {
                1 => {
                    with(|d| {
                        if let Some(ai) = d.apps.iter().position(|a| a.key == key) {
                            d.show_appfolder(ai);
                        }
                    });
                }
                2 => {
                    with(|d| d.folder_dissolve(&key));
                }
                _ => {}
            }
            return;
        }
        Some(Kind::Space) => {
            with(|d| d.close_panel());
            if popup(hwnd, &[(1, "Remover espaçador", true)]) == 1 {
                with(|d| {
                    if let Some(ai) = d.app_at(i) {
                        d.apps.remove(ai);
                        d.save_pins();
                        d.place();
                        d.kick();
                    }
                });
            }
            return;
        }
        _ => {}
    }
    // monta com a dock emprestada, mostra o menu sem ela
    let Some((main, info, pinned_all, extra, open_apps)) = with(|d| {
        d.close_panel();
        let app = d.app_at(i).filter(|ai| !d.apps[*ai].leaving).map(|ai| {
            let a = &d.apps[ai];
            (a.name.clone(), a.path.clone(), a.pinned, a.wins.clone(), a.folder)
        });
        let extra = d.app_at(i).map(|ai| {
            let a = &d.apps[ai];
            let music = d.media.as_ref().is_some_and(|m| a.matches(&m.app));
            (a.stem(), music, a.media_playing(d.media.as_ref()), !a.group.is_empty(), a.name.clone())
        });
        let open_apps: Vec<String> = d.apps.iter().filter(|a| !a.wins.is_empty() && !a.path.is_empty() && a.group.is_empty() && !a.leaving).map(|a| a.path.clone()).collect();
        (d.main, app, d.cfg.dock_apps.clone(), extra, open_apps)
    }) else {
        return;
    };
    const QUICK: usize = 20;
    const PLAY: usize = 40;
    const NEXT: usize = 41;
    const PREV: usize = 42;
    const LOCATE: usize = 43;
    const GROUP_NEW: usize = 44;
    const GROUP_DEL: usize = 45;
    const SPACE: usize = 46;
    const MIN_OTHERS: usize = 47;
    const KILL: usize = 48;
    let hung = with(|d| d.app_at(i).is_some_and(|ai| d.apps[ai].hung)).unwrap_or(false);
    const RECENT: usize = 60;
    let app_exe = with(|d| d.app_at(i).map(|ai| d.apps[ai].exe.clone())).flatten().unwrap_or_default();
    let recent = if app_exe.is_empty() || app_exe.ends_with(r"\explorer.exe") { Vec::new() } else { recent_for(&app_exe, 6) };
    let quick = match (&info, &extra) {
        (Some((_, path, _, _, false)), Some((stem, ..))) if !path.is_empty() => quick_actions(stem, path),
        _ => Vec::new(),
    };
    const NEW: usize = 1;
    const PIN: usize = 2;
    const CLOSE: usize = 3;
    const SETTINGS: usize = 4;
    const LAUNCHER: usize = 5;
    const PIN_DL: usize = 6;
    const PIN_DOCS: usize = 7;
    let downloads = crate::explorer::fs::known_folder(&FOLDERID_Downloads).map(|p| p.display().to_string());
    let documents = crate::explorer::fs::known_folder(&FOLDERID_Documents).map(|p| p.display().to_string());
    let has = |p: &Option<String>| p.as_ref().is_some_and(|p| pins(&pinned_all).iter().any(|x| norm(x) == norm(p)));
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let add = |id: usize, text: &str, enabled: bool| {
            let flags = if enabled { MF_STRING } else { MF_STRING | MF_GRAYED };
            let _ = AppendMenuW(menu, flags, id, &HSTRING::from(text));
        };
        match &info {
            Some((name, path, pinned, wins, folder)) => {
                add(0, name, false);
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                if !path.is_empty() {
                    add(NEW, if *folder { "Abrir pasta" } else if wins.is_empty() { "Abrir" } else { "Abrir nova janela" }, true);
                    add(PIN, if *pinned { "Desafixar da dock" } else { "Fixar na dock" }, true);
                }
                if !wins.is_empty() {
                    add(CLOSE, &if wins.len() == 1 { "Fechar".to_string() } else { format!("Fechar {} janelas", wins.len()) }, true);
                }
            }
            None => add(LAUNCHER, "Abrir o lançador", true),
        }
        if !quick.is_empty() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            for (k, (label, _, _)) in quick.iter().enumerate() {
                add(QUICK + k, label, true);
            }
        }
        if !recent.is_empty() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(0, "Recentes", false);
            for (k, f) in recent.iter().enumerate() {
                let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                add(RECENT + k, &format!("    {name}"), true);
            }
        }
        if let Some((_, true, playing, _, _)) = &extra {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(PLAY, if *playing { "Pausar" } else { "Tocar" }, true);
            add(NEXT, "Próxima música", true);
            add(PREV, "Música anterior", true);
        }
        if let Some((_, path, _, _, false)) = &info {
            if Path::new(path).is_file() {
                add(LOCATE, "Abrir local do arquivo", true);
            }
        }
        if extra.as_ref().is_some_and(|e| e.3) {
            add(GROUP_DEL, "Remover grupo", true);
        }
        if let Some((_, _, pinned, wins, _)) = &info {
            if !wins.is_empty() {
                add(MIN_OTHERS, "Minimizar as outras janelas", true);
            }
            if hung {
                add(KILL, "Forçar fechar (não está respondendo)", true);
            }
            if *pinned {
                add(SPACE, "Adicionar espaçador depois", true);
            }
        }
        if info.is_none() && open_apps.len() >= 2 {
            add(GROUP_NEW, "Novo grupo com os apps abertos", true);
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        if downloads.is_some() && !has(&downloads) {
            add(PIN_DL, "Fixar a pilha de Downloads", true);
        }
        if documents.is_some() && !has(&documents) {
            add(PIN_DOCS, "Fixar a pilha de Documentos", true);
        }
        add(SETTINGS, "Configurações da dock", true);
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_BOTTOMALIGN | TPM_CENTERALIGN | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, None).0 as usize;
        let _ = DestroyMenu(menu);
        let pin_path = |path: &str| {
            if path.is_empty() {
                return;
            }
            let (mut cfg, _) = crate::config::load();
            // já fixado (qualquer versão / forma)? tira; senão fixa na forma que não quebra
            let k = app_key(path);
            let cur = pins(&cfg.dock_apps);
            cfg.dock_apps = match cur.iter().find(|x| app_key(x) == k || norm(x) == norm(path)) {
                Some(x) => toggle_pin(&cfg.dock_apps, &x.clone()),
                None => toggle_pin(&cfg.dock_apps, &pin_form(path)),
            };
            if crate::settings::save(&cfg, &["dock_apps"]).is_ok() {
                with(|d| {
                    d.cfg.dock_apps = cfg.dock_apps.clone();
                    d.refresh();
                    d.place();
                    d.paint();
                });
                let _ = PostMessageW(main, WM_DOCK, WPARAM(3), LPARAM(0));
            }
        };
        match (cmd, info) {
            (NEW, Some((_, path, _, _, _))) if Path::new(&path).file_stem().is_some_and(|s| s.eq_ignore_ascii_case("explorer")) && crate::explorer::OWN.load(Ordering::Relaxed) => run(Do::Explorer, main),
            (NEW, Some((_, path, _, _, _))) => {
                with(|d| {
                    if let Some(ai) = d.app_at(i) {
                        d.apps[ai].launched = Some(Instant::now());
                        d.kick();
                    }
                });
                launch(&path);
            }
            (PIN, Some((_, path, _, _, _))) => pin_path(&path),
            (CLOSE, Some((_, _, _, wins, _))) => {
                for w in wins {
                    let _ = PostMessageW(w, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
            (PIN_DL, _) => pin_path(downloads.as_deref().unwrap_or_default()),
            (PIN_DOCS, _) => pin_path(documents.as_deref().unwrap_or_default()),
            (SETTINGS, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(2), LPARAM(0));
            }
            (LAUNCHER, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(1), LPARAM(0));
            }
            (PLAY, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(4), LPARAM(0));
            }
            (NEXT, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(5), LPARAM(0));
            }
            (PREV, _) => {
                let _ = PostMessageW(main, WM_DOCK, WPARAM(6), LPARAM(0));
            }
            (LOCATE, Some((_, path, _, _, _))) => {
                let p = Path::new(&path);
                crate::explorer::open_folder(p.parent().unwrap_or(p), Some(p));
            }
            (GROUP_NEW, _) | (GROUP_DEL, _) => {
                let (mut cfg, _) = crate::config::load();
                let mut gs = groups(&cfg.dock_groups);
                if cmd == GROUP_NEW {
                    let n = (1..).find(|n| !gs.iter().any(|g| g.0 == format!("Grupo {n}"))).unwrap_or(1);
                    // caminho com separador do grupo (, ; | ou quebra de linha) não cabe no formato: fica de fora
                    let membros = open_apps.iter().filter(|p| !p.contains([',', ';', '|', '\n'])).cloned().collect();
                    gs.push((format!("Grupo {n}"), membros));
                } else if let Some((.., name)) = &extra {
                    gs.retain(|g| g.0 != *name);
                }
                cfg.dock_groups = gs.iter().map(|(n, l)| format!("{n} = {}", l.join(", "))).collect::<Vec<_>>().join("; ");
                if crate::settings::save(&cfg, &["dock_groups"]).is_ok() {
                    with(|d| {
                        d.cfg.dock_groups = cfg.dock_groups.clone();
                        d.refresh();
                        d.place();
                        d.paint();
                    });
                    let _ = PostMessageW(main, WM_DOCK, WPARAM(3), LPARAM(0));
                }
            }
            (MIN_OTHERS, Some((_, _, _, wins, _))) => minimize_others(&wins),
            (KILL, Some((nome, _, _, wins, _))) => {
                if confirma_forcar(hwnd, &nome) {
                    force_close(&wins);
                }
            }
            (SPACE, _) => {
                with(|d| {
                    if let Some(ai) = d.app_at(i) {
                        d.apps.insert(ai + 1, App::new(format!("spacer:new{}", d.apps.len()), "-".into(), String::new(), true));
                        d.save_pins();
                        d.reorder = true;
                        d.refresh();
                        d.place();
                        d.kick();
                    }
                });
            }
            (k, _) if (RECENT..RECENT + recent.len()).contains(&k) => {
                crate::launcher_sys::open(&recent[k - RECENT].display().to_string());
            }
            (k, _) if (QUICK..QUICK + quick.len()).contains(&k) => {
                let (_, prog, args) = &quick[k - QUICK];
                if prog == "explorer.exe" {
                    crate::explorer::open_folder(Path::new(args.trim_matches('"')), None);
                } else {
                    launch_args(prog, args);
                }
            }
            _ => {}
        }
    }
}
