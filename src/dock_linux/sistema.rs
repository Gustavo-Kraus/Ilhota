//! O que a dock pede ao sistema: lixeira, cópias, volume, carga dos programas, bandeja,
//! arquivos recentes e os avisos que os programas mandam para as docks. O que demora roda
//! numa thread e volta como `Recado`.

use super::{recado, Recado};
use crate::linux::{janelas::uri, pergunta, terminal};
use std::collections::{HashMap, HashSet};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

fn numa_thread(nome: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name(nome.into()).spawn(f);
}

/// Mostra o erro numa janelinha (e no log).
pub fn falhou(titulo: &str, texto: &str) {
    crate::log(&format!("dock: {titulo}: {texto}"));
    let (t, x) = (titulo.to_string(), texto.to_string());
    numa_thread("dock-erro", move || drop(pergunta::perguntar(&t, &x, None, "Entendi")));
}

/// Roda e devolve o que o programa reclamou.
fn rodar(mut c: Command) -> Result<(), String> {
    let s = c.stdin(std::process::Stdio::null()).output().map_err(|e| format!("{}: {e}", c.get_program().to_string_lossy()))?;
    if s.status.success() {
        return Ok(());
    }
    let e = String::from_utf8_lossy(&s.stderr).trim().to_string();
    Err(if e.is_empty() { format!("{} terminou com erro.", c.get_program().to_string_lossy()) } else { e })
}

// ---------- lixeira e cópias ----------

fn pasta_lixeira() -> PathBuf {
    crate::linux::programas::pastas_dados()[0].join("Trash/files")
}

/// shortcut: olha só a lixeira da pasta pessoal; as de outros discos (.Trash-1000) não acendem
/// o ícone, embora "Abrir" e "Esvaziar" valham para todas.
fn lixeira_cheia() -> bool {
    std::fs::read_dir(pasta_lixeira()).is_ok_and(|mut d| d.next().is_some())
}

/// Manda para a lixeira do KDE (sem ele, a do GLib: é a mesma pasta).
pub fn para_lixeira(arquivos: Vec<PathBuf>) {
    numa_thread("dock-lixeira", move || {
        let c = if terminal::no_path("kioclient").is_some() {
            let mut c = Command::new("kioclient");
            c.args(["--noninteractive", "move"]).args(arquivos.iter().map(|p| uri(p))).arg("trash:/");
            c
        } else {
            let mut c = Command::new("gio");
            c.args(["trash", "--"]).args(&arquivos);
            c
        };
        if let Err(e) = rodar(c) {
            falhou("Não consegui mandar para a Lixeira", &e);
        }
        recado(Recado::Revigiar);
    });
}

/// Apaga de vez o que está na lixeira (quem chama já perguntou).
pub fn esvaziar_lixeira() {
    numa_thread("dock-lixeira", || {
        let mut c = if terminal::no_path("ktrash6").is_some() { Command::new("ktrash6") } else { Command::new("gio") };
        if c.get_program() == "gio" {
            c.arg("trash");
        }
        c.arg("--empty");
        if let Err(e) = rodar(c) {
            falhou("Não consegui esvaziar a Lixeira", &e);
        }
        recado(Recado::Revigiar);
    });
}

/// "foto.jpg" ocupado vira "foto (2).jpg".
pub fn nome_livre(pasta: &Path, nome: &str, pasta_dentro: bool) -> PathBuf {
    // o symlink quebrado também ocupa o nome
    let livre = |p: &Path| std::fs::symlink_metadata(p).is_err();
    let p = pasta.join(nome);
    if livre(&p) {
        return p;
    }
    let (base, ext) = match nome.rfind('.').filter(|i| *i > 0 && !pasta_dentro) {
        Some(i) => nome.split_at(i),
        None => (nome, ""),
    };
    (2..).map(|n| pasta.join(format!("{base} ({n}){ext}"))).find(|p| livre(p)).unwrap()
}

