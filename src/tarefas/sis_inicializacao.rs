//! O que abre junto com o Windows: chaves Run, pasta Inicializar, tarefas de logon
//! e aplicativos empacotados. Ligar/desligar usa o mesmo estado do Gerenciador de
//! Tarefas (StartupApproved, `State` do pacote) e do Agendador de Tarefas.

use super::super::servicos::comum::{erro, mensagem, texto_de};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use windows::core::{w, Interface, BSTR, HSTRING, PCWSTR, PWSTR, VARIANT};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, VARIANT_BOOL};
use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM};
use windows::Win32::System::Registry::*;
use windows::Win32::System::TaskScheduler::*;
use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup, IShellLinkW, SHGetKnownFolderPath, SHLoadIndirectString, ShellLink, KF_FLAG_DEFAULT};

const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APROVADOS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\";
const PACOTES: &str = "Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\";

#[derive(Clone, Debug, PartialEq)]
pub enum Origem {
    Registro { todos: bool, bits32: bool, valor: String },
    Pasta { todos: bool, arquivo: PathBuf },
    Tarefa { caminho: String },
    Pacote { familia: String, id: String },
}

#[derive(Clone, Debug)]
pub struct Item {
    pub nome: String,
    /// Nome cru da entrada (ou caminho da tarefa), também pesquisável.
    pub entrada: String,
    pub editor: String,
    pub comando: String,
    /// Executável, para o ícone.
    pub exe: String,
    pub ligado: bool,
    /// Política do sistema ou estado ilegível: a chave fica desativada.
    pub travado: bool,
    pub ausente: bool,
    pub origem: Origem,
}

// ---------- puro ----------

/// Valor do StartupApproved: sem valor = ligado; primeiro byte ímpar = desligado.
pub fn aprovado(dados: Option<&[u8]>) -> bool {
    dados.and_then(|d| d.first()).is_none_or(|b| b & 1 == 0)
}

/// Os 12 bytes que o Gerenciador de Tarefas grava (estado + FILETIME de quando desligou).
pub fn valor_aprovado(ligar: bool, agora: u64) -> [u8; 12] {
    let mut v = [0u8; 12];
    v[0] = if ligar { 2 } else { 3 };
    if !ligar {
        v[4..].copy_from_slice(&agora.to_le_bytes());
    }
    v
}

/// Troca `%VAR%` pelo que `var` devolver; desconhecida fica como está.
pub fn expandir(s: &str, var: impl Fn(&str) -> Option<String>) -> String {
    let mut partes = s.split('%');
    let mut out = partes.next().unwrap_or_default().to_string();
    let mut resto: Vec<&str> = partes.collect();
    while !resto.is_empty() {
        let nome = resto.remove(0);
        match var(nome) {
            Some(v) if !resto.is_empty() => {
                out += &v;
                out += resto.remove(0);
            }
            _ => {
                out.push('%');
                out += nome;
            }
        }
    }
    out
}

/// O arquivo que uma linha de comando executa (já com as variáveis expandidas).
pub fn executavel(comando: &str) -> String {
    let c = comando.trim();
    if let Some(r) = c.strip_prefix('"') {
        return r.split('"').next().unwrap_or_default().to_string();
    }
    let baixo = c.to_ascii_lowercase();
    // sem aspas, o caminho pode ter espaços: vai até a primeira extensão de programa
    let fim = [".exe", ".bat", ".cmd", ".vbs", ".com"]
        .iter()
        .filter_map(|e| baixo.match_indices(e).map(|(i, _)| i + e.len()).find(|&f| baixo[f..].chars().next().is_none_or(|x| x == ' ' || x == ',')))
        .min();
    match fim {
        Some(f) => c[..f].to_string(),
        None => c.split(' ').next().unwrap_or_default().to_string(),
    }
}

/// Só acusa caminho completo de disco local que não existe (`rundll32.exe` solto não).
pub fn arquivo_ausente(exe: &str, existe: impl Fn(&str) -> bool) -> bool {
    let b = exe.as_bytes();
    let completo = b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
    completo && !existe(exe) && !existe(&format!("{exe}.exe"))
}

