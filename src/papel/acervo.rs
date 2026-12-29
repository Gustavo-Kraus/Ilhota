//! Papéis instalados (os de dentro do exe e as pastas em `papeis/`), adicionar, remover e buscar.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::efeito;
use super::modelo::{self, Papel, Tipo};
use crate::launcher::fold;

/// Os embutidos primeiro, depois os da pasta em ordem de título.
pub fn instalados() -> Vec<Papel> {
    let mut v = efeito::embutidos();
    let mut meus: Vec<Papel> = fs::read_dir(modelo::pasta())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| modelo::ler_papel(&e.path()).ok())
        .filter(|p| !embutido(&p.id))
        .collect();
    meus.sort_by_key(|p| fold(&p.titulo));
    v.append(&mut meus);
    v
}

pub fn embutido(id: &str) -> bool {
    efeito::embutidos().iter().any(|p| p.id == id)
}

/// Miniatura guardada (`_` não é nome de papel, então não se confunde com um).
pub fn miniatura(id: &str) -> PathBuf {
    modelo::pasta().join("_previas").join(format!("{id}.png"))
}

pub fn casa(p: &Papel, busca: &str) -> bool {
    let tudo = fold(&format!("{} {}", p.titulo, p.autor));
    fold(busca).split_whitespace().all(|t| tudo.contains(t))
}

pub fn tipo_de(p: &Path) -> Option<Tipo> {
    Some(match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" | "webm" => Tipo::Video,
        "gif" => Tipo::Gif,
        "png" | "jpg" | "jpeg" => Tipo::Imagem,
        "hlsl" => Tipo::Efeito,
        _ => return None,
    })
}

/// "Meu Vídeo (1)" → "meu-video-1".
fn nome_de_pasta(titulo: &str) -> String {
    let mut s = String::new();
    for c in fold(titulo).chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
        } else if !s.is_empty() && !s.ends_with('-') {
            s.push('-');
        }
    }
    s.truncate(56); // sobra lugar para o "-99"
    let s = s.trim_end_matches('-');
    if modelo::id_ok(s) { s.into() } else { "papel".into() }
}

/// Copia o arquivo para a pasta dos papéis. O original não é tocado.
pub fn adicionar(p: &Path) -> Result<Papel, String> {
    let novo = adicionar_em(&modelo::pasta(), p, &validar_efeito)?;
    let _ = fs::remove_file(miniatura(&novo.id)); // sobra de um papel antigo com o mesmo nome
    Ok(novo)
}

/// Compila num processo à parte, com prazo: um efeito que trava o compilador não derruba nem prende a ilha.
fn validar_efeito(origem: &Path) -> Result<(), String> {
    let nao = |e: &str| format!("o efeito não compila: {e}");
    let mut c = std::env::current_exe()
        .and_then(|exe| Command::new(exe).arg("--papel-compila").arg(origem).stdout(Stdio::piped()).spawn())
        .map_err(|e| nao(&e.to_string()))?;
    super::guarda::no_job(&c);
    let ate = Instant::now() + Duration::from_secs(20);
    loop {
        match c.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < ate => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                super::guarda::matar(&mut c);
                return Err(nao("demorou demais"));
            }
        }
    }
    let mut dito = String::new();
    let _ = c.stdout.take().map(|mut s| s.read_to_string(&mut dito));
    // o filho já manda a frase pronta, com a linha do erro
    Err(if dito.trim().is_empty() { nao("o compilador falhou") } else { dito.trim().to_string() })
}

fn adicionar_em(dir: &Path, origem: &Path, validar: &dyn Fn(&Path) -> Result<(), String>) -> Result<Papel, String> {
    let tipo = tipo_de(origem).ok_or("tipo de arquivo não aceito (use MP4, GIF, PNG, JPG ou .hlsl)")?;
    let titulo = origem.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if tipo == Tipo::Efeito {
        validar(origem)?;
    }
    let base = nome_de_pasta(&titulo);
    let id = std::iter::once(base.clone())
        .chain((2..100).map(|n| format!("{base}-{n}")))
        .find(|id| !embutido(id) && !dir.join(id).exists())
        .ok_or("já existem papéis demais com esse nome")?;
    let ext = origem.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let arquivo = format!("papel.{ext}");
    let papel = Papel { id: id.clone(), titulo, tipo, arquivo: PathBuf::from(&arquivo), autor: String::new(), licenca: String::new(), origem: String::new(), propriedades: Vec::new() };
    // monta numa pasta que a lista ignora (`_`) e só então dá o nome: nada pela metade aparece
    let meio = dir.join(format!("_novo-{id}"));
    let r = fs::create_dir_all(&meio)
        .and_then(|()| fs::copy(origem, meio.join(&arquivo)))
        .and_then(|_| fs::write(meio.join("papel.json"), serde_json::to_vec_pretty(&papel)?))
        .and_then(|()| fs::rename(&meio, dir.join(&id)));
    if let Err(e) = r {
        let _ = fs::remove_dir_all(&meio);
        return Err(format!("não consegui copiar: {e}"));
    }
    modelo::ler_papel(&dir.join(&id))
}

/// Guarda só o `papel.json` de um papel cujo arquivo fica onde está (vídeo da Steam).
pub fn trazer(p: &Papel) -> Result<(), String> {
    trazer_em(&modelo::pasta(), p)?;
    let _ = fs::remove_file(miniatura(&p.id));
    Ok(())
}