/// Copia para a pasta, nunca por cima do que já existe.
pub fn copiar_para(pasta: PathBuf, arquivos: Vec<PathBuf>) {
    numa_thread("dock-copia", move || {
        let mut erros = Vec::new();
        for a in arquivos {
            let Some(nome) = a.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
            if a.parent() == Some(pasta.as_path()) {
                continue; // já está lá
            }
            let destino = nome_livre(&pasta, &nome, a.is_dir());
            let mut c = Command::new("cp");
            c.args(["-a", "-T", "-n", "--"]).arg(&a).arg(&destino);
            if let Err(e) = rodar(c) {
                erros.push(e);
            }
        }
        if !erros.is_empty() {
            falhou(&format!("Não copiei tudo para {}", pasta.display()), &erros.join("\n"));
        }
    });
}

// ---------- pastas vigiadas (pilhas e lixeira) ----------

/// O kernel avisa (inotify) quando algo entra ou sai; a thread dorme o resto do tempo.
pub struct Vigia {
    fd: Arc<OwnedFd>,
    wds: Vec<i32>,
    fim: Arc<AtomicBool>,
}

impl Vigia {
    pub fn nova(pilhas: Vec<PathBuf>, px: u32) -> Option<Vigia> {
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let fd = Arc::new(unsafe { OwnedFd::from_raw_fd(fd) });
        let quais = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE;
        let wds = pilhas
            .iter()
            .cloned()
            .chain([pasta_lixeira()])
            .filter_map(|p| {
                use std::os::unix::ffi::OsStrExt;
                let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
                Some(unsafe { libc::inotify_add_watch(fd.as_raw_fd(), c.as_ptr(), quais) }).filter(|w| *w >= 0)
            })
            .collect::<Vec<_>>();
        let fim = Arc::new(AtomicBool::new(false));
        let (f, p) = (fd.clone(), fim.clone());
        let vigiando = !wds.is_empty();
        numa_thread("dock-pastas", move || {
            let mut buf = [0u8; 8192];
            let mut antes: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
            loop {
                let mut minis = Vec::new();
                for d in &pilhas {
                    let novo = crate::dock::recent_files(d, 1).pop().map(|x| x.0);
                    if antes.get(d) != Some(&novo) {
                        if let Some(img) = novo.as_deref().and_then(|a| Some((format!("stacktop:{}", a.display()), miniatura(a, px)?))) {
                            minis.push(img);
                        }
                        antes.insert(d.clone(), novo);
                    }
                }
                if p.load(Ordering::Relaxed) {
                    return;
                }
                recado(Recado::Pastas { cheia: lixeira_cheia(), topo: antes.clone(), minis });
                if !vigiando || unsafe { libc::read(f.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) } <= 0 || p.load(Ordering::Relaxed) {
                    return;
                }
                // junta a rajada: a próxima leitura já traz o que chegou enquanto isso
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
        });
        Some(Vigia { fd, wds, fim })
    }
}

impl Drop for Vigia {
    fn drop(&mut self) {
        self.fim.store(true, Ordering::Relaxed);
        for w in &self.wds {
            // tirar a vigia gera um aviso: é ele que acorda a thread para sair
            unsafe { libc::inotify_rm_watch(self.fd.as_raw_fd(), *w) };
        }
    }
}

pub type Imagem = (u32, u32, Vec<u8>);

/// Foto reduzida para `px` (só PNG e JPEG de tamanho razoável; o resto usa o ícone do tipo).
pub fn miniatura(p: &Path, px: u32) -> Option<Imagem> {
    let ext = p.extension()?.to_string_lossy().to_lowercase();
    if !["png", "jpg", "jpeg"].contains(&ext.as_str()) || std::fs::metadata(p).ok()?.len() > 20 << 20 {
        return None;
    }
    let mut l = image::ImageReader::open(p).ok()?.with_guessed_format().ok()?;
    let mut lim = image::Limits::default();
    lim.max_alloc = Some(200 << 20);
    l.limits(lim);
    let i = l.decode().ok()?.thumbnail(px, px).to_rgba8();
    Some((i.width(), i.height(), i.into_raw()))
}

// ---------- volume ----------

/// Muda o volume geral ou, com `app`, só o dos sons daquele programa.
pub fn volume(dentes: f32, app: Option<super::Alvo>) {
    let passo = format!("{}{}%", if dentes > 0.0 { "+" } else { "-" }, (dentes.abs() * 5.0).round().clamp(1.0, 25.0));
    numa_thread("dock-volume", move || {
        let ler = |args: &[&str]| Command::new("pactl").args(args).env("LC_ALL", "C").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        let por_cento = |t: &str| t.split('%').next().and_then(|t| t.rsplit(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse::<i32>().ok());
        let Some(app) = app else {
            // não sobe além de 100 %, mas também não derruba quem já está acima
            let agora = por_cento(&ler(&["get-sink-volume", "@DEFAULT_SINK@"])).unwrap_or(0);
            if passo.starts_with('-') || agora < 100 {
                let _ = rodar_pactl(&["set-sink-volume", "@DEFAULT_SINK@", &passo]);
            }
            let novo = por_cento(&ler(&["get-sink-volume", "@DEFAULT_SINK@"])).unwrap_or(agora);
            // a barrinha do próprio Plasma mostra quanto ficou
            if let Ok(c) = Connection::session() {
                let _ = c.call_method(Some("org.kde.plasmashell"), "/org/kde/osdService", Some("org.kde.osdService"), "volumeChanged", &(novo,));
            }
            return;
        };
        let sons: serde_json::Value = serde_json::from_str(&ler(&["-f", "json", "list", "sink-inputs"])).unwrap_or_default();
        for s in sons.as_array().into_iter().flatten() {
            let p = |k: &str| s["properties"][k].as_str().unwrap_or("").to_string();
            if app.casa(&p("application.name")) || app.casa(&p("application.process.binary")) {
                if let Some(i) = s["index"].as_u64() {
                    let _ = rodar_pactl(&["set-sink-input-volume", &i.to_string(), &passo]);
                }
            }
        }
    });
}

fn rodar_pactl(args: &[&str]) -> Result<(), String> {
    let mut c = Command::new("pactl");
    c.args(args);
    rodar(c)
}

// ---------- carga ----------

pub fn exe_de(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok()
}

/// Tempo de CPU (em tiques) por processo na amostra anterior.
pub type Tempos = HashMap<u32, u64>;

/// Soma, por executável, os tiques de CPU usados desde `antes` e a memória (MB).
pub fn cargas(quais: &HashSet<PathBuf>, antes: &Tempos) -> (HashMap<PathBuf, (u64, u32)>, Tempos) {
    let (mut soma, mut agora) = (HashMap::new(), Tempos::new());
    let pagina = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as u64;
    for e in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        let Some(exe) = exe_de(pid).filter(|x| quais.contains(x)) else { continue };
        let Some(t) = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| tiques(&s)) else { continue };
        let mem = std::fs::read_to_string(format!("/proc/{pid}/statm")).unwrap_or_default();
        let n: Vec<u64> = mem.split_whitespace().take(3).filter_map(|x| x.parse().ok()).collect();
        // sem a parte dividida com os outros, senão um navegador conta a mesma memória dez vezes
        let mb = n.get(1).zip(n.get(2)).map_or(0, |(r, s)| r.saturating_sub(*s) * pagina >> 20);
        let x: &mut (u64, u32) = soma.entry(exe).or_default();
        x.0 += antes.get(&pid).map_or(0, |a| t.saturating_sub(*a));
        x.1 += mb as u32;
        agora.insert(pid, t);
    }
    (soma, agora)
}