/// `Executable` da extensão que declara a tarefa de inicialização `id` no manifesto.
pub fn exe_do_manifesto(manifesto: &str, id: &str) -> Option<String> {
    let aqui = manifesto.find(&format!("TaskId=\"{id}\""))?;
    let antes = &manifesto[..aqui];
    let ini = antes.rfind("Executable=\"")? + "Executable=\"".len();
    Some(antes[ini..].split('"').next()?.to_string())
}

/// "ms-resource:AppName" solto → a referência completa que o `SHLoadIndirectString` entende.
pub fn referencia(valor: &str, completo: &str, pacote: &str) -> String {
    let Some(r) = valor.strip_prefix("ms-resource:") else { return valor.to_string() };
    let caminho = if r.starts_with("//") {
        r.to_string()
    } else if r.contains('/') {
        format!("//{pacote}/{}", r.trim_start_matches('/'))
    } else {
        format!("//{pacote}/Resources/{r}")
    };
    format!("@{{{completo}?ms-resource:{caminho}}}")
}

/// Scripts e hospedeiros: o nome que vale é o da entrada, não o do programa.
fn hospedeiro(exe: &str) -> bool {
    let n = exe.rsplit(['\\', '/']).next().unwrap_or_default().to_ascii_lowercase();
    ["cmd.exe", "cmd", "powershell.exe", "powershell", "pwsh.exe", "wscript.exe", "wscript", "cscript.exe", "rundll32.exe", "rundll32", "explorer.exe", "mshta.exe", "conhost.exe"].contains(&n.as_str()) || n.ends_with(".bat") || n.ends_with(".vbs")
}

// ---------- registro ----------

struct Chave(HKEY);

impl Drop for Chave {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn raiz(todos: bool) -> HKEY {
    if todos {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    }
}

fn abrir(r: HKEY, caminho: &str, acesso: REG_SAM_FLAGS) -> Result<Chave, String> {
    let mut k = HKEY::default();
    let e = unsafe { RegOpenKeyExW(r, &HSTRING::from(caminho), 0, acesso, &mut k) };
    if e == ERROR_SUCCESS {
        Ok(Chave(k))
    } else {
        Err(mensagem(e.0))
    }
}

fn ler(k: &Chave, nome: &str) -> Option<Vec<u8>> {
    let n = HSTRING::from(nome);
    let mut tam = 0u32;
    unsafe {
        if RegQueryValueExW(k.0, &n, None, None, None, Some(&mut tam)) != ERROR_SUCCESS {
            return None;
        }
        let mut buf = vec![0u8; tam as usize];
        (RegQueryValueExW(k.0, &n, None, None, Some(buf.as_mut_ptr()), Some(&mut tam)) == ERROR_SUCCESS).then(|| {
            buf.truncate(tam as usize);
            buf
        })
    }
}

fn utf16(b: &[u8]) -> String {
    let w: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&w)
}

fn ler_texto(k: &Chave, nome: &str) -> String {
    ler(k, nome).map(|b| utf16(&b)).unwrap_or_default()
}

/// Nomes dos valores (ou das subchaves).
fn nomes(k: &Chave, subchaves: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut buf = vec![0u16; 16_384];
    for i in 0.. {
        let mut n = buf.len() as u32;
        let e = unsafe {
            if subchaves {
                RegEnumKeyExW(k.0, i, PWSTR(buf.as_mut_ptr()), &mut n, None, PWSTR::null(), None, None)
            } else {
                RegEnumValueW(k.0, i, PWSTR(buf.as_mut_ptr()), &mut n, None, None, None, None)
            }
        };
        if e != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&buf[..n as usize]));
    }
    out
}

fn chave_aprovados(origem: &Origem) -> Option<(bool, &'static str, String)> {
    match origem {
        Origem::Registro { todos, bits32, valor } => Some((*todos, if *bits32 { "Run32" } else { "Run" }, valor.clone())),
        Origem::Pasta { todos, arquivo } => Some((*todos, "StartupFolder", arquivo.file_name()?.to_string_lossy().into_owned())),
        _ => None,
    }
}

