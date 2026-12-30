//! Programas instalados (.desktop), seus ícones no tema do usuário e como abri-los.

use super::terminal;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Programa {
    /// Nome do arquivo sem `.desktop` (o app_id das janelas costuma ser igual).
    pub id: String,
    pub arquivo: PathBuf,
    pub nome: String,
    /// GenericName ou Comment.
    pub descricao: String,
    pub palavras: String,
    pub exec: String,
    pub icone: String,
    pub terminal: bool,
    pub pasta: String,
    /// StartupWMClass, em minúsculas.
    pub classe: String,
    pub mimes: Vec<String>,
    /// Ações do menu ("Nova janela"): nome e comando.
    pub acoes: Vec<(String, String)>,
    /// NoDisplay ou de outro desktop: some das listas, mas vale para achar ícone.
    pub oculto: bool,
}

fn casa() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| "/".into())
}

/// Pastas de dados, a do usuário primeiro.
pub fn pastas_dados() -> Vec<PathBuf> {
    let mut v = vec![std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| casa().join(".local/share"))];
    v.extend(std::env::split_paths(&std::env::var_os("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into())));
    v.push(v[0].join("flatpak/exports/share"));
    v.push("/var/lib/flatpak/exports/share".into());
    v.push("/usr/share".into());
    let mut vistos = std::collections::HashSet::new();
    v.retain(|p| vistos.insert(p.clone()));
    v
}

/// Lista pronta e atual: relê só quando alguma pasta de programas mudou.
pub fn todos() -> Arc<Vec<Programa>> {
    type Cache = (Vec<Option<std::time::SystemTime>>, Arc<Vec<Programa>>);
    static CACHE: Mutex<Option<Cache>> = Mutex::new(None);
    let pastas: Vec<PathBuf> = pastas_dados().into_iter().map(|p| p.join("applications")).collect();
    let datas: Vec<_> = pastas.iter().map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok()).collect();
    let mut g = CACHE.lock().unwrap();
    if let Some((d, l)) = g.as_ref() {
        if *d == datas {
            return l.clone();
        }
    }
    let lista = Arc::new(ler(&pastas));
    *g = Some((datas, lista.clone()));
    lista
}

fn ler(pastas: &[PathBuf]) -> Vec<Programa> {
    let idioma = std::env::var("LC_ALL").or_else(|_| std::env::var("LC_MESSAGES")).or_else(|_| std::env::var("LANG")).unwrap_or_default();
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let mut vistos = std::collections::HashSet::new();
    let mut v = Vec::new();
    for p in pastas {
        let mut fila = vec![p.clone()];
        while let Some(d) = fila.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let arq = e.path();
                if arq.is_dir() {
                    fila.push(arq);
                    continue;
                }
                // subpasta vira prefixo: kde/x.desktop = kde-x
                let Some(id) = arq.strip_prefix(p).ok().and_then(|r| r.to_str()).and_then(|r| r.strip_suffix(".desktop")).map(|r| r.replace('/', "-")) else { continue };
                // o do usuário esconde o do sistema
                if !vistos.insert(id.clone()) {
                    continue;
                }
                if let Some(a) = std::fs::read_to_string(&arq).ok().and_then(|t| interpretar(&t, &idioma, &desktop)) {
                    v.push(Programa { id, arquivo: arq, ..a });
                }
            }
        }
    }
    v.sort_by_key(|a| a.nome.to_lowercase());
    v
}

/// Arquivo no formato .desktop/.ini: seção → chave → valor.
fn secoes(txt: &str) -> HashMap<&str, HashMap<&str, &str>> {
    let mut secoes: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    let mut atual = "";
    for l in txt.lines().map(str::trim) {
        if let Some(s) = l.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            atual = s;
        } else if let Some((k, v)) = l.split_once('=').filter(|_| !l.starts_with('#')) {
            secoes.entry(atual).or_default().entry(k.trim()).or_insert(v.trim());
        }
    }
    secoes
}

