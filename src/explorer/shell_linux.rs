//! O que no Windows é do shell: nomes, tipos, abrir, renomear e compactar.

use super::fs::{casa, motivo, renomear};
use super::lixeira;
use crate::linux::{programas, terminal};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A prévia do Windows é outra janela; aqui não existe.
pub enum Preview {}

/// Itens nossos do menu (ids a partir de `EXTRA_FIRST`).
pub enum MenuExtra {
    Item(u32, String),
    Sub(String, Vec<(u32, String)>),
}

pub const EXTRA_FIRST: u32 = 0x8000;

/// Só dá para saber pedindo ao dono da área de transferência: o botão fica sempre ligado.
pub fn pode_colar() -> bool {
    true
}

/// Sem extensão o ícone vem do conteúdo; .desktop tem o do programa.
pub fn has_own_icon(ext: &str) -> bool {
    matches!(ext, "" | "desktop")
}

pub fn display_name(p: &Path) -> String {
    if lixeira::e_raiz(p) {
        return "Lixeira".into();
    }
    if casa().as_deref() == Some(p) {
        return "Pasta pessoal".into();
    }
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Sistema".into())
}

/// Texto (UTF-8, sem bytes nulos)? `b` pode ter cortado a última letra no meio.
pub fn parece_texto(b: &[u8]) -> bool {
    !b.contains(&0) && std::str::from_utf8(b).map_or_else(|e| e.error_len().is_none(), |_| true)
}

fn comeco(p: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut b = Vec::new();
    // só arquivo comum: abrir um cano esperaria para sempre
    if p.metadata().is_ok_and(|m| m.is_file()) {
        let _ = std::fs::File::open(p).and_then(|f| f.take(1024).read_to_end(&mut b));
    }
    b
}

/// Tipo pelo nome; se ele não diz, pelo começo do conteúdo.
pub fn mime_de(p: &Path) -> String {
    let m = programas::mime(p);
    if m != "application/octet-stream" {
        return m;
    }
    let b = comeco(p);
    if b.starts_with(b"\x7fELF") {
        "application/x-executable".into()
    } else if b.starts_with(b"#!") {
        "application/x-shellscript".into()
    } else if parece_texto(&b) {
        "text/plain".into()
    } else {
        m
    }
}

/// "Documento PDF", da base de tipos do sistema, em português se houver.
pub fn nome_do_tipo(p: &Path) -> String {
    if p.extension().is_none() {
        return "Arquivo".into();
    }
    let m = programas::mime(p);
    let xml = programas::pastas_dados().iter().find_map(|d| std::fs::read_to_string(d.join("mime").join(format!("{m}.xml"))).ok()).unwrap_or_default();
    let achar = |marca: &str| xml.split_once(marca).and_then(|(_, r)| r.split_once("</comment>")).map(|(t, _)| t.replace("&amp;", "&"));
    let t = achar("<comment xml:lang=\"pt_BR\">").or_else(|| achar("<comment xml:lang=\"pt-BR\">")).or_else(|| achar("<comment xml:lang=\"pt\">")).or_else(|| achar("<comment>")).unwrap_or_default();
    let mut c = t.chars();
    c.next().map(|i| i.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Tem permissão de executar e é um programa (binário, script ou AppImage)?
pub fn executavel(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0) && {
        let b = comeco(p);
        b.starts_with(b"\x7fELF") || b.starts_with(b"#!")
    }
}

pub fn executar(p: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let mut c = Command::new(p);
    c.current_dir(p.parent().unwrap_or(Path::new("/"))).process_group(0);
    terminal::soltar(c).map_err(|e| motivo(&e))
}

/// Abre com o programa padrão, fora da thread da janela. Nunca executa o arquivo.
pub fn open(p: &Path) {
    let p = p.to_path_buf();
    let _ = std::thread::Builder::new().name("abrir".into()).spawn(move || {
        let r = match programas::para_abrir(&mime_de(&p)).first() {
            Some(prog) => programas::abrir(prog, std::slice::from_ref(&p)),
            None if executavel(&p) => Err("É um programa. Para rodar, use \"Executar\" no clique direito.".into()),
            None => Err("Nenhum programa instalado abre este tipo. Use \"Abrir com\" no clique direito.".into()),
        };
        if let Err(e) = r {
            super::janela::avisar_erro(format!("{}: {e}", display_name(&p)));
        }
    });
}

pub fn rename(p: &Path, novo: &str) -> Result<(), String> {
    if novo.is_empty() || novo == "." || novo == ".." || novo.contains(['/', '\0']) {
        return Err("Um nome de arquivo não pode conter / nem ser só ponto".into());
    }
    renomear(p, &p.with_file_name(novo)).map_err(|e| format!("Não deu para renomear: {}", motivo(&e)))
}

// ---------- compactar ----------

pub fn compactado(p: &Path) -> bool {
    let n = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    [".zip", ".7z", ".rar", ".tar", ".tgz", ".tbz2", ".txz", ".tzst", ".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"].iter().any(|e| n.ends_with(e))
}

fn rodar(mut c: Command) -> Result<(), String> {
    // sem entrada: um pedido de senha falha em vez de esperar para sempre
    let o = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).output().map_err(|e| motivo(&e))?;
    if o.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&o.stderr).lines().find(|l| !l.trim().is_empty()).unwrap_or("o compactador falhou").trim().to_string())
}