fn esta_aprovado(origem: &Origem) -> bool {
    let Some((todos, sub, nome)) = chave_aprovados(origem) else { return true };
    let dados = abrir(raiz(todos), &format!("{APROVADOS}{sub}"), KEY_READ | KEY_WOW64_64KEY).ok().and_then(|k| ler(&k, &nome));
    aprovado(dados.as_deref())
}

// ---------- listagem ----------

/// Texto do recurso de versão ("CompanyName", "FileDescription").
fn versao(exe: &str, campo: &str) -> Option<String> {
    use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    unsafe {
        let p = HSTRING::from(exe);
        let n = GetFileVersionInfoSizeW(&p, None);
        if n == 0 {
            return None;
        }
        let mut buf = vec![0u8; n as usize];
        GetFileVersionInfoW(&p, 0, n, buf.as_mut_ptr() as *mut _).ok()?;
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        let mut linguas = Vec::new();
        if VerQueryValueW(buf.as_ptr() as *const _, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len).as_bool() && len >= 4 {
            let t = std::slice::from_raw_parts(ptr as *const u16, (len / 2) as usize);
            linguas.extend(t.chunks_exact(2).map(|p| format!("{:04x}{:04x}", p[0], p[1])));
        }
        linguas.push("040904b0".into());
        for l in linguas {
            let q = HSTRING::from(format!("\\StringFileInfo\\{l}\\{campo}"));
            if VerQueryValueW(buf.as_ptr() as *const _, &q, &mut ptr, &mut len).as_bool() && len > 1 {
                let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr as *const u16, len as usize));
                let s = s.trim_end_matches('\0').trim();
                if !s.is_empty() {
                    return Some(s.to_string());
                }
            }
        }
    }
    None
}

/// Item comum a partir do nome da entrada e da linha de comando.
fn item(entrada: &str, comando: String, origem: Origem) -> Item {
    let mut exe = executavel(&expandir(&comando, |v| std::env::var(v).ok()));
    if !exe.contains('\\') {
        // nome solto (SecurityHealthSystray.exe): procura no System32
        let sys = expandir("%SystemRoot%\\System32\\", |v| std::env::var(v).ok()) + &exe;
        if Path::new(&sys).is_file() {
            exe = sys;
        }
    }
    let ausente = arquivo_ausente(&exe, |p| Path::new(p).exists());
    let script = hospedeiro(&exe);
    let nome = versao(&exe, "FileDescription").filter(|_| !script).unwrap_or_else(|| entrada.to_string());
    let editor = versao(&exe, "CompanyName").unwrap_or_default();
    let ligado = esta_aprovado(&origem);
    Item { nome, entrada: entrada.to_string(), editor, comando, exe, ligado, travado: false, ausente, origem }
}

fn do_registro(out: &mut Vec<Item>) {
    for (todos, bits32) in [(false, false), (true, false), (true, true)] {
        let vista = if bits32 { KEY_WOW64_32KEY } else { KEY_WOW64_64KEY };
        let Ok(k) = abrir(raiz(todos), RUN, KEY_READ | vista) else { continue };
        for valor in nomes(&k, false) {
            let comando = ler_texto(&k, &valor);
            if !comando.is_empty() {
                out.push(item(&valor.clone(), comando, Origem::Registro { todos, bits32, valor }));
            }
        }
    }
}

fn pasta_inicializar(todos: bool) -> Option<PathBuf> {
    let id = if todos { &FOLDERID_CommonStartup } else { &FOLDERID_Startup };
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = texto_de(p);
        windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
        (!s.is_empty()).then(|| PathBuf::from(s))
    }
}

