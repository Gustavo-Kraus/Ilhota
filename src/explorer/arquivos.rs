//! Compactar e extrair arquivos. Aqui fica o que vale para qualquer formato (nome livre,
//! lista do que entra, nomes seguros, limpar o que sobrou de uma falha).
//!
//! Formato novo: uma variante em `Formato` (e em `TODOS`) e um arquivo irmão do `zip.rs`.
//! Os `match` não têm `_` de propósito: o compilador aponta o que falta. O menu sai de `TODOS`.

mod zip;

use std::collections::HashSet;
use std::fs::File;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Tamanho do pedaço comprimido por vez, e do maior bloco lido ou gravado.
const PEDACO: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Formato {
    Zip,
}

impl Formato {
    pub const TODOS: &'static [Formato] = &[Formato::Zip];

    pub fn ext(self) -> &'static str {
        match self {
            Formato::Zip => "zip",
        }
    }

    pub fn de(p: &Path) -> Option<Formato> {
        let e = p.extension()?;
        Self::TODOS.iter().copied().find(|f| e.eq_ignore_ascii_case(f.ext()))
    }
}

#[derive(Clone, Copy)]
pub enum Pedido {
    Compactar(Formato),
    Extrair,
}

/// Um arquivo ou pasta que vai entrar no compactado.
struct Item {
    caminho: PathBuf,
    /// Caminho lá dentro, com `/` e sem barra no fim.
    nome: String,
    pasta: bool,
    tam: u64,
    /// Última modificação (FILETIME).
    modificado: u64,
}

/// Compacta os itens num arquivo novo dentro de `folder`.
pub fn compactar(f: Formato, folder: &Path, items: &[PathBuf]) -> Result<PathBuf, String> {
    let nome = match items {
        // "v1.2" é o nome inteiro de uma pasta, não "v1" com extensão
        [um] if um.is_dir() => um.file_name(),
        [um] => um.file_stem(),
        _ => folder.file_name(),
    };
    let nome = nome.map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Arquivos".into());
    // lista antes de criar a saída: ela nunca entra em si mesma
    let itens = listar(items)?;
    let out = super::batch::unique(folder.join(format!("{nome}.{}", f.ext())));
    // create_new: se outro programa criou esse nome agora, falha sem tocar no arquivo dele
    let arq = File::create_new(&out).map_err(|e| e.to_string())?;
    let r = match f {
        Formato::Zip => zip::gravar(&itens, arq),
    };
    if r.is_err() {
        let _ = std::fs::remove_file(&out);
    }
    r.map(|_| out)
}

/// Extrai numa pasta nova com o nome do arquivo.
pub fn extrair(file: &Path) -> Result<PathBuf, String> {
    match Formato::de(file).ok_or("formato não suportado")? {
        Formato::Zip => {
            let z = zip::abrir(file)?;
            em_pasta_nova(file, |dest| zip::extrair(z, dest))
        }
    }
}

/// Cria a pasta e apaga tudo se `f` falhar. Só apaga porque foi ela que criou
/// (`create_dir` falha se a pasta já existe).
fn em_pasta_nova(file: &Path, f: impl FnOnce(&Path) -> Result<(), String>) -> Result<PathBuf, String> {
    let folder = file.parent().ok_or("sem pasta")?;
    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    // o Windows tira o ponto e o espaço do fim ao criar a pasta, mas não ao gravar dentro dela
    let stem = Some(stem.trim_end_matches(['.', ' '])).filter(|s| !s.is_empty()).unwrap_or("Extraído");
    // pasta não tem extensão: a segunda "v1.2" é "v1.2 (2)", não "v1 (2).2"
    let dest = if folder.join(stem).exists() { (2..).map(|n| folder.join(format!("{stem} ({n})"))).find(|p| !p.exists()).ok_or("sem nome livre")? } else { folder.join(stem) };
    std::fs::create_dir(&dest).map_err(|e| e.to_string())?;
    let r = f(&dest);
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&dest);
    }
    r.map(|_| dest)
}