/// utime + stime de /proc/PID/stat (o nome pode ter espaço e parêntese).
fn tiques(stat: &str) -> Option<u64> {
    let c: Vec<&str> = stat[stat.rfind(')')? + 1..].split_whitespace().collect();
    Some(c.get(11)?.parse::<u64>().ok()? + c.get(12)?.parse::<u64>().ok()?)
}

// ---------- pastas do usuário e recentes ----------

/// Pasta do usuário (`DOWNLOAD`, `DOCUMENTS`…) segundo o user-dirs.dirs.
pub fn pasta_xdg(qual: &str) -> Option<PathBuf> {
    let casa = PathBuf::from(std::env::var_os("HOME")?);
    let conf = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| casa.join(".config")).join("user-dirs.dirs");
    let txt = std::fs::read_to_string(conf).unwrap_or_default();
    let v = txt.lines().find_map(|l| l.trim().strip_prefix(&format!("XDG_{qual}_DIR="))).map(|v| v.trim_matches('"').to_string())?;
    let p = match v.strip_prefix("$HOME/") {
        Some(r) => casa.join(r),
        None => PathBuf::from(v),
    };
    // apontar para a própria pasta pessoal quer dizer "não tenho"
    (p.is_dir() && p != casa).then_some(p)
}

/// Arquivos abertos há pouco com o programa (`recently-used.xbel`, que o KDE e o GTK gravam).
pub fn recentes(id: &str, exe: &str, max: usize) -> Vec<PathBuf> {
    let arq = crate::linux::programas::pastas_dados()[0].join("recently-used.xbel");
    recentes_em(&std::fs::read_to_string(arq).unwrap_or_default(), id, exe).into_iter().filter(|p| p.is_file()).take(max).collect()
}