/// (destino, argumentos) de um atalho.
fn atalho(lnk: &Path) -> Option<(String, String)> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(lnk), STGM(0)).ok()?;
        let mut alvo = [0u16; 1024];
        link.GetPath(&mut alvo, std::ptr::null_mut(), 0).ok()?;
        let mut args = [0u16; 2048];
        let _ = link.GetArguments(&mut args);
        let s = |b: &[u16]| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
        Some((s(&alvo), s(&args))).filter(|a| !a.0.is_empty())
    }
}

fn das_pastas(out: &mut Vec<Item>) {
    for todos in [false, true] {
        let Some(pasta) = pasta_inicializar(todos) else { continue };
        for e in std::fs::read_dir(pasta).into_iter().flatten().flatten() {
            let arquivo = e.path();
            let nome = e.file_name().to_string_lossy().into_owned();
            if nome.eq_ignore_ascii_case("desktop.ini") || !arquivo.is_file() {
                continue;
            }
            let lnk = arquivo.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk"));
            let comando = match lnk.then(|| atalho(&arquivo)).flatten() {
                Some((alvo, args)) => format!("\"{alvo}\" {args}").trim_end().to_string(),
                None => format!("\"{}\"", arquivo.display()),
            };
            let curto = arquivo.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(nome);
            out.push(item(&curto, comando, Origem::Pasta { todos, arquivo }));
        }
    }
}

fn servico_de_tarefas() -> windows::core::Result<ITaskService> {
    unsafe {
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let v = VARIANT::default();
        s.Connect(&v, &v, &v, &v)?;
        Ok(s)
    }
}

/// A tarefa, se ela dispara no logon ou no boot.
fn da_tarefa(t: &IRegisteredTask) -> Option<Item> {
    unsafe {
        let def = t.Definition().ok()?;
        let gatilhos = def.Triggers().ok()?;
        let mut n = 0i32;
        gatilhos.Count(&mut n).ok()?;
        let no_arranque = (1..=n).any(|i| {
            let mut tipo = TASK_TRIGGER_TYPE2::default();
            gatilhos.get_Item(i).is_ok_and(|g| g.Type(&mut tipo).is_ok()) && (tipo == TASK_TRIGGER_LOGON || tipo == TASK_TRIGGER_BOOT)
        });
        if !no_arranque {
            return None;
        }
        let caminho = t.Path().ok()?.to_string();
        let nome = t.Name().ok()?.to_string();
        let mut comando = String::new();
        if let Ok(acao) = def.Actions().and_then(|a| a.get_Item(1)) {
            if let Ok(e) = acao.cast::<IExecAction>() {
                let (mut p, mut a) = (BSTR::new(), BSTR::new());
                let _ = e.Path(&mut p);
                let _ = e.Arguments(&mut a);
                let p = p.to_string();
                if !p.is_empty() {
                    comando = format!("\"{}\" {a}", p.trim_matches('"')).trim_end().to_string();
                }
            }
        }
        let origem = Origem::Tarefa { caminho: caminho.clone() };
        let mut it = if comando.is_empty() {
            // ação sem programa (COM): só o nome
            Item { nome: nome.clone(), entrada: String::new(), editor: String::new(), comando, exe: String::new(), ligado: true, travado: false, ausente: false, origem }
        } else {
            item(&nome, comando, origem)
        };
        it.entrada = caminho;
        let ligado = t.Enabled();
        it.travado = ligado.is_err();
        it.ligado = ligado.is_ok_and(|v| v.as_bool());
        if it.editor.is_empty() {
            let mut autor = BSTR::new();
            if def.RegistrationInfo().and_then(|r| r.Author(&mut autor)).is_ok() && !autor.to_string().starts_with('$') {
                it.editor = autor.to_string();
            }
        }
        Some(it)
    }
}

