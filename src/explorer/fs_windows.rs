//! Parte do Windows de `fs.rs`: listar pastas, pastas conhecidas, OneDrive, discos e aparelhos.

use super::fs::{Cloud, Entry};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use windows::core::{Interface, GUID, HSTRING, PWSTR};
use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::Storage::FileSystem::{FileTimeToLocalFileTime, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Time::FileTimeToSystemTime;
use windows::Win32::System::SystemServices::{SFGAO_FILESYSTEM, SFGAO_FOLDER};
use windows::Win32::UI::Shell::PropertiesSystem::PROPERTYKEY;
use windows::Win32::UI::Shell::*;

pub const ATTR_HIDDEN: u32 = 0x2;
pub const ATTR_SYSTEM: u32 = 0x4;
const ATTR_DIRECTORY: u32 = 0x10;
const ATTR_OFFLINE: u32 = 0x1000;
const ATTR_PINNED: u32 = 0x80000;
const ATTR_UNPINNED: u32 = 0x100000;
const ATTR_RECALL_OPEN: u32 = 0x40000;
const ATTR_RECALL_ACCESS: u32 = 0x400000;

/// Existe mesmo (no Linux, inclusive um link quebrado).
pub fn existe(p: &Path) -> bool {
    p.exists()
}

/// É uma pasta que existe? A da rede conta como existente: perguntar a um servidor
/// desligado trava por vários segundos (ao abrir, a lista diz se não deu).
pub fn pasta_ou_rede(p: &Path) -> bool {
    de_rede(p) || p.is_dir()
}

/// Fica num servidor? Responde sem ir à rede.
pub fn de_rede(p: &Path) -> bool {
    use std::path::{Component, Prefix};
    match p.components().next() {
        Some(Component::Prefix(x)) => match x.kind() {
            Prefix::UNC(..) | Prefix::VerbatimUNC(..) => true,
            Prefix::Disk(l) => unsafe { GetDriveTypeW(&HSTRING::from(format!("{}:\\", l as char))) == 4 },
            _ => false,
        },
        _ => false,
    }
}

/// Para comparar caminhos: aqui maiúscula e minúscula são a mesma coisa.
pub fn chave(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

/// O erro do sistema em português.
pub fn motivo(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        PermissionDenied => "sem permissão".into(),
        NotFound => "a pasta não existe mais".into(),
        AlreadyExists => "já existe um item com esse nome".into(),
        StorageFull => "não há espaço no disco".into(),
        _ => e.to_string(),
    }
}

/// Renomeia sem nunca passar por cima do que já existe (o `std::fs::rename` substitui calado).
pub fn renomear(de: &Path, para: &Path) -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVE_FILE_FLAGS};
    // sem MOVEFILE_REPLACE_EXISTING: destino ocupado é erro
    unsafe { MoveFileExW(&HSTRING::from(longo(de).as_os_str()), &HSTRING::from(longo(para).as_os_str()), MOVE_FILE_FLAGS(0)) }.map_err(|e| std::io::Error::from_raw_os_error(e.code().0 & 0xffff))
}

/// Caminho perto de 260 letras só funciona na API com `\\?\` na frente.
fn longo(p: &Path) -> PathBuf {
    let t = p.to_string_lossy();
    if t.len() < 240 || !p.is_absolute() || t.starts_with(r"\\?\") {
        return p.to_path_buf();
    }
    let t = t.replace('/', "\\");
    PathBuf::from(match t.strip_prefix(r"\\") {
        Some(rede) => format!(r"\\?\UNC\{rede}"),
        None => format!(r"\\?\{t}"),
    })
}

/// Esta thread abaixo do normal: usa o que estiver livre sem engasgar a ilha nem o jogo.
pub fn prioridade_baixa() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// Pasta do usuário.
pub fn casa() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

pub fn downloads() -> Option<PathBuf> {
    known_folder(&FOLDERID_Downloads)
}

fn reg_string(subkey: &str, value: &str) -> Option<String> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 520];
    let mut len = (buf.len() * 2) as u32;
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(subkey), &HSTRING::from(value), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len)).ok().ok()?;
    }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
    let s = String::from_utf16_lossy(&buf[..n]);
    (!s.is_empty()).then_some(s)
}