/// Cria `out` com os itens, todos dentro de `pasta`.
pub fn compactar(pasta: &Path, itens: &[PathBuf], out: &Path) -> Result<(), String> {
    let (mut c, args): (_, &[&str]) = if let Some(b) = terminal::no_path("bsdtar") {
        (Command::new(b), &["--format", "zip", "-c", "-f"])
    } else if let Some(z) = terminal::no_path("zip") {
        (Command::new(z), &["-q", "-r", "-y"])
    } else if let Some(z) = terminal::no_path("7z") {
        (Command::new(z), &["a", "-tzip", "-snl"])
    } else {
        return Err("instale o bsdtar (libarchive), o zip ou o 7z".into());
    };
    c.current_dir(pasta).args(args).arg(out);
    for n in itens.iter().filter_map(|p| p.file_name()) {
        // "./": um nome que começa com - ou @ não vira opção
        let especial = n.to_string_lossy().starts_with(['-', '@']);
        c.arg(if especial { Path::new(".").join(n) } else { n.into() });
    }
    // o arquivo é novo (nome livre): pela metade, some
    rodar(c).inspect_err(|_| drop(std::fs::remove_file(out)))
}

/// Extrai em `dest`, uma pasta nova e vazia; se falhar, ela some.
pub fn extrair(arq: &Path, dest: &Path) -> Result<(), String> {
    let ext = arq.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let mut c;
    if let Some(b) = terminal::no_path("bsdtar") {
        c = Command::new(b);
        c.args(["-x", "-f"]).arg(arq).arg("-C").arg(dest);
    } else if let (true, Some(u)) = (ext == "zip", terminal::no_path("unzip")) {
        c = Command::new(u);
        c.arg("-q").arg(arq).arg("-d").arg(dest);
    } else if let (true, Some(z)) = (matches!(ext.as_str(), "zip" | "7z" | "rar"), terminal::no_path("7z")) {
        c = Command::new(z);
        let mut o = std::ffi::OsString::from("-o");
        o.push(dest);
        c.args(["x", "-y"]).arg(o).arg(arq);
    } else if !matches!(ext.as_str(), "zip" | "7z" | "rar") {
        c = Command::new("tar");
        c.arg("-xf").arg(arq).arg("-C").arg(dest);
    } else {
        let _ = std::fs::remove_dir(dest);
        return Err("instale o bsdtar (libarchive), o unzip ou o 7z".into());
    }
    rodar(c).inspect_err(|_| drop(std::fs::remove_dir_all(dest)))
}

#[cfg(test)]
mod testes {
    use super::super::operacoes::testes::{ler, Temp};
    use super::*;

    #[test]
    fn compacta_e_extrai_nomes_estranhos() {
        if terminal::no_path("bsdtar").is_none() {
            return;
        }
        let t = Temp::nova("zip", false);
        let v = [t.com("-rf", "a"), t.com("@b ç.txt", "b"), t.com("d/c", "c").parent().unwrap().to_path_buf()];
        let z = t.0.join("x.zip");
        compactar(&t.0, &v, &z).unwrap();
        let d = t.0.join("fora");
        std::fs::create_dir(&d).unwrap();
        extrair(&z, &d).unwrap();
        assert_eq!((ler(d.join("-rf")), ler(d.join("@b ç.txt")), ler(d.join("d/c"))), ("a".into(), "b".into(), "c".into()));
        std::fs::write(&z, "lixo").unwrap();
        std::fs::create_dir(t.0.join("ruim")).unwrap();
        assert!(extrair(&z, &t.0.join("ruim")).is_err() && !t.0.join("ruim").exists());
        assert!(compactado(Path::new("a.TAR.gz")) && !compactado(Path::new("a.gz")));
    }

    #[test]
    fn tipo_e_nome() {
        let t = Temp::nova("tipo", false);
        assert_eq!(mime_de(&t.com("script", "#!/bin/sh\n")), "application/x-shellscript");
        assert_eq!(mime_de(&t.com("LEIA", "olá")), "text/plain");
        assert!(parece_texto(&"é".as_bytes()[..1]) && !parece_texto(b"a\0b") && !parece_texto(b"\xff\xfeabc"));
        let a = t.com("a", "1");
        t.com("b", "2");
        assert!(rename(&a, "b").is_err() && rename(&a, "x/y").is_err() && rename(&a, "..").is_err());
        assert_eq!(ler(t.0.join("b")), "2");
        assert!(!executavel(&a));
    }
}