fn das_tarefas(pasta: &ITaskFolder, out: &mut Vec<Item>) {
    unsafe {
        if let Ok(tarefas) = pasta.GetTasks(TASK_ENUM_HIDDEN.0) {
            for i in 1..=tarefas.Count().unwrap_or(0) {
                if let Some(it) = tarefas.get_Item(&VARIANT::from(i)).ok().and_then(|t| da_tarefa(&t)) {
                    out.push(it);
                }
            }
        }
        if let Ok(subs) = pasta.GetFolders(0) {
            for i in 1..=subs.Count().unwrap_or(0) {
                let Ok(sub) = subs.get_Item(&VARIANT::from(i)) else { continue };
                // as do Windows ficam de fora
                if sub.Path().is_ok_and(|p| !p.to_string().eq_ignore_ascii_case("\\Microsoft")) {
                    das_tarefas(&sub, out);
                }
            }
        }
    }
}

/// "@{Pacote?ms-resource://…}" → o texto no idioma do usuário.
fn indireto(s: &str) -> String {
    if !s.starts_with('@') {
        return s.to_string();
    }
    let mut buf = [0u16; 512];
    if unsafe { SHLoadIndirectString(&HSTRING::from(s), &mut buf, None) }.is_err() {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)])
}

fn dos_pacotes(out: &mut Vec<Item>) {
    let Ok(dados) = abrir(HKEY_CURRENT_USER, &format!("{PACOTES}SystemAppData"), KEY_READ) else { return };
    let Ok(repo) = abrir(HKEY_CURRENT_USER, &format!("{PACOTES}Repository\\Packages"), KEY_READ) else { return };
    let instalados = nomes(&repo, true);
    for familia in nomes(&dados, true) {
        let Some((nome, hash)) = familia.rsplit_once('_') else { continue };
        // Nome_versão_arquitetura_recurso_hash
        let Some(completo) = instalados.iter().find(|c| c.split('_').next() == Some(nome) && c.rsplit('_').next() == Some(hash)) else { continue };
        let Ok(k) = abrir(dados.0, &familia, KEY_READ) else { continue };
        for id in nomes(&k, true) {
            let Ok(t) = abrir(k.0, &id, KEY_READ) else { continue };
            let Some(estado) = ler(&t, "State").and_then(|b| b.get(..4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))) else { continue };
            let Ok(info) = abrir(repo.0, completo, KEY_READ) else { continue };
            let raiz = ler_texto(&info, "PackageRootFolder");
            let manifesto = std::fs::read_to_string(format!("{raiz}\\AppxManifest.xml")).unwrap_or_default();
            // chave com `State` que o manifesto não declara não é tarefa de inicialização
            if !manifesto.is_empty() && !manifesto.contains(&format!("TaskId=\"{id}\"")) {
                continue;
            }
            let exe = exe_do_manifesto(&manifesto, &id).map(|e| format!("{raiz}\\{e}")).unwrap_or_default();
            let titulo = Some(indireto(&referencia(&ler_texto(&info, "DisplayName"), completo, nome))).filter(|s| !s.is_empty() && !s.starts_with("ms-resource")).unwrap_or_else(|| nome.rsplit('.').next().unwrap_or(nome).to_string());
            let editor = manifesto.split("<PublisherDisplayName>").nth(1).and_then(|s| s.split('<').next()).filter(|s| !s.starts_with("ms-resource")).map(str::to_string);
            out.push(Item {
                editor: editor.or_else(|| versao(&exe, "CompanyName")).unwrap_or_default(),
                comando: format!("\"{}\"", if exe.is_empty() { &raiz } else { &exe }),
                nome: titulo,
                entrada: format!("{familia}\\{id}"),
                exe,
                ligado: estado == 2 || estado == 4,
                // 3 e 4: definido por política
                travado: estado == 3 || estado == 4,
                ausente: false,
                origem: Origem::Pacote { familia: familia.clone(), id },
            });
        }
    }
}

/// (itens, ícones novos: (exe, HICON); quem recebe destrói).
pub type Lista = (Vec<Item>, Vec<(String, isize)>);

pub fn coletor() -> impl FnMut(bool) -> Lista {
    let mut com_icone: HashSet<String> = HashSet::new();
    move |_| {
        let itens = listar();
        let mut icones = Vec::new();
        for i in &itens {
            if !i.ausente && !i.exe.is_empty() && com_icone.insert(i.exe.clone()) {
                if let (Some(h), _) = crate::explorer::shell::icon_and_type(Path::new(&i.exe), false, true) {
                    icones.push((i.exe.clone(), h.0 as isize));
                }
            }
        }
        (itens, icones)
    }
}