/// Bibliotecas do SharePoint/Teams sincronizadas pelo OneDrive (ficam fora da pasta
/// do OneDrive, ex.: `%USERPROFILE%\empresa\Site - Documentos`).
pub fn synced_libraries() -> Vec<PathBuf> {
    use windows::Win32::System::Registry::{RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_READ};
    let base = "Software\\SyncEngines\\Providers\\OneDrive";
    let mut out: Vec<PathBuf> = Vec::new();
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(base), 0, KEY_READ, &mut key).is_err() {
            return out;
        }
        for i in 0..256u32 {
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            if RegEnumKeyExW(key, i, windows::core::PWSTR(name.as_mut_ptr()), &mut len, None, windows::core::PWSTR::null(), None, None).is_err() {
                break;
            }
            let sub = String::from_utf16_lossy(&name[..len as usize]);
            if let Some(m) = reg_string(&format!("{base}\\{sub}"), "MountPoint") {
                let p = PathBuf::from(m);
                if p.is_dir() && !out.contains(&p) {
                    out.push(p);
                }
            }
        }
        let _ = RegCloseKey(key);
    }
    out
}

/// Contas do OneDrive (pessoal e corporativas), lidas de onde o próprio OneDrive grava.
pub fn onedrive_roots() -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut add = |label: String, p: PathBuf| {
        if p.is_dir() && !out.iter().any(|(_, q)| q == &p) {
            out.push((label, p));
        }
    };
    let base = "Software\\Microsoft\\OneDrive\\Accounts\\";
    if let Some(f) = reg_string(&format!("{base}Personal"), "UserFolder") {
        add("OneDrive - Pessoal".into(), PathBuf::from(f));
    }
    for i in 1..=9 {
        let key = format!("{base}Business{i}");
        if let Some(f) = reg_string(&key, "UserFolder") {
            let name = reg_string(&key, "DisplayName").unwrap_or_else(|| "Trabalho".into());
            add(format!("OneDrive - {name}"), PathBuf::from(f));
        }
    }
    // reserva: variáveis de ambiente
    for var in ["OneDriveConsumer", "OneDriveCommercial", "OneDrive"] {
        if let Some(p) = std::env::var_os(var).map(PathBuf::from) {
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "OneDrive".into());
            add(if name.starts_with("OneDrive") { name } else { format!("OneDrive - {name}") }, p);
        }
    }
    out
}

/// Caminho dentro desta pasta, sem distinguir maiúsculas (a barra de endereço
/// mantém a caixa digitada) e com fronteira de pasta ("OneDrive" não casa "OneDriveX").
fn dentro_de(path: &Path, raiz: &Path) -> bool {
    let p = path.to_string_lossy().replace('/', "\\").to_lowercase();
    let r = raiz.to_string_lossy().replace('/', "\\").to_lowercase();
    let r = r.trim_end_matches('\\');
    p == r || p.starts_with(&format!("{r}\\"))
}

pub fn cloud_state(path: &Path, attrs: u32, roots: &[PathBuf]) -> Cloud {
    if !roots.iter().any(|r| dentro_de(path, r)) {
        return Cloud::None;
    }
    if attrs & ATTR_PINNED != 0 {
        Cloud::Pinned
    } else if attrs & (ATTR_RECALL_ACCESS | ATTR_RECALL_OPEN | ATTR_OFFLINE) != 0 || attrs & ATTR_UNPINNED != 0 {
        Cloud::Online
    } else {
        Cloud::Local
    }
}

pub fn list(dir: &Path, onedrive: &[PathBuf]) -> Result<Vec<Entry>, String> {
    if is_shell(dir) {
        return list_shell(dir);
    }
    let rd = std::fs::read_dir(dir).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => "Sem permissão para abrir esta pasta".to_string(),
        std::io::ErrorKind::NotFound => "Pasta não encontrada".to_string(),
        _ => e.to_string(),
    })?;
    // fora do OneDrive (quase sempre) nem compara caminho por caminho
    let onedrive = if onedrive.iter().any(|r| dentro_de(dir, r) || dentro_de(r, dir)) { onedrive } else { &[] };
    let mut out = Vec::new();
    for de in rd.flatten() {
        // metadata() do DirEntry no Windows vem da própria listagem: não abre o
        // arquivo, então não baixa nada do OneDrive
        let Ok(md) = de.metadata() else { continue };
        let name = de.file_name().to_string_lossy().to_string();
        let attrs = md.file_attributes();
        let is_dir = attrs & ATTR_DIRECTORY != 0;
        let path = de.path();
        let ext = if is_dir { String::new() } else { path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
        let cloud = cloud_state(&path, attrs, onedrive);
        out.push(Entry { name, path, is_dir, size: md.file_size(), modified: md.last_write_time(), attrs, ext, cloud });
    }
    Ok(out)
}