/// `None` para o que não é programa ou foi removido (Hidden).
fn interpretar(txt: &str, idioma: &str, desktop: &str) -> Option<Programa> {
    let secoes = secoes(txt);
    let base = secoes.get("Desktop Entry")?;
    let idioma = idioma.split('.').next().unwrap_or("");
    let texto = |m: &HashMap<&str, &str>, k: &str| -> String {
        let curto = idioma.split('_').next().unwrap_or("");
        let v = [idioma, curto].iter().filter(|i| !i.is_empty()).find_map(|i| m.get(format!("{k}[{i}]").as_str())).or_else(|| m.get(k));
        v.map(|v| v.replace("\\s", " ").replace("\\n", "\n").replace("\\\\", "\\")).unwrap_or_default()
    };
    let sim = |k: &str| base.get(k).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let lista = |k: &str| base.get(k).map(|v| v.split(';').filter(|s| !s.is_empty()).map(str::to_string).collect::<Vec<_>>());
    if base.get("Type").copied() != Some("Application") || sim("Hidden") {
        return None;
    }
    if base.get("TryExec").is_some_and(|t| terminal::no_path(t).is_none()) {
        return None;
    }
    let aqui = |l: &Vec<String>| l.iter().any(|d| desktop.split(':').any(|x| x == d));
    let oculto = sim("NoDisplay") || lista("OnlyShowIn").is_some_and(|l| !aqui(&l)) || lista("NotShowIn").is_some_and(|l| aqui(&l));
    let generico = texto(base, "GenericName");
    let acoes = lista("Actions").unwrap_or_default().iter().filter_map(|a| secoes.get(format!("Desktop Action {a}").as_str())).filter_map(|m| Some((texto(m, "Name"), m.get("Exec")?.to_string()))).collect();
    Some(Programa {
        nome: Some(texto(base, "Name")).filter(|n| !n.is_empty())?,
        descricao: if generico.is_empty() { texto(base, "Comment") } else { generico },
        palavras: texto(base, "Keywords").replace(';', " "),
        exec: base.get("Exec").map(|s| s.to_string()).unwrap_or_default(),
        icone: texto(base, "Icon"),
        terminal: sim("Terminal"),
        pasta: base.get("Path").map(|s| s.to_string()).unwrap_or_default(),
        classe: base.get("StartupWMClass").map(|s| s.to_lowercase()).unwrap_or_default(),
        mimes: lista("MimeType").unwrap_or_default(),
        acoes,
        oculto,
        ..Default::default()
    })
}

/// Programa de uma janela pelo app_id/classe dela.
pub fn da_janela(app_id: &str) -> Option<Programa> {
    let a = app_id.trim_end_matches(".desktop").to_lowercase();
    if a.is_empty() {
        return None;
    }
    let l = todos();
    let exe = |p: &Programa| partes(&p.exec).first().and_then(|e| e.rsplit('/').next().map(str::to_lowercase));
    l.iter()
        .find(|p| p.id.to_lowercase() == a)
        .or_else(|| l.iter().find(|p| p.classe == a))
        .or_else(|| l.iter().find(|p| p.id.to_lowercase().rsplit('.').next() == Some(a.as_str())))
        .or_else(|| l.iter().find(|p| !p.oculto && exe(p).as_deref() == Some(a.as_str())))
        .cloned()
}

/// Separa a linha Exec como a especificação manda (aspas duplas e `\`).
fn partes(exec: &str) -> Vec<String> {
    let (mut v, mut cur, mut aspas, mut tem) = (Vec::new(), String::new(), false, false);
    let mut it = exec.chars();
    while let Some(c) = it.next() {
        match c {
            '"' => (aspas, tem) = (!aspas, true),
            '\\' => cur.extend(it.next()),
            ' ' | '\t' if !aspas => {
                if tem || !cur.is_empty() {
                    v.push(std::mem::take(&mut cur));
                }
                tem = false;
            }
            c => cur.push(c),
        }
    }
    if tem || !cur.is_empty() {
        v.push(cur);
    }
    v
}

/// Troca os códigos `%f %U %c…` pelos arquivos e pelo nome.
fn argumentos(p: &Programa, exec: &str, arquivos: &[PathBuf]) -> Vec<String> {
    let cam = |a: &PathBuf| a.to_string_lossy().into_owned();
    let uri = |a: &PathBuf| super::janelas::uri(a);
    let mut out = Vec::new();
    for a in partes(exec) {
        match a.as_str() {
            "%f" => out.extend(arquivos.first().map(cam)),
            "%F" => out.extend(arquivos.iter().map(cam)),
            "%u" => out.extend(arquivos.first().map(uri)),
            "%U" => out.extend(arquivos.iter().map(uri)),
            "%i" if !p.icone.is_empty() => out.extend(["--icon".to_string(), p.icone.clone()]),
            "%i" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => {}
            _ => {
                let primeiro = arquivos.first();
                out.push(
                    a.replace("%c", &p.nome)
                        .replace("%k", &p.arquivo.to_string_lossy())
                        .replace("%f", &primeiro.map(cam).unwrap_or_default())
                        .replace("%u", &primeiro.map(uri).unwrap_or_default())
                        .replace("%%", "%"),
                )
            }
        }
    }
    out
}

