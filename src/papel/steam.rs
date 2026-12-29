//! Vídeos do Wallpaper Engine já baixados pela Steam, usados de onde estão. Só leitura na pasta da Steam.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::modelo::{self, Papel, Tipo};

#[derive(Clone, Debug, PartialEq)]
pub struct DaSteam {
    /// Número do item na oficina.
    pub id: String,
    pub titulo: String,
    pub arquivo: Option<PathBuf>,
    pub previa: Option<PathBuf>,
    /// Por que não dá para trazer.
    pub motivo: Option<String>,
}

const CENA: &str = "Cena: ainda não dá para trazer";

/// Itens da oficina do Wallpaper Engine nas bibliotecas dadas. Item com `project.json` ilegível é pulado.
pub fn da_steam(bibliotecas: &[PathBuf]) -> Vec<DaSteam> {
    let (mut vistos, mut saida) = (BTreeSet::new(), Vec::new());
    for lib in bibliotecas {
        // o número do item é único na oficina: também cobre a biblioteca repetida com outra grafia
        for e in fs::read_dir(lib.join("steamapps").join("workshop").join("content").join("431960")).into_iter().flatten().flatten() {
            let Some(id) = e.file_name().to_str().filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).map(str::to_string) else { continue };
            if vistos.contains(&id) {
                continue;
            }
            if let Some(d) = ler_item(&e.path(), id.clone()) {
                vistos.insert(id);
                saida.push(d);
            }
        }
    }
    saida
}

fn ler_item(dir: &Path, id: String) -> Option<DaSteam> {
    let bytes = fs::read(dir.join("project.json")).ok()?;
    let j: Value = serde_json::from_slice(modelo::sem_bom(&bytes)).ok()?;
    let texto = |k: &str| j.get(k).and_then(Value::as_str).unwrap_or("");
    let previa = dentro(dir, texto("preview"));
    let tipo = texto("type").to_ascii_lowercase();
    let (arquivo, motivo) = match tipo.as_str() {
        "video" => match dentro(dir, texto("file")) {
            Some(a) => (Some(a), None),
            None => (None, Some("Arquivo não encontrado")),
        },
        "scene" => (None, Some(CENA)),
        // variação de outro item (só `dependency`): quase sempre de uma cena
        "" if j.get("dependency").is_some() => (None, Some(CENA)),
        _ => (None, Some("Este tipo ainda não dá para trazer")),
    };
    let titulo = Some(texto("title")).filter(|t| !t.is_empty()).unwrap_or(&id).to_string();
    Some(DaSteam { titulo, id, arquivo, previa, motivo: motivo.map(str::to_string) })
}

/// Arquivo existente dentro da pasta do item.
fn dentro(dir: &Path, nome: &str) -> Option<PathBuf> {
    let p = Path::new(nome);
    if nome.contains(':') || !p.components().all(|c| matches!(c, Component::Normal(_))) {
        return None;
    }
    Some(dir.join(p)).filter(|c| !nome.is_empty() && c.is_file())
}