pub fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let p: PWSTR = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.map(PathBuf::from)
    }
}

/// (rótulo, caminho, ícone) do "Acesso rápido".
pub fn quick_access() -> Vec<(String, PathBuf, char)> {
    let list: [(&str, windows::core::GUID, char); 6] = [
        ("Área de Trabalho", FOLDERID_Desktop, '\u{E7F4}'),
        ("Downloads", FOLDERID_Downloads, '\u{E896}'),
        ("Documentos", FOLDERID_Documents, '\u{E8A5}'),
        ("Imagens", FOLDERID_Pictures, '\u{EB9F}'),
        ("Músicas", FOLDERID_Music, '\u{EC4F}'),
        ("Vídeos", FOLDERID_Videos, '\u{E714}'),
    ];
    list.iter().filter_map(|(n, id, g)| known_folder(id).filter(|p| p.is_dir()).map(|p| (n.to_string(), p, *g))).collect()
}

/// Pastas do "Acesso rápido" do próprio Windows (fixadas e frequentes), na ordem
/// que o Explorer mostra. Fixar/desafixar pelo menu do Windows aparece aqui.
pub fn windows_quick_access() -> Vec<PathBuf> {
    use windows::Win32::UI::Shell::{BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH};
    let mut out = Vec::new();
    unsafe {
        let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(windows::core::w!("shell:::{679f85cb-0220-4080-b29b-5540cc05aab6}"), None) else { return out };
        let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut arr = [None];
            let mut n = 0u32;
            if items.Next(&mut arr, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(item) = arr[0].take() else { break };
            if let Ok(p) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                let s = p.to_string().unwrap_or_default();
                CoTaskMemFree(Some(p.0 as *const _));
                let path = PathBuf::from(s);
                if path.is_dir() && !out.contains(&path) {
                    out.push(path);
                }
            }
            if out.len() >= 24 {
                break;
            }
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct Drive {
    pub root: PathBuf,
    pub label: String,
    pub free: u64,
    pub total: u64,
}

pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{letter}:\\");
        let h = HSTRING::from(root.as_str());
        let kind = unsafe { GetDriveTypeW(&h) };
        // 2 removível, 3 fixo, 4 rede, 5 CD, 6 RAM
        if !matches!(kind, 2..=6) {
            continue;
        }
        // rede: consultar rótulo e espaço pode travar a UI se o servidor caiu; fica sem eles
        let (mut vol, mut free, mut total) = (String::new(), 0u64, 0u64);
        if kind != 4 {
            let mut name = [0u16; 128];
            let ok = unsafe { GetVolumeInformationW(&h, Some(&mut name), None, None, None, None).is_ok() };
            if ok {
                vol = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(0)]);
            }
            unsafe {
                let _ = GetDiskFreeSpaceExW(&h, Some(&mut free), Some(&mut total), None);
            }
        }
        let default = match kind {
            2 => "Unidade removível",
            4 => "Unidade de rede",
            5 => "Unidade de CD",
            _ => "Disco Local",
        };
        let label = format!("{} ({letter}:)", if vol.is_empty() { default } else { vol.as_str() });
        out.push(Drive { root: PathBuf::from(root), label, free, total });
    }
    out.extend(portateis());
    out
}

const MEU_COMPUTADOR: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const PKEY_NOME: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x41cf5ae0_f75a_4806_bd87_59c7d9248eb9), pid: 100 };
const PKEY_TAMANHO: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac), pid: 12 };
const PKEY_MODIFICADO: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb725f130_47ef_101a_a5f1_02608c9eebac), pid: 14 };

/// Caminho do shell (`::{CLSID}\...`), não do sistema de arquivos: celular e
/// câmera em modo MTP/WPD. Só esses passam pelo shell; o resto é `std::fs`.
pub fn is_shell(p: &Path) -> bool {
    p.as_os_str().to_string_lossy().starts_with("::{")
}