fn listar() -> Vec<Item> {
    let mut out = Vec::new();
    do_registro(&mut out);
    das_pastas(&mut out);
    dos_pacotes(&mut out);
    if let Ok(raiz) = servico_de_tarefas().and_then(|s| unsafe { s.GetFolder(&BSTR::from("\\")) }) {
        das_tarefas(&raiz, &mut out);
    }
    out
}

// ---------- ações (só depois da confirmação) ----------

fn tarefa(caminho: &str) -> windows::core::Result<(ITaskFolder, IRegisteredTask)> {
    let s = servico_de_tarefas()?;
    unsafe {
        let raiz = s.GetFolder(&BSTR::from("\\"))?;
        let t = raiz.GetTask(&BSTR::from(caminho))?;
        Ok((raiz, t))
    }
}

fn gravar(todos: bool, caminho: &str, nome: &str, tipo: REG_VALUE_TYPE, dados: &[u8]) -> Result<(), String> {
    let mut k = HKEY::default();
    let e = unsafe { RegCreateKeyExW(raiz(todos), &HSTRING::from(caminho), 0, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE | KEY_WOW64_64KEY, None, &mut k, None) };
    if e != ERROR_SUCCESS {
        return Err(mensagem(e.0));
    }
    let k = Chave(k);
    let e = unsafe { RegSetValueExW(k.0, &HSTRING::from(nome), 0, tipo, Some(dados)) };
    if e == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(mensagem(e.0))
    }
}

fn apagar_valor(todos: bool, caminho: &str, nome: &str, vista: REG_SAM_FLAGS) -> Result<(), String> {
    let k = abrir(raiz(todos), caminho, KEY_SET_VALUE | vista)?;
    let e = unsafe { RegDeleteValueW(k.0, &HSTRING::from(nome)) };
    if e == ERROR_SUCCESS || e == ERROR_FILE_NOT_FOUND {
        Ok(())
    } else {
        Err(mensagem(e.0))
    }
}

pub fn alternar(origem: &Origem, ligar: bool) -> Option<String> {
    let r = match origem {
        Origem::Tarefa { caminho } => tarefa(caminho).and_then(|(_, t)| unsafe { t.SetEnabled(VARIANT_BOOL::from(ligar)) }).map_err(erro),
        Origem::Pacote { familia, id } => gravar(false, &format!("{PACOTES}SystemAppData\\{familia}\\{id}"), "State", REG_DWORD, &(if ligar { 2u32 } else { 1 }).to_le_bytes()),
        _ => match chave_aprovados(origem) {
            Some((todos, sub, nome)) => gravar(todos, &format!("{APROVADOS}{sub}"), &nome, REG_BINARY, &valor_aprovado(ligar, crate::platform::filetime_now() as u64)),
            None => Err("item sem nome".into()),
        },
    };
    r.err()
}