pub fn papel_de(d: &DaSteam) -> Option<Papel> {
    let arquivo = d.arquivo.clone().filter(|_| d.motivo.is_none())?;
    Some(Papel {
        id: format!("steam-{}", d.id),
        titulo: d.titulo.clone(),
        tipo: Tipo::Video,
        arquivo,
        autor: String::new(),
        licenca: String::new(),
        origem: format!("steam:{}", d.id),
        propriedades: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn biblioteca(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ilhota-steam-{}", std::process::id())).join(nome);
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn item(lib: &Path, id: &str, json: &str, arquivos: &[&str]) -> PathBuf {
        let d = lib.join("steamapps/workshop/content/431960").join(id);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("project.json"), json).unwrap();
        for a in arquivos {
            fs::write(d.join(a), b"x").unwrap();
        }
        d
    }

    fn um(nome: &str, json: &str, arquivos: &[&str]) -> (PathBuf, DaSteam) {
        let lib = biblioteca(nome);
        let d = item(&lib, "123", json, arquivos);
        let mut v = da_steam(&[lib]);
        assert_eq!(v.len(), 1);
        (d, v.remove(0))
    }

    #[test]
    fn video_entra() {
        let (d, s) = um("video", "\u{feff}{\"type\":\"video\",\"title\":\"Mar\",\"file\":\"v.mp4\",\"preview\":\"p.jpg\"}", &["v.mp4", "p.jpg"]);
        assert_eq!(s, DaSteam { id: "123".into(), titulo: "Mar".into(), arquivo: Some(d.join("v.mp4")), previa: Some(d.join("p.jpg")), motivo: None });
        let p = papel_de(&s).unwrap();
        assert_eq!((p.id.as_str(), p.origem.as_str()), ("steam-123", "steam:123"));
        // o papel tem de passar pela mesma leitura que os outros
        let destino = biblioteca("papeis").join(&p.id);
        fs::create_dir_all(&destino).unwrap();
        fs::write(destino.join("papel.json"), serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(modelo::ler_papel(&destino).unwrap(), p);
    }

    #[test]
    fn tipo_com_maiuscula() {
        let (_, s) = um("maiuscula", r#"{"type":"Video","file":"v.mp4"}"#, &["v.mp4"]);
        assert_eq!((s.titulo.as_str(), s.motivo), ("123", None));
    }

    #[test]
    fn cena_aparece_com_motivo() {
        let (_, s) = um("cena", r#"{"type":"scene","title":"C","file":"scene.json"}"#, &[]);
        assert_eq!((s.arquivo.as_ref(), s.motivo.as_deref()), (None, Some(CENA)));
        assert!(papel_de(&s).is_none());
        let (_, s) = um("sumido", r#"{"type":"video","file":"v.mp4"}"#, &[]);
        assert_eq!(s.motivo.as_deref(), Some("Arquivo não encontrado"));
    }

    #[test]
    fn variacao_sem_tipo() {
        let (_, s) = um("variacao", r#"{"dependency":"999","title":"V"}"#, &[]);
        assert_eq!(s.motivo.as_deref(), Some(CENA));
        let lib = biblioteca("quebrado");
        item(&lib, "1", "{ isto não é json", &[]);
        item(&lib, "nome", r#"{"type":"video"}"#, &[]);
        assert!(da_steam(&[lib]).is_empty());
    }

    #[test]
    fn biblioteca_repetida_conta_uma_vez() {
        let lib = biblioteca("Repetida");
        item(&lib, "123", r#"{"type":"video","file":"v.mp4"}"#, &["v.mp4"]);
        let outra = PathBuf::from(lib.to_string_lossy().to_lowercase().replace('\\', "/"));
        assert_eq!(da_steam(&[lib.clone(), outra]).len(), 1);
    }

    #[test]
    fn arquivo_fora_da_pasta_recusado() {
        for (i, ruim) in ["../v.mp4", "C:\\\\v.mp4", "\\\\v.mp4", "\\\\\\\\srv\\\\a\\\\v.mp4", "v.mp4:fluxo", ""].iter().enumerate() {
            let lib = biblioteca(&format!("fora{i}"));
            item(&lib, "1", &format!(r#"{{"type":"video","file":"{ruim}","preview":"{ruim}"}}"#), &["v.mp4"]);
            let s = da_steam(&[lib]).remove(0);
            assert_eq!((s.arquivo, s.previa), (None, None), "{ruim}");
            assert!(s.motivo.is_some(), "{ruim}");
        }
    }

    #[test]
    #[ignore]
    fn ao_vivo_lista_a_pasta_da_steam() {
        let lib = PathBuf::from("D:/Steam");
        if !lib.exists() {
            return;
        }
        for s in da_steam(&[lib]) {
            println!("{} {:?} video={} motivo={:?}", s.id, s.titulo, s.arquivo.is_some(), s.motivo);
        }
    }
}