fn trazer_em(dir: &Path, p: &Papel) -> Result<(), String> {
    let pasta = dir.join(&p.id);
    let json = serde_json::to_vec_pretty(p).map_err(|e| e.to_string())?;
    modelo::gravar_atomico(&pasta, "papel.json", &json).map_err(|e| format!("não consegui gravar: {e}"))?;
    modelo::ler_papel(&pasta).map(|_| ()).inspect_err(|_| {
        let _ = fs::remove_dir_all(&pasta);
    })
}

/// Manda a pasta do papel para a Lixeira.
pub fn remover(id: &str) -> Result<(), String> {
    if embutido(id) {
        return Err("os papéis que vêm com a Ilhota não podem ser removidos".into());
    }
    let pasta = modelo::pasta().join(id);
    if !modelo::id_ok(id) || !pasta.is_dir() {
        return Err("papel não encontrado".into());
    }
    let _ = fs::remove_file(miniatura(id));
    crate::explorer::shell::recycle(Default::default(), &[pasta]).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compila(p: &Path) -> Result<(), String> {
        efeito::compilar(&fs::read_to_string(p).unwrap()).map(|_| ()).map_err(|e| format!("o efeito não compila: {e}"))
    }

    fn pasta_de(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ilhota-acervo-{}", std::process::id())).join(nome);
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn arquivo(d: &Path, nome: &str) -> PathBuf {
        let p = d.join(nome);
        fs::write(&p, b"conteudo").unwrap();
        p
    }

    #[test]
    fn trazer_nao_copia_o_video() {
        let d = pasta_de("trazer");
        let video = arquivo(&d, "v.mp4");
        let p = Papel { id: "steam-1".into(), titulo: "Mar".into(), tipo: Tipo::Video, arquivo: video.clone(), autor: String::new(), licenca: String::new(), origem: "steam:1".into(), propriedades: Vec::new() };
        trazer_em(&d, &p).unwrap();
        assert_eq!(modelo::ler_papel(&d.join("steam-1")).unwrap().arquivo, video);
        assert_eq!(fs::read_dir(d.join("steam-1")).unwrap().count(), 1);
    }

    #[test]
    fn adicionar_copia_e_nao_toca_no_original() {
        let d = pasta_de("copia");
        let origem = arquivo(&d, "Praia.PNG");
        let p = adicionar_em(&d.join("papeis"), &origem, &compila).unwrap();
        assert_eq!((p.id.as_str(), p.titulo.as_str(), p.tipo), ("praia", "Praia", Tipo::Imagem));
        assert_eq!(fs::read(&p.arquivo).unwrap(), b"conteudo");
        assert!(p.arquivo.starts_with(d.join("papeis")));
        assert_eq!(fs::read(&origem).unwrap(), b"conteudo");
    }

    #[test]
    fn titulo_vira_id() {
        let d = pasta_de("id");
        let origem = arquivo(&d, "Meu Vídeo (1).mp4");
        let papeis = d.join("papeis");
        assert_eq!(adicionar_em(&papeis, &origem, &compila).unwrap().id, "meu-video-1");
        assert_eq!(adicionar_em(&papeis, &origem, &compila).unwrap().id, "meu-video-1-2");
        // não pode encobrir um embutido nem virar nome de aparelho
        assert_eq!(adicionar_em(&papeis, &arquivo(&d, "Chuva.mp4"), &compila).unwrap().id, "chuva-2");
        assert_eq!(nome_de_pasta("CON"), "papel");
        assert_eq!(nome_de_pasta("★★"), "papel");
        assert!(modelo::id_ok(&format!("{}-99", nome_de_pasta(&"a ".repeat(80)))));
    }

    #[test]
    fn extensao_desconhecida() {
        let d = pasta_de("ext");
        assert!(adicionar_em(&d.join("papeis"), &arquivo(&d, "a.exe"), &compila).is_err());
        assert!(adicionar_em(&d.join("papeis"), &arquivo(&d, "semext"), &compila).is_err());
        assert!(!d.join("papeis").exists());
    }

    #[test]
    fn falha_no_meio_nao_deixa_sobra() {
        let d = pasta_de("meio");
        let origem = d.join("pasta.mp4");
        fs::create_dir(&origem).unwrap(); // copiar uma pasta falha depois de a `_novo-` existir
        let papeis = d.join("papeis");
        assert!(adicionar_em(&papeis, &origem, &compila).is_err());
        assert_eq!(fs::read_dir(&papeis).map(|r| r.count()).unwrap_or(0), 0);
    }

    #[test]
    fn efeito_que_nao_compila_nao_entra() {
        let d = pasta_de("hlsl");
        assert!(adicionar_em(&d.join("papeis"), &arquivo(&d, "ruim.hlsl"), &compila).unwrap_err().contains("compila"));
        assert!(!d.join("papeis").exists());
    }

    #[test]
    fn remover_embutido_falha() {
        assert!(remover("chuva").unwrap_err().contains("não podem"));
        assert!(remover("../x").is_err());
    }

    #[test]
    fn busca_sem_acento() {
        let mut p = efeito::embutidos().remove(0);
        p.titulo = "Vídeo da Estação".into();
        assert!(casa(&p, "video estacao") && casa(&p, "ESTAÇÃO") && casa(&p, ""));
        assert!(!casa(&p, "neve"));
    }
}
