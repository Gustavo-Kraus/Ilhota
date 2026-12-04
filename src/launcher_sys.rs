//! Parte do lançador que depende do sistema: lista de programas, pastas a
//! indexar, abrir resultados e ícones. No Windows os programas vêm de
//! `shell:AppsFolder` (a mesma lista do menu Iniciar: atalhos e apps da Loja).
//! No Linux vai ler os `.desktop` (a interface é a mesma).

use crate::launcher::{Entry, Index};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Índice montado numa thread; `None` enquanto monta.
#[derive(Clone, Default)]
pub struct Indexer {
    pub index: Arc<Mutex<Option<(Index, Instant)>>>,
    busy: Arc<Mutex<bool>>,
}

impl Indexer {
    /// Monta (ou remonta, se tem mais de 10 min) numa thread; `done` roda no fim.
    pub fn refresh(&self, done: impl FnOnce() + Send + 'static) {
        let fresh = self.index.lock().unwrap().as_ref().is_some_and(|(_, t)| t.elapsed().as_secs() < 600);
        if fresh {
            return;
        }
        {
            let mut b = self.busy.lock().unwrap();
            if *b {
                return;
            }
            *b = true;
        }
        let me = self.clone();
        let _ = std::thread::Builder::new().name("indice".into()).spawn(move || {
            let t0 = Instant::now();
            let idx = Index { apps: apps(), files: all_files() };
            crate::log(&format!("lançador: {} programas, {} arquivos em {} ms", idx.apps.len(), idx.files.len(), t0.elapsed().as_millis()));
            *me.index.lock().unwrap() = Some((idx, Instant::now()));
            *me.busy.lock().unwrap() = false;
            done();
        });
    }
}

#[cfg(windows)]
pub fn apps() -> Vec<Entry> {
    use windows::core::{w, PWSTR};
    use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::*;
    let mut out = Vec::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(w!("shell:AppsFolder"), None) else { return out };
        let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        let take = |p: windows::core::Result<PWSTR>| -> Option<String> {
            let p = p.ok()?;
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as _));
            s
        };
        loop {
            let mut items: [Option<IShellItem>; 1] = [None];
            let mut got = 0u32;
            if en.Next(&mut items, Some(&mut got)).is_err() || got == 0 {
                break;
            }
            let Some(it) = items[0].take() else { break };
            let Some(name) = take(it.GetDisplayName(SIGDN_NORMALDISPLAY)) else { continue };
            let Some(id) = take(it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)) else { continue };
            let low = name.to_lowercase();
            // desinstaladores, ajuda e "leia-me" não são o que se procura
            if ["uninstall", "desinstalar", "readme", "leia-me", "help", "ajuda", "release notes"].iter().any(|k| low.contains(k)) {
                continue;
            }
            out.push(Entry::new(name, format!("shell:AppsFolder\\{id}"), false));
        }
    }
    out
}

#[cfg(not(windows))]
pub fn apps() -> Vec<Entry> {
    Vec::new() // Linux: ler /usr/share/applications e ~/.local/share/applications
}

/// Pastas pessoais onde procurar arquivos.
/// Pastas da máquina + nuvem (OneDrive inteiro e bibliotecas do SharePoint), cada
/// lado com seu próprio limite, para a nuvem não ficar de fora por falta de vaga.
pub fn all_files() -> Vec<Entry> {
    let mut files = crate::launcher::walk(&file_roots(), 5, 30_000);
    let mut seen: std::collections::HashSet<String> = files.iter().map(|e| e.target.clone()).collect();
    for e in crate::launcher::walk(&cloud_roots(), 7, 40_000) {
        if seen.insert(e.target.clone()) {
            files.push(e);
        }
    }
    files
}

/// OneDrive (pessoal e do trabalho) e bibliotecas sincronizadas do SharePoint/Teams.
#[cfg(windows)]
pub fn cloud_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = crate::explorer::fs::onedrive_roots().into_iter().map(|(_, p)| p).collect();
    // pastas "OneDrive - Empresa" que o registro não lista mais (conta antiga, etc.)
    let home = PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default());
    if let Ok(rd) = std::fs::read_dir(&home) {
        for e in rd.flatten() {
            let p = e.path();
            if e.file_name().to_string_lossy().starts_with("OneDrive") && p.is_dir() && !roots.contains(&p) {
                roots.push(p);
            }
        }
    }
    for p in crate::explorer::fs::synced_libraries() {
        if !roots.iter().any(|r| p.starts_with(r)) {
            roots.push(p);
        }
    }
    roots
}

#[cfg(not(windows))]
pub fn cloud_roots() -> Vec<PathBuf> {
    Vec::new()
}