/// Aparelho portátil: item de "Este Computador" fora do sistema de arquivos,
/// com o caminho de interface do Windows (`\\?\usb#...`).
pub fn portatil(parse: &str) -> bool {
    parse.starts_with("::{") && parse.contains("\\\\?\\")
}

/// Itens dentro do aparelho guardam o PIDL em hex: o caminho de análise do WPD
/// ("...\\SID-{10001,...}") nem sempre volta a ser aberto pelo Windows.
const PREFIXO_PIDL: &str = "::{PIDL}";

fn hex_para_bytes(h: &str) -> Option<Vec<u8>> {
    (h.len() % 2 == 0).then_some(())?;
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(h.get(i..i + 2)?, 16).ok()).collect()
}

/// Cadeia de itens (cb, dados) que termina em cb == 0 exatamente no fim do buffer.
fn pidl_valido(b: &[u8]) -> bool {
    let mut off = 0;
    loop {
        if off + 2 > b.len() {
            return false;
        }
        let cb = u16::from_le_bytes([b[off], b[off + 1]]) as usize;
        if cb == 0 {
            return off + 2 == b.len();
        }
        if cb < 2 || off + cb > b.len() {
            return false;
        }
        off += cb;
    }
}

/// PIDL absoluto de um caminho do shell (o chamador libera com CoTaskMemFree).
pub fn pidl_de(p: &Path) -> Option<*mut Common::ITEMIDLIST> {
    let s = p.as_os_str().to_string_lossy();
    unsafe {
        if let Some(h) = s.strip_prefix(PREFIXO_PIDL) {
            let b = hex_para_bytes(h)?;
            // o shell percorre cada item pelo cb: sem essa cadeia válida leria além do buffer
            if !pidl_valido(&b) {
                return None;
            }
            let m = windows::Win32::System::Com::CoTaskMemAlloc(b.len()) as *mut u8;
            if m.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(b.as_ptr(), m, b.len());
            return Some(m as *mut _);
        }
        let mut pidl = std::ptr::null_mut();
        SHParseDisplayName(&HSTRING::from(p.as_os_str()), None, &mut pidl, 0, None).ok()?;
        Some(pidl)
    }
}

/// Item do shell de um caminho (de análise ou `::{PIDL}hex`).
pub fn item_shell(p: &Path) -> Option<IShellItem> {
    let pidl = pidl_de(p)?;
    unsafe {
        let it = SHCreateItemFromIDList::<IShellItem>(pidl).ok();
        CoTaskMemFree(Some(pidl as _));
        it
    }
}

/// Caminho que guarda o PIDL do item (sempre reabre o mesmo item).
fn caminho_pidl(it: &IShellItem) -> Option<String> {
    unsafe {
        let pidl = SHGetIDListFromObject(it).ok()?;
        let n = ILGetSize(Some(pidl)) as usize;
        let b = std::slice::from_raw_parts(pidl as *const u8, n);
        let s = PREFIXO_PIDL.to_string() + &b.iter().map(|x| format!("{x:02X}")).collect::<String>();
        CoTaskMemFree(Some(pidl as _));
        Some(s)
    }
}