pub fn abrir(p: &Programa, arquivos: &[PathBuf]) -> Result<(), String> {
    abrir_exec(p, &p.exec, arquivos)
}

/// `exec` pode ser o de uma ação do menu.
pub fn abrir_exec(p: &Programa, exec: &str, arquivos: &[PathBuf]) -> Result<(), String> {
    // programa que só aceita um arquivo abre uma vez para cada
    if arquivos.len() > 1 && !exec.contains("%F") && !exec.contains("%U") {
        return arquivos.iter().try_for_each(|a| abrir_exec(p, exec, std::slice::from_ref(a)));
    }
    let args = argumentos(p, exec, arquivos);
    let (prog, resto) = args.split_first().ok_or_else(|| format!("{} não diz como abrir", p.nome))?;
    let mut c = if p.terminal {
        terminal::comando(Some(&p.nome), None, &args).ok_or("Não achei um terminal instalado.")?
    } else {
        let mut c = std::process::Command::new(prog);
        c.args(resto);
        c
    };
    c.current_dir(if p.pasta.is_empty() { casa() } else { PathBuf::from(&p.pasta) });
    // grupo próprio: fechar a Ilhota não derruba o programa
    use std::os::unix::process::CommandExt;
    c.process_group(0);
    terminal::soltar(c).map_err(|e| format!("{}: {e}", p.nome))
}

// ---------- ícones ----------

struct Tema {
    /// (pasta, tamanho, escalável), das do tema às herdadas.
    pastas: Vec<(PathBuf, u32, bool)>,
}

fn temas() -> &'static Tema {
    static T: OnceLock<Tema> = OnceLock::new();
    T.get_or_init(|| {
        let bases: Vec<PathBuf> = std::iter::once(casa().join(".icons")).chain(pastas_dados().into_iter().map(|p| p.join("icons"))).collect();
        let atual = terminal::kde("kdeglobals", "Icons", "Theme").unwrap_or_else(|| "breeze-dark".into());
        let mut fila = std::collections::VecDeque::from([atual, "breeze-dark".into(), "breeze".into(), "Adwaita".into()]);
        let (mut vistos, mut pastas) = (std::collections::HashSet::from(["hicolor".to_string()]), Vec::new());
        let mut por = |nome: &str, pastas: &mut Vec<_>| -> Vec<String> {
            let raizes: Vec<PathBuf> = bases.iter().map(|b| b.join(nome)).filter(|p| p.is_dir()).collect();
            let Some(idx) = raizes.iter().find_map(|r| std::fs::read_to_string(r.join("index.theme")).ok()) else { return Vec::new() };
            let ini = secoes(&idx);
            let v = |s: &str, k: &str| ini.get(s).and_then(|m| m.get(k)).map(|v| v.to_string());
            let dirs = format!("{},{}", v("Icon Theme", "Directories").unwrap_or_default(), v("Icon Theme", "ScaledDirectories").unwrap_or_default());
            for d in dirs.split(',').map(str::trim).filter(|d| !d.is_empty()) {
                let tam = v(d, "Size").and_then(|s| s.parse().ok()).unwrap_or(48u32) * v(d, "Scale").and_then(|s| s.parse().ok()).unwrap_or(1);
                let esc = v(d, "Type").as_deref() == Some("Scalable");
                pastas.extend(raizes.iter().map(|r| r.join(d)).filter(|p| p.is_dir()).map(|p| (p, tam, esc)));
            }
            v("Icon Theme", "Inherits").map(|h| h.split(',').map(|s| s.trim().to_string()).collect()).unwrap_or_default()
        };
        while let Some(n) = fila.pop_front() {
            if vistos.insert(n.clone()) {
                // as herdadas vêm antes dos temas de reserva
                for (i, h) in por(&n, &mut pastas).into_iter().enumerate() {
                    fila.insert(i, h);
                }
            }
        }
        por("hicolor", &mut pastas);
        Tema { pastas }
    })
}

/// Arquivo do ícone `nome` (ou caminho completo) melhor para `px` pixels.
pub fn icone(nome: &str, px: u32) -> Option<PathBuf> {
    static CACHE: Mutex<Option<HashMap<(String, u32), Option<PathBuf>>>> = Mutex::new(None);
    if nome.is_empty() {
        return None;
    }
    if nome.starts_with('/') {
        return Some(PathBuf::from(nome)).filter(|p| p.is_file());
    }
    let chave = (nome.to_string(), px);
    if let Some(r) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(&chave) {
        return r.clone();
    }
    let r = achar(nome, px);
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(chave, r.clone());
    r
}