fn recentes_em(xbel: &str, id: &str, exe: &str) -> Vec<PathBuf> {
    let attr = |t: &str, k: &str| -> Option<String> {
        let i = t.find(&format!("{k}=\""))? + k.len() + 2;
        let v = &t[i..i + t[i..].find('"')?];
        Some(v.replace("&apos;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
    };
    let mut v: Vec<(String, PathBuf)> = xbel
        .split("<bookmark ")
        .skip(1)
        .filter(|b| {
            b.split("<bookmark:application ").skip(1).any(|a| {
                let prog = attr(a, "exec").unwrap_or_default();
                let prog = prog.trim_matches('\'').split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string();
                attr(a, "name").is_some_and(|n| n.eq_ignore_ascii_case(id)) || (!exe.is_empty() && prog == exe)
            })
        })
        .filter_map(|b| Some((attr(b, "modified")?, crate::linux::janelas::caminho_de(&attr(b, "href")?)?)))
        .collect();
    // datas ISO: a ordem do texto é a ordem do tempo
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().map(|x| x.1).collect()
}

// ---------- D-Bus ----------

/// Mostra só estas janelas, como a barra do Plasma faz (vazio = volta ao normal).
pub fn destacar(uuids: Vec<String>) {
    numa_thread("dock-destaque", move || {
        if let Ok(c) = Connection::session() {
            let _ = c.call_method(Some("org.kde.KWin"), "/org/kde/KWin/HighlightWindow", Some("org.kde.KWin.HighlightWindow"), "highlightWindows", &(uuids,));
        }
    });
}

#[derive(Clone, Debug)]
pub struct ItemBandeja {
    pub servico: String,
    pub caminho: String,
    pub nome: String,
    pub icone: String,
    pub pixels: Option<Imagem>,
}

/// Programas com ícone na bandeja; a resposta chega como `Recado::Bandeja`.
pub fn bandeja() {
    numa_thread("dock-bandeja", || {
        let v = ler_bandeja().unwrap_or_else(|e| {
            crate::log(&format!("dock: bandeja: {e}"));
            Vec::new()
        });
        recado(Recado::Bandeja(v));
    });
}

fn ler_bandeja() -> zbus::Result<Vec<ItemBandeja>> {
    let c = Connection::session()?;
    let quem = Proxy::new(&c, "org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher")?;
    let nomes: Vec<String> = quem.get_property("RegisteredStatusNotifierItems")?;
    let mut v = Vec::new();
    for n in nomes {
        let (servico, caminho) = n.find('/').map_or((n.as_str(), "/StatusNotifierItem"), |i| n.split_at(i));
        let Ok(m) = c.call_method(Some(servico), caminho, Some("org.freedesktop.DBus.Properties"), "GetAll", &("org.kde.StatusNotifierItem",)) else { continue };
        let Ok(p) = m.body().deserialize::<HashMap<String, OwnedValue>>() else { continue };
        let txt = |k: &str| p.get(k).and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default();
        let icone = txt("IconName");
        // ícone numa pasta do próprio programa (Electron, Ayatana)
        let pasta = PathBuf::from(txt("IconThemePath"));
        let achado = if pasta.is_absolute() { ["svg", "png"].iter().map(|e| pasta.join(format!("{icone}.{e}"))).find(|p| p.is_file()) } else { None };
        v.push(ItemBandeja {
            servico: servico.into(),
            caminho: caminho.into(),
            nome: [txt("Title"), txt("Id")].into_iter().find(|t| !t.trim().is_empty()).unwrap_or_else(|| "Programa".into()),
            icone: achado.map_or(icone, |p| p.to_string_lossy().into_owned()),
            pixels: p.get("IconPixmap").and_then(|v| pixmap(v)),
        });
    }
    Ok(v)
}

/// O maior dos IconPixmap: a(iiay), ARGB em ordem de rede → RGBA.
fn pixmap(v: &Value) -> Option<Imagem> {
    let Value::Array(a) = v else { return None };
    let maior = a.iter().filter_map(|x| match x {
        Value::Structure(s) => match s.fields() {
            [Value::I32(w), Value::I32(h), Value::Array(b)] => Some((*w, *h, b)),
            _ => None,
        },
        _ => None,
    });
    let (w, h, b) = maior.max_by_key(|x| x.0)?;
    let b: Vec<u8> = b.iter().filter_map(|x| if let Value::U8(n) = x { Some(*n) } else { None }).collect();
    // o tamanho vem do outro programa: confere antes de confiar
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) || b.len() != (w * h * 4) as usize {
        return None;
    }
    Some((w as u32, h as u32, b.chunks_exact(4).flat_map(|p| [p[1], p[2], p[3], p[0]]).collect()))
}

/// Clique num ícone da bandeja (`menu` = o botão direito).
pub fn clicar_bandeja(i: ItemBandeja, menu: bool) {
    numa_thread("dock-bandeja", move || {
        let r = Connection::session().and_then(|c| c.call_method(Some(i.servico.as_str()), i.caminho.as_str(), Some("org.kde.StatusNotifierItem"), if menu { "ContextMenu" } else { "Activate" }, &(0i32, 0i32)).map(drop));
        if let Err(e) = r {
            crate::log(&format!("dock: {} não respondeu ao clique: {e}", i.nome));
        }
    });
}

/// O que um programa anuncia para as docks (contador, progresso, pedido de atenção).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Anuncio {
    pub conta: u32,
    pub progresso: Option<f32>,
    pub urgente: bool,
}