/// Remove só a entrada; o programa continua instalado. Arquivo vai para a Lixeira.
pub fn excluir(item: &Item) -> Option<String> {
    let r = match &item.origem {
        Origem::Registro { todos, bits32, valor } => {
            let vista = if *bits32 { KEY_WOW64_32KEY } else { KEY_WOW64_64KEY };
            // confere se ainda é a mesma entrada que foi mostrada
            match abrir(raiz(*todos), RUN, KEY_READ | vista).map(|k| ler_texto(&k, valor)) {
                Ok(c) if c == item.comando => apagar_valor(*todos, RUN, valor, vista),
                Ok(_) => Err("a entrada mudou; confira a lista".into()),
                Err(e) => Err(e),
            }
        }
        // sem elevação o shell abriria o UAC: aqui o erro é o mesmo das outras ações
        Origem::Pasta { todos: true, .. } if !unsafe { windows::Win32::UI::Shell::IsUserAnAdmin() }.as_bool() => Err(mensagem(5)),
        Origem::Pasta { arquivo, .. } => crate::explorer::shell::recycle(HWND::default(), std::slice::from_ref(arquivo)).map(|_| ()),
        Origem::Tarefa { caminho } => tarefa(caminho).and_then(|(raiz, _)| unsafe { raiz.DeleteTask(&BSTR::from(caminho.as_str()), 0) }).map_err(erro),
        Origem::Pacote { .. } => Err("aplicativos empacotados só podem ser desativados".into()),
    };
    // o estado guardado sai junto; se falhar, sobra só um valor órfão
    if r.is_ok() {
        if let Some((todos, sub, nome)) = chave_aprovados(&item.origem) {
            let _ = apagar_valor(todos, &format!("{APROVADOS}{sub}"), &nome, KEY_WOW64_64KEY);
        }
    }
    r.err()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estado_do_startup_approved() {
        assert!(aprovado(None) && aprovado(Some(&[])) && aprovado(Some(&[2, 0])) && aprovado(Some(&[6])));
        assert!(!aprovado(Some(&[3])) && !aprovado(Some(&[1])));
        assert_eq!(valor_aprovado(true, 99), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let d = valor_aprovado(false, 0x0102);
        assert_eq!((d[0], d[4], d[5]), (3, 2, 1));
        assert!(!aprovado(Some(&d)));
    }

    #[test]
    fn linha_de_comando() {
        let var = |v: &str| (v == "ProgramFiles").then(|| "C:\\Program Files".to_string());
        assert_eq!(expandir("%ProgramFiles%\\a.exe 100% %nada%", var), "C:\\Program Files\\a.exe 100% %nada%");
        assert_eq!(executavel("\"C:\\a b\\c.exe\" /silent"), "C:\\a b\\c.exe");
        assert_eq!(executavel("C:\\Program Files\\x y\\z.EXE -s"), "C:\\Program Files\\x y\\z.EXE");
        assert_eq!(executavel("C:\\a.exefiles\\b.exe"), "C:\\a.exefiles\\b.exe");
        assert_eq!(executavel("rundll32.exe shell32.dll,Foo"), "rundll32.exe");
        assert!(arquivo_ausente("C:\\nada\\x.exe", |_| false));
        assert!(!arquivo_ausente("rundll32.exe", |_| false));
        assert!(!arquivo_ausente("\\\\servidor\\x.exe", |_| false));
        assert!(!arquivo_ausente("C:\\a\\x", |p| p.ends_with("x.exe")));
    }

    #[test]
    fn referencia_de_recurso() {
        assert_eq!(referencia("ms-resource:AppName", "P_1_x64__h", "P"), "@{P_1_x64__h?ms-resource://P/Resources/AppName}");
        assert_eq!(referencia("ms-resource:Res/Nome", "F", "P"), "@{F?ms-resource://P/Res/Nome}");
        assert_eq!(referencia("Nome", "F", "P"), "Nome");
    }

    #[test]
    fn manifesto_de_pacote() {
        let m = r#"<Extension Category="windows.startupTask" Executable="bin\app.exe" EntryPoint="x"><StartupTask TaskId="Boot" Enabled="false"/></Extension>"#;
        assert_eq!(exe_do_manifesto(m, "Boot").as_deref(), Some("bin\\app.exe"));
        assert_eq!(exe_do_manifesto(m, "Outra"), None);
    }

    /// Só leitura: `cargo test --release inicializacao_ao_vivo -- --ignored --nocapture`.
    /// Confira os ligados/desligados com a aba "Aplicativos de inicialização" do Windows.
    #[test]
    #[ignore]
    fn inicializacao_ao_vivo() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED) };
        let t = std::time::Instant::now();
        let l = listar();
        println!("{} itens em {:?}", l.len(), t.elapsed());
        for i in &l {
            println!("{:<5} {:<40} {:?}", i.ligado, i.nome, i.origem);
        }
    }
}