/// Texto de um item do shell (nome, caminho de análise). Libera a memória do shell.
fn texto_do_item(it: &IShellItem, what: SIGDN) -> Option<String> {
    unsafe {
        let p = it.GetDisplayName(what).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

/// Nome de um caminho do shell como o Windows mostra ("Sony ZV-E10").
pub fn shell_name(p: &Path) -> String {
    item_shell(p).and_then(|it| texto_do_item(&it, SIGDN_NORMALDISPLAY)).unwrap_or_else(|| p.to_string_lossy().to_string())
}

/// Pasta de cima de um caminho do shell. `None` quando a pasta de cima é
/// "Este Computador" (ou não dá para saber).
pub fn shell_parent(p: &Path) -> Option<PathBuf> {
    let pai = unsafe { item_shell(p)?.GetParent().ok()? };
    let s = texto_do_item(&pai, SIGDN_DESKTOPABSOLUTEPARSING)?;
    if s.eq_ignore_ascii_case(MEU_COMPUTADOR) {
        return None;
    }
    // a raiz do aparelho fica pelo caminho de análise (é assim que está na lateral)
    Some(PathBuf::from(if portatil(&s) { s } else { caminho_pidl(&pai)? }))
}

/// Celulares e câmeras ligados: itens de "Este Computador" que não são do
/// sistema de arquivos. Sem letra, sem espaço livre (`total` = 0).
pub fn portateis() -> Vec<Drive> {
    let mut out = Vec::new();
    unsafe {
        let Some(pc) = item_shell(Path::new(MEU_COMPUTADOR)) else { return out };
        let Ok(en) = pc.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
        loop {
            let mut got = [None];
            let mut n = 0u32;
            if en.Next(&mut got, Some(&mut n)).is_err() || n == 0 {
                break;
            }
            let Some(it) = got[0].take() else { break };
            if it.GetAttributes(SFGAO_FILESYSTEM).map(|a| a.0 & SFGAO_FILESYSTEM.0 != 0).unwrap_or(true) {
                continue;
            }
            let (Some(root), Some(label)) = (texto_do_item(&it, SIGDN_DESKTOPABSOLUTEPARSING), texto_do_item(&it, SIGDN_NORMALDISPLAY)) else { continue };
            if portatil(&root) {
                out.push(Drive { root: PathBuf::from(root), label, free: 0, total: 0 });
            }
        }
    }
    out
}

/// Lista uma pasta do shell (celular/câmera). Nome, tamanho e data vêm das
/// propriedades do próprio shell; não abre nenhum arquivo.
pub fn list_shell(dir: &Path) -> Result<Vec<Entry>, String> {
    let falha = || "Não foi possível abrir este dispositivo".to_string();
    let pasta = item_shell(dir).ok_or_else(falha)?;
    let en: IEnumShellItems = unsafe { pasta.BindToHandler(None, &BHID_EnumItems) }.map_err(|_| falha())?;
    let mut out = Vec::new();
    loop {
        let mut got = [None];
        let mut n = 0u32;
        if unsafe { en.Next(&mut got, Some(&mut n)) }.is_err() || n == 0 {
            break;
        }
        let Some(it) = got[0].take() else { break };
        let is_dir = unsafe { it.GetAttributes(SFGAO_FOLDER) }.is_ok_and(|a| a.0 & SFGAO_FOLDER.0 != 0);
        let Some(path) = caminho_pidl(&it) else { continue };
        let i2 = it.cast::<IShellItem2>().ok();
        let name = i2.as_ref().and_then(|i| unsafe { i.GetString(&PKEY_NOME) }.ok()).and_then(|p| unsafe {
            let s = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            s
        });
        let name = name.filter(|s| !s.is_empty()).or_else(|| texto_do_item(&it, SIGDN_NORMALDISPLAY)).unwrap_or_default();
        let ext = if is_dir { String::new() } else { Path::new(&name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default() };
        let size = if is_dir { 0 } else { i2.as_ref().and_then(|i| unsafe { i.GetUInt64(&PKEY_TAMANHO) }.ok()).unwrap_or(0) };
        let modified = i2.as_ref().and_then(|i| unsafe { i.GetFileTime(&PKEY_MODIFICADO) }.ok()).map(|f| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64).unwrap_or(0);
        let attrs = if is_dir { ATTR_DIRECTORY } else { 0 };
        out.push(Entry { name, path: PathBuf::from(path), is_dir, size, modified, attrs, ext, cloud: Cloud::None });
    }
    Ok(out)
}

/// FILETIME (UTC) → (ano, mês, dia) no fuso local.
pub fn local_ymd(ft: u64) -> Option<(i32, u32, u32)> {
    if ft == 0 {
        return None;
    }
    unsafe {
        let utc = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let mut local = FILETIME::default();
        let mut st = SYSTEMTIME::default();
        if FileTimeToLocalFileTime(&utc, &mut local).is_err() || FileTimeToSystemTime(&local, &mut st).is_err() {
            return None;
        }
        Some((st.wYear as i32, st.wMonth as u32, st.wDay as u32))
    }
}

/// FILETIME (UTC) → "02/12/2026 14:37" no fuso local.
pub fn date_text(ft: u64) -> String {
    if ft == 0 {
        return String::new();
    }
    unsafe {
        let utc = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
        let mut local = FILETIME::default();
        let mut st = SYSTEMTIME::default();
        if FileTimeToLocalFileTime(&utc, &mut local).is_err() || FileTimeToSystemTime(&local, &mut st).is_err() {
            return String::new();
        }
        format!("{:02}/{:02}/{} {:02}:{:02}", st.wDay, st.wMonth, st.wYear, st.wHour, st.wMinute)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caminho_do_shell() {
        assert!(is_shell(Path::new("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\\?\\usb#vid_04e8&pid_6860#abc")));
        assert!(!is_shell(Path::new("C:\\Users\\Kraus")));
        assert!(!is_shell(Path::new("D:\\")));
        // celular: caminho de interface do Windows
        assert!(portatil("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}\\\\?\\usb#vid_04e8&pid_6860#abc"));
        // sem a interface (ex.: outra extensão do shell) ou disco com letra: não é aparelho
        assert!(!portatil("::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"));
        assert!(!portatil("C:\\"));
        assert!(!portatil("\\\\?\\usb#vid_04e8"));
    }

    /// Lista uma pasta de verdade pelo caminho do shell (sem aparelho): nome com
    /// extensão, tamanho, pasta e data.
    #[test]
    fn lista_pelo_shell() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
        }
        let dir = std::env::temp_dir().join(format!("ilhota-shell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("foto.jpg"), "12345").unwrap();
        let itens = list_shell(&dir).unwrap();
        let foto = itens.iter().find(|e| e.name == "foto.jpg").expect("arquivo com extensão");
        assert!(!foto.is_dir);
        assert_eq!(foto.size, 5);
        assert_eq!(foto.ext, "jpg");
        assert!(foto.modified > 0);
        let sub = itens.iter().find(|e| e.name == "sub").expect("subpasta");
        assert!(sub.is_dir);
        // o caminho guardado (PIDL) reabre a subpasta, lista o que tem dentro e volta para cima
        assert!(is_shell(&sub.path) && sub.path.to_string_lossy().starts_with(PREFIXO_PIDL));
        std::fs::write(dir.join("sub").join("dentro.txt"), "x").unwrap();
        assert!(list_shell(&sub.path).unwrap().iter().any(|e| e.name == "dentro.txt"));
        assert_eq!(shell_name(&sub.path), "sub");
        assert!(shell_parent(&sub.path).is_some());
        assert!(pidl_de(Path::new("::{PIDL}0A00")).is_none(), "sem o fim 0000 é recusado");
        assert!(pidl_de(Path::new("::{PIDL}zz")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pidl_com_cadeia_valida() {
        assert!(pidl_valido(&[2, 0, 0, 0]));
        assert!(!pidl_valido(&[2, 0])); // sem o terminador
        assert!(!pidl_valido(&[4, 0, 0, 0])); // cb passa do fim
        assert!(!pidl_valido(&[0, 0, 9])); // terminador não está no fim
        assert!(!pidl_valido(&[1, 0, 0, 0])); // cb menor que 2
    }

    #[test]
    fn cloud() {
        let roots = vec![PathBuf::from(r"C:\Users\x\OneDrive")];
        assert_eq!(cloud_state(Path::new(r"C:\Users\x\OneDrive\a.pdf"), ATTR_RECALL_ACCESS, &roots), Cloud::Online);
        assert_eq!(cloud_state(Path::new(r"C:\Users\x\OneDrive\a.pdf"), ATTR_PINNED, &roots), Cloud::Pinned);
        assert_eq!(cloud_state(Path::new(r"C:\Users\x\OneDrive\a.pdf"), 0x20, &roots), Cloud::Local);
        assert_eq!(cloud_state(Path::new(r"D:\a.pdf"), ATTR_RECALL_ACCESS, &roots), Cloud::None);
        // caixa digitada na barra de endereço não muda o resultado; "OneDriveX" não é o OneDrive
        assert_eq!(cloud_state(Path::new(r"c:\users\x\onedrive\a.pdf"), ATTR_RECALL_ACCESS, &roots), Cloud::Online);
        assert_eq!(cloud_state(Path::new(r"C:\Users\x\OneDriveX\a.pdf"), ATTR_RECALL_ACCESS, &roots), Cloud::None);
    }
}