/// Escuta o `com.canonical.Unity.LauncherEntry`, que Telegram, Discord, Thunderbird, Chrome
/// e o KDE usam. Uma thread só, dormindo no D-Bus.
/// shortcut: depois da primeira dock ela fica até a Ilhota fechar; encerrar junto se pesar.
pub fn escutar_anuncios() {
    static UMA: std::sync::Once = std::sync::Once::new();
    UMA.call_once(|| {
        numa_thread("dock-avisos", || {
            let r = (|| -> zbus::Result<()> {
                let c = Connection::session()?;
                let regra = zbus::MatchRule::builder().msg_type(zbus::message::Type::Signal).interface("com.canonical.Unity.LauncherEntry")?.member("Update")?.build();
                let mut tudo: HashMap<String, HashMap<String, OwnedValue>> = HashMap::new();
                for m in zbus::blocking::MessageIterator::for_match_rule(regra, &c, None)? {
                    let m = m?;
                    let Ok((app, novo)) = m.body().deserialize::<(String, HashMap<String, OwnedValue>)>() else { continue };
                    let app = app.trim_start_matches("application://").trim_end_matches(".desktop").to_lowercase();
                    // cada aviso traz só o que mudou
                    let p = tudo.entry(app.clone()).or_default();
                    p.extend(novo);
                    recado(Recado::Anuncio(app, anuncio(p)));
                }
                Ok(())
            })();
            if let Err(e) = r {
                crate::log(&format!("dock: avisos dos programas: {e}"));
            }
        });
    });
}