/// Atalho .lnk → caminho de verdade (o resto volta igual).
#[cfg(windows)]
pub fn resolve(target: &str) -> String {
    if !target.to_lowercase().ends_with(".lnk") {
        return target.to_string();
    }
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return target.to_string() };
        let Ok(file) = link.cast::<IPersistFile>() else { return target.to_string() };
        if file.Load(&HSTRING::from(target), STGM_READ).is_err() {
            return target.to_string();
        }
        let mut buf = [0u16; 1024];
        if link.GetPath(&mut buf, std::ptr::null_mut(), 0).is_err() {
            return target.to_string();
        }
        let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
        let p = String::from_utf16_lossy(&buf[..n]);
        if p.is_empty() { target.to_string() } else { p }
    }
}

#[cfg(not(windows))]
pub fn resolve(target: &str) -> String {
    target.to_string()
}

/// Arquivos abertos há pouco no Windows (a pasta Recentes), mais novo primeiro.
#[cfg(windows)]
pub fn recent_files(n: usize) -> Vec<crate::launcher::Item> {
    use crate::launcher::{Item, Kind};
    let Ok(appdata) = std::env::var("APPDATA") else { return Vec::new() };
    let dir = PathBuf::from(appdata).join("Microsoft\\Windows\\Recent");
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter()
        .filter_map(|(_, p)| {
            let title = p.file_stem()?.to_string_lossy().to_string();
            // sem extensão no nome: costuma ser pasta
            let kind = if title.contains('.') { Kind::File } else { Kind::Folder };
            Some(Item { kind, title, sub: "Recente".into(), target: p.display().to_string() })
        })
        .take(n)
        .collect()
}

#[cfg(not(windows))]
pub fn recent_files(_n: usize) -> Vec<crate::launcher::Item> {
    Vec::new()
}

pub fn file_roots() -> Vec<PathBuf> {
    let home = PathBuf::from(std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default());
    let mut roots: Vec<PathBuf> = ["Desktop", "Documents", "Downloads", "Pictures", "Videos", "Music", "Área de Trabalho", "Documentos", "Imagens", "Vídeos", "Músicas"].iter().map(|d| home.join(d)).filter(|p| p.is_dir()).collect();
    #[cfg(windows)]
    for (_, p) in crate::explorer::fs::onedrive_roots() {
        for d in ["Desktop", "Documents", "Área de Trabalho", "Documentos", "Imagens", "Pictures"] {
            let q = p.join(d);
            if q.is_dir() && !roots.contains(&q) {
                roots.push(q);
            }
        }
    }
    roots
}

/// Abre um programa, arquivo, pasta ou URL.
/// Abre numa thread própria: o ShellExecute pode demorar (navegador acordando)
/// e, na thread da janela, congelava a animação da ilha.
pub fn open(target: &str) {
    #[cfg(windows)]
    {
        let target = target.to_string();
        let _ = std::thread::Builder::new().name("abrir".into()).spawn(move || unsafe {
            use windows::core::{w, HSTRING};
            use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
            use windows::Win32::UI::Shell::ShellExecuteW;
            use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
            ShellExecuteW(None, w!("open"), &HSTRING::from(target), None, None, SW_SHOWNORMAL);
        });
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(target).spawn();
    }
}

/// Mostra o arquivo selecionado na pasta (Ctrl+Enter).
pub fn reveal(path: &str) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe").arg(format!("/select,{path}")).spawn();
    }
    #[cfg(not(windows))]
    if let Some(p) = std::path::Path::new(path).parent() {
        let _ = std::process::Command::new("xdg-open").arg(p).spawn();
    }
}

/// Ícone de um resultado (programa ou arquivo), já no tamanho pedido.
#[cfg(windows)]
pub fn icon(target: &str, size: i32) -> Option<windows::Win32::Graphics::Gdi::HBITMAP> {
    crate::explorer::shell::thumbnail(std::path::Path::new(target), size, false)
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn index() {
        let t = std::time::Instant::now();
        let a = super::apps();
        println!("{} programas em {} ms", a.len(), t.elapsed().as_millis());
        let idx = crate::launcher::Index { apps: a, files: super::all_files() };
        println!("{} arquivos em {} ms", idx.files.len(), t.elapsed().as_millis());
        println!("nuvem: {:?}", super::cloud_roots());
        for q in ["spot", "discord", "code", "ilhota", "gointernet", "pbix", "gointernet estoque", "ateky financeiro", "you", "2+2"] {
            let t = std::time::Instant::now();
            let r = crate::launcher::search(q, &idx, &[]);
            println!("{q:>12} ({} µs): {:?}", t.elapsed().as_micros(), r.iter().take(3).map(|i| &i.title).collect::<Vec<_>>());
        }
    }
}