/// Tudo que entra, com as subpastas. Links de pasta (junção) achados no caminho ficam de fora:
/// os de Documentos negam acesso, os do pnpm repetem tudo e alguns fecham um círculo.
fn listar(items: &[PathBuf]) -> Result<Vec<Item>, String> {
    let com_nome = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let mut v = Vec::new();
    // (pasta, nome lá dentro)
    let mut pilha: Vec<(PathBuf, String)> = Vec::new();
    let mut usados = HashSet::new();
    for p in items {
        let base = p.file_name().ok_or("não dá para compactar um disco inteiro")?.to_str().ok_or("nome de arquivo inválido")?;
        // itens da busca ou da cesta podem vir de pastas diferentes com o mesmo nome
        let nome = nome_livre(base, |n| usados.contains(&n.to_lowercase()));
        usados.insert(nome.to_lowercase());
        let m = std::fs::metadata(p).map_err(|e| com_nome(p, e))?;
        if m.is_dir() {
            pilha.push((p.clone(), nome.clone()));
        }
        v.push(Item { caminho: p.clone(), nome, pasta: m.is_dir(), tam: m.len(), modificado: m.last_write_time() });
    }
    while let Some((dir, prefixo)) = pilha.pop() {
        for e in std::fs::read_dir(&dir).map_err(|e| com_nome(&dir, e))? {
            let e = e.map_err(|e| com_nome(&dir, e))?;
            let p = e.path();
            let nome = format!("{prefixo}/{}", e.file_name().to_str().ok_or_else(|| format!("{}: nome de arquivo inválido", p.display()))?);
            let mut m = e.metadata().map_err(|e| com_nome(&p, e))?;
            if m.is_symlink() {
                m = match std::fs::metadata(&p) {
                    Ok(alvo) if alvo.is_file() => alvo,
                    _ => {
                        crate::log(&format!("explorador: link de pasta ou quebrado ficou fora do compactado: {}", p.display()));
                        continue;
                    }
                };
            } else if m.is_file() && m.len() > PEDACO as u64 {
                // o tamanho que a pasta informa pode estar atrasado; o do arquivo não
                m = std::fs::metadata(&p).map_err(|e| com_nome(&p, e))?;
            }
            if m.is_dir() {
                pilha.push((p.clone(), nome.clone()));
            }
            v.push(Item { caminho: p, nome, pasta: m.is_dir(), tam: m.len(), modificado: m.last_write_time() });
        }
    }
    Ok(v)
}

/// "a.txt", "a (2).txt", "a (3).txt"... até um que não esteja ocupado.
fn nome_livre(nome: &str, ocupado: impl Fn(&str) -> bool) -> String {
    if !ocupado(nome) {
        return nome.to_string();
    }
    let ini = nome.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let (stem, ext) = match nome[ini..].rfind('.') {
        Some(i) if i > 0 => nome.split_at(ini + i),
        _ => (nome, ""),
    };
    (2u64..).map(|n| format!("{stem} ({n}){ext}")).find(|c| !ocupado(c)).unwrap_or_default()
}

/// Caminho relativo seguro para um nome vindo de dentro do compactado: nunca sai da pasta
/// de destino e troca por `_` o que o Windows não aceita. Vazio = a própria raiz.
fn nome_seguro(nome: &str) -> Result<String, String> {
    let mut partes = Vec::new();
    for parte in nome.split(['/', '\\']) {
        match parte {
            "" | "." => continue,
            ".." => return Err(format!("caminho perigoso no arquivo: {nome}")),
            _ => {}
        }
        let limpo: String = parte.chars().map(|c| if c < ' ' || "<>:\"|?*".contains(c) { '_' } else { c }).collect();
        let limpo = limpo.trim_end_matches(['.', ' ']);
        let raiz = limpo.split('.').next().unwrap_or("").trim_end().to_uppercase();
        let numerado = |p: &str| raiz.strip_prefix(p).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| "123456789¹²³".contains(c)));
        let reservado = matches!(raiz.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numerado("COM") || numerado("LPT");
        partes.push(if limpo.is_empty() || reservado { format!("_{limpo}") } else { limpo.to_string() });
    }
    Ok(partes.join("\\"))
}

/// Quantas threads usar para `tarefas` tarefas.
fn threads(tarefas: usize) -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).min(tarefas).max(1)
}

/// Abaixo do normal: usa tudo que estiver livre sem engasgar a ilha nem o jogo.
fn prioridade_baixa() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatos() {
        assert_eq!(Formato::de(Path::new(r"C:\a.ZIP")), Some(Formato::Zip));
        assert_eq!(Formato::de(Path::new("a.txt")), None);
        assert_eq!(Formato::de(Path::new("zip")), None);
    }

    #[test]
    fn nomes_seguros() {
        let ok = |n: &str| nome_seguro(n).unwrap();
        assert_eq!(ok("pasta/ação.txt"), r"pasta\ação.txt");
        assert_eq!(ok("/etc/x"), r"etc\x");
        assert_eq!(ok(r"C:\Windows\x"), r"C_\Windows\x");
        assert_eq!(ok("a.txt:oculto"), "a.txt_oculto");
        assert_eq!(ok("nul.txt/COM1/com10/fim. ."), r"_nul.txt\_COM1\com10\fim");
        assert_eq!(ok("./a//.../b"), r"a\_\b");
        assert!(nome_seguro("a/../../x").is_err());
        assert!(nome_seguro(r"..\x").is_err());
    }

    #[test]
    fn nomes_livres() {
        assert_eq!(nome_livre("a.txt", |_| false), "a.txt");
        assert_eq!(nome_livre(r"p.q\a.txt", |n| n == r"p.q\a.txt"), r"p.q\a (2).txt");
        assert_eq!(nome_livre(r"p.q\LEIA", |n| !n.contains('3')), r"p.q\LEIA (3)");
    }
}