fn anuncio(p: &HashMap<String, OwnedValue>) -> Anuncio {
    let sim = |k: &str| p.get(k).is_some_and(|v| matches!(**v, Value::Bool(true)));
    let conta = match p.get("count").map(|v| &**v) {
        Some(Value::I64(n)) => (*n).clamp(0, 9999) as u32,
        Some(Value::I32(n)) => (*n).clamp(0, 9999) as u32,
        Some(Value::U32(n)) => (*n).min(9999),
        _ => 0,
    };
    let progresso = p.get("progress").and_then(|v| v.downcast_ref::<f64>().ok()).map(|f| f as f32);
    Anuncio { conta: if sim("count-visible") { conta } else { 0 }, progresso: progresso.filter(|_| sim("progress-visible")), urgente: sim("urgent") }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn copia_nunca_escolhe_nome_ocupado() {
        let d = std::env::temp_dir().join(format!("ilhota-dock-nome-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Pasta v1.0")).unwrap();
        std::fs::write(d.join("a.txt"), "1").unwrap();
        std::fs::write(d.join("a (2).txt"), "1").unwrap();
        std::os::unix::fs::symlink("/nao/existe", d.join("elo")).unwrap();
        assert_eq!(nome_livre(&d, "b.txt", false), d.join("b.txt"));
        assert_eq!(nome_livre(&d, "a.txt", false), d.join("a (3).txt"));
        assert_eq!(nome_livre(&d, "Pasta v1.0", true), d.join("Pasta v1.0 (2)"));
        assert_eq!(nome_livre(&d, "elo", false), d.join("elo (2)"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn le_proc_e_xbel() {
        assert_eq!(tiques("12 (a) b (c) S 1 2 3 4 5 6 7 8 9 10 30 12 0 0 20"), Some(42));
        assert_eq!(tiques("lixo"), None);
        let x = r#"<xbel><bookmark href="file:///tmp/a%20b.txt" modified="2026-01-01T00:00:00Z"><bookmark:application name="org.kde.kate" exec="&apos;kate %u&apos;"/></bookmark>
            <bookmark href="file:///tmp/n&amp;m.txt" modified="2026-02-01T00:00:00Z"><bookmark:application name="Kate" exec="/usr/bin/kate %u"/></bookmark>
            <bookmark href="https://x" modified="2026-03-01T00:00:00Z"><bookmark:application name="kate" exec="kate"/></bookmark></xbel>"#;
        assert_eq!(recentes_em(x, "org.kde.kate", "kate"), [PathBuf::from("/tmp/n&m.txt"), PathBuf::from("/tmp/a b.txt")]);
        assert!(recentes_em(x, "gimp", "").is_empty());
    }

    #[test]
    fn anuncio_so_vale_visivel() {
        let v = |x: Value<'static>| OwnedValue::try_from(x).unwrap();
        let mut p = HashMap::from([("count".to_string(), v(Value::I64(5))), ("progress".to_string(), v(Value::F64(0.5)))]);
        assert_eq!(anuncio(&p), Anuncio::default());
        p.insert("count-visible".into(), v(Value::Bool(true)));
        p.insert("progress-visible".into(), v(Value::Bool(true)));
        assert_eq!(anuncio(&p), Anuncio { conta: 5, progresso: Some(0.5), urgente: false });
    }
}