/// Nome do tema de uma pasta de ícones. Pelo nome, não pelo caminho: o mesmo tema costuma
/// estar em mais de uma raiz (sistema e Flatpak).
fn tema_de(d: &Path) -> Option<&std::ffi::OsStr> {
    d.ancestors().find(|a| a.parent().is_some_and(|p| p.ends_with("icons") || p.ends_with(".icons")))?.file_name()
}

fn achar(nome: &str, px: u32) -> Option<PathBuf> {
    // alguns .desktop trazem a extensão, que a especificação proíbe
    let nome = [".png", ".svg", ".xpm"].iter().fold(nome, |n, e| n.strip_suffix(e).unwrap_or(n));
    let mut melhor: Option<(PathBuf, u32)> = None;
    let mut raiz = None;
    for (d, tam, esc) in &temas().pastas {
        let tema = tema_de(d);
        if melhor.is_some() && tema != raiz {
            break; // achou no tema mais próximo: não desce para o herdado
        }
        for ext in ["svg", "png"] {
            let p = d.join(format!("{nome}.{ext}"));
            // maior e reduzido fica melhor que menor e esticado
            let custo = if *esc || (ext == "svg" && *tam >= px.min(48)) { 1 } else if *tam >= px { 2 + (*tam - px) } else { 2000 + (px - *tam) };
            if melhor.as_ref().is_none_or(|m| custo < m.1) && p.is_file() {
                melhor = Some((p, custo));
                raiz = tema;
            }
        }
    }
    melhor.map(|m| m.0).or_else(|| pastas_dados().iter().flat_map(|b| ["svg", "png"].map(|e| b.join("pixmaps").join(format!("{nome}.{e}")))).find(|p| p.is_file()))
}

/// Ícone do tipo de um arquivo ou pasta (pelo nome, sem abrir o arquivo).
pub fn icone_de_arquivo(p: &Path, pasta: bool, px: u32) -> Option<PathBuf> {
    if pasta {
        return icone("folder", px).or_else(|| icone("inode-directory", px));
    }
    let m = mime(p);
    let generico = format!("{}-x-generic", m.split('/').next().unwrap_or("text"));
    icone(&m.replace('/', "-"), px).or_else(|| icone(icones_mime().get(&m).map_or("", |s| s), px)).or_else(|| icone(&generico, px)).or_else(|| icone("unknown", px)).or_else(|| icone("text-x-generic", px))
}

fn icones_mime() -> &'static HashMap<String, String> {
    static M: OnceLock<HashMap<String, String>> = OnceLock::new();
    M.get_or_init(|| linhas_mime("generic-icons").filter_map(|l| l.split_once(':').map(|(a, b)| (a.to_string(), b.to_string()))).collect())
}

fn linhas_mime(arq: &str) -> impl Iterator<Item = String> {
    let arq = arq.to_string();
    pastas_dados().into_iter().filter_map(move |d| std::fs::read_to_string(d.join("mime").join(&arq)).ok()).flat_map(|t| t.lines().filter(|l| !l.starts_with('#')).map(str::to_string).collect::<Vec<_>>())
}

/// Tipo MIME pelo nome do arquivo, da base do sistema (shared-mime-info).
pub fn mime(p: &Path) -> String {
    struct Base {
        nomes: HashMap<String, String>,
        exts: HashMap<String, (u32, String)>,
    }
    static B: OnceLock<Base> = OnceLock::new();
    let b = B.get_or_init(|| {
        let mut b = Base { nomes: HashMap::new(), exts: HashMap::new() };
        for l in linhas_mime("globs2") {
            let mut it = l.splitn(3, ':');
            let (Some(peso), Some(tipo), Some(glob)) = (it.next().and_then(|p| p.parse::<u32>().ok()), it.next(), it.next()) else { continue };
            let glob = glob.split(':').next().unwrap_or(glob).to_lowercase();
            match glob.strip_prefix("*.") {
                Some(e) if !e.contains(['*', '[', '?']) => {
                    let v = b.exts.entry(e.to_string()).or_insert((0, String::new()));
                    if peso > v.0 {
                        *v = (peso, tipo.to_string());
                    }
                }
                None if !glob.contains(['*', '[', '?']) => drop(b.nomes.entry(glob).or_insert(tipo.to_string())),
                _ => {}
            }
        }
        b
    });
    let nome = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    if let Some(t) = b.nomes.get(&nome) {
        return t.clone();
    }
    // a extensão mais comprida primeiro: tar.gz antes de gz
    let mut resto = nome.as_str();
    while let Some((_, e)) = resto.split_once('.') {
        if let Some((_, t)) = b.exts.get(e) {
            return t.clone();
        }
        resto = e;
    }
    "application/octet-stream".into()
}

/// Programas que abrem este tipo, o padrão primeiro.
pub fn para_abrir(mime: &str) -> Vec<Programa> {
    let l = todos();
    let conf = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| casa().join(".config"));
    let listas: Vec<String> = [conf.join("mimeapps.list")].into_iter().chain(pastas_dados().into_iter().map(|d| d.join("applications/mimeapps.list"))).filter_map(|p| std::fs::read_to_string(p).ok()).collect();
    let ids = |s: &str| -> Vec<String> { listas.iter().filter_map(|t| terminal::valor_ini(t, s, mime)).flat_map(|v| v.split(';').filter(|x| !x.is_empty()).map(|x| x.trim_end_matches(".desktop").to_string()).collect::<Vec<_>>()).collect() };
    let fora = ids("Removed Associations");
    let mut v: Vec<Programa> = Vec::new();
    let mut por = |p: &Programa| {
        if !fora.contains(&p.id) && !v.iter().any(|x| x.id == p.id) {
            v.push(p.clone());
        }
    };
    for id in ids("Default Applications").into_iter().chain(ids("Added Associations")) {
        l.iter().filter(|p| p.id == id).for_each(&mut por);
    }
    // texto de qualquer tipo (código, configuração) abre em quem abre texto puro
    let texto = mime.starts_with("text/") && mime != "text/plain";
    l.iter().filter(|p| p.mimes.iter().any(|m| m == mime)).for_each(&mut por);
    l.iter().filter(|p| texto && p.mimes.iter().any(|m| m == "text/plain")).for_each(&mut por);
    v
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn le_desktop_no_idioma_e_esconde_o_que_deve() {
        let t = "[Desktop Entry]\nType=Application\nName=Files\nName[pt_BR]=Arquivos\nExec=\"/opt/meu app/x\" --a %U\nIcon=folder\nActions=nova;\n[Desktop Action nova]\nName=New\nExec=x --new\n";
        let p = interpretar(t, "pt_BR.UTF-8", "KDE").unwrap();
        assert_eq!((p.nome.as_str(), p.oculto, p.acoes.len()), ("Arquivos", false, 1));
        assert_eq!(argumentos(&p, &p.exec, &["/a b".into()]), ["/opt/meu app/x", "--a", "file:///a%20b"]);
        assert_eq!(argumentos(&p, "x %f --t=%c 100%%", &[]), ["x", "--t=Arquivos", "100%"]);
        assert!(interpretar(&t.replace("Icon=folder", "Hidden=true"), "", "KDE").is_none());
        assert!(interpretar(&t.replace("Icon=folder", "OnlyShowIn=GNOME;"), "", "KDE").unwrap().oculto);
        assert_eq!(partes(r#"a "b \"c\" d" """#), ["a", r#"b "c" d"#, ""]);
    }

    /// Nesta máquina (qualquer desktop Linux tem esses).
    #[test]
    #[ignore]
    fn acha_programas_icones_e_tipos_reais() {
        let t0 = std::time::Instant::now();
        let l = todos();
        let visiveis: Vec<_> = l.iter().filter(|p| !p.oculto).collect();
        let sem: Vec<_> = visiveis.iter().filter(|p| icone(&p.icone, 48).is_none()).map(|p| (&p.nome, &p.icone)).collect();
        println!("{} programas ({} visíveis) e ícones em {:?}; sem ícone: {sem:?}", l.len(), visiveis.len(), t0.elapsed());
        assert!(sem.len() * 10 <= visiveis.len());
        for (f, m) in [("a.TAR.GZ", "application/x-compressed-tar"), ("b.png", "image/png"), ("Makefile", "text/x-makefile"), ("c.pdf", "application/pdf")] {
            assert_eq!(mime(Path::new(f)), m);
            println!("{f}: {:?} abre em {:?}", icone_de_arquivo(Path::new(f), false, 48), para_abrir(m).iter().map(|p| p.nome.clone()).take(3).collect::<Vec<_>>());
        }
        println!("pasta: {:?}", icone_de_arquivo(Path::new("/"), true, 64));
        println!("konsole: {:?}", da_janela("org.kde.konsole").map(|p| p.nome));
    }

    #[test]
    fn mesmo_tema_em_duas_raizes() {
        let t = |p: &str| tema_de(Path::new(p)).map(|n| n.to_owned());
        assert_eq!(t("/usr/share/icons/hicolor/16x16/apps"), t("/var/lib/flatpak/exports/share/icons/hicolor/256x256/apps"));
        assert_ne!(t("/usr/share/icons/hicolor/16x16/apps"), t("/usr/share/icons/breeze/apps/48"));
    }
}
