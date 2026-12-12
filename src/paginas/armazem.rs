//! Uma página por arquivo `<id>.json` e a ordem em `indice.json`.

use super::modelo::Pagina;
use serde::de::DeserializeOwned;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const INDICE: &str = "indice.json";

/// `<arquivo>.bak[-n]`, sem nunca passar por cima de um backup anterior.
fn nome_bak(path: &Path) -> PathBuf {
    let mut base = path.as_os_str().to_owned();
    base.push(".bak");
    let mut bak = PathBuf::from(&base);
    let mut n = 1;
    while bak.exists() {
        let mut s = base.clone();
        s.push(format!("-{n}"));
        bak = s.into();
        n += 1;
    }
    bak
}

/// `Ok(None)`: não existe, ou estava ilegível e foi para `.bak`. Erro de leitura
/// (antivírus segurando o arquivo, por exemplo) não mexe em nada.
fn ler<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice(&bytes) {
        Ok(v) => Ok(Some(v)),
        Err(e) => {
            crate::log(&format!("paginas: {} ilegível ({e}); guardando backup", path.display()));
            std::fs::rename(path, nome_bak(path))?;
            Ok(None)
        }
    }
}

/// Grava por `.tmp` + rename. Um arquivo ilegível no destino vai para `.bak` antes.
fn gravar<T: serde::Serialize + DeserializeOwned>(path: &Path, valor: &T) -> io::Result<()> {
    ler::<T>(path)?;
    let bytes = serde_json::to_vec_pretty(valor)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let escrito = std::fs::File::create(&tmp)
        .and_then(|mut f| {
            f.write_all(&bytes)?;
            f.sync_all() // sem isso, desligar logo depois pode deixar o arquivo vazio
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if escrito.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    escrito
}

/// Lê um arquivo, registrando no log o erro que não der para resolver.
fn abrir<T: DeserializeOwned>(path: &Path) -> Option<T> {
    ler(path).unwrap_or_else(|e| {
        crate::log(&format!("paginas: não consegui ler {} ({e})", path.display()));
        None
    })
}

/// As páginas na ordem do `indice.json`; as que não estão nele vão para o fim.
pub fn listar(dir: &Path) -> Vec<Pagina> {
    let ordem: Vec<String> = abrir(&dir.join(INDICE)).unwrap_or_default();
    let mut paginas: Vec<Pagina> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json") && !p.ends_with(INDICE))
        .filter_map(|path| {
            let mut p: Pagina = abrir(&path)?;
            // o nome do arquivo manda: com outro id dentro, salvar criaria uma segunda página
            p.id = path.file_stem()?.to_str()?.to_string();
            Some(p)
        })
        .collect();
    paginas.sort_by_cached_key(|p| (ordem.iter().position(|id| *id == p.id).unwrap_or(usize::MAX), p.id.clone()));
    paginas
}

pub fn salvar(dir: &Path, p: &Pagina) -> io::Result<()> {
    // sem id viraria `.json`, que `listar` não enxerga
    if p.id.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "página sem id"));
    }
    gravar(&dir.join(format!("{}.json", p.id)), p)
}

pub fn salvar_indice(dir: &Path, ids: &[String]) -> io::Result<()> {
    gravar(&dir.join(INDICE), &ids.to_vec())
}

/// Onde ficam as imagens de uma página de desenho, ao lado do `<id>.json`.
pub fn pasta_imagens(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.imagens"))
}

pub fn pasta() -> PathBuf {
    crate::config::dir().join("paginas")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paginas::modelo::Bloco;

    struct Tmp(PathBuf);

    impl Tmp {
        fn novo() -> Tmp {
            Tmp(std::env::temp_dir().join(format!("ilhota-paginas-{}", crate::conexoes::novo_id())))
        }
        fn nomes(&self) -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn pagina(id: &str, titulo: &str) -> Pagina {
        Pagina { id: id.into(), titulo: titulo.into(), blocos: vec![Bloco { texto: "ação 👍🏽".into(), ..Default::default() }], ..Default::default() }
    }

    fn ids(dir: &Path) -> Vec<String> {
        listar(dir).into_iter().map(|p| p.id).collect()
    }

    #[test]
    fn salva_e_lista_na_ordem_do_indice() {
        let t = Tmp::novo();
        assert!(listar(&t.0).is_empty()); // pasta ainda não existe
        for id in ["a", "b", "c", "d"] {
            salvar(&t.0, &pagina(id, id)).unwrap();
        }
        // "x" está no índice mas não tem arquivo
        salvar_indice(&t.0, &["c".into(), "x".into(), "a".into()]).unwrap();
        assert_eq!(ids(&t.0), ["c", "a", "b", "d"]);
        assert_eq!(listar(&t.0)[0], pagina("c", "c"));
        // regravar substitui, sem sobrar .tmp
        salvar(&t.0, &pagina("a", "novo")).unwrap();
        assert_eq!(listar(&t.0)[1].titulo, "novo");
        assert_eq!(t.nomes(), ["a.json", "b.json", "c.json", "d.json", "indice.json"]);
    }

    #[test]
    fn sem_indice_ainda_lista() {
        let t = Tmp::novo();
        salvar(&t.0, &pagina("b", "B")).unwrap();
        salvar(&t.0, &pagina("a", "A")).unwrap();
        std::fs::write(t.0.join("a.json.tmp"), "lixo").unwrap();
        assert_eq!(ids(&t.0), ["a", "b"]);
    }

    #[test]
    fn corrompido_vira_bak_e_as_outras_abrem() {
        let t = Tmp::novo();
        salvar(&t.0, &pagina("a", "A")).unwrap();
        std::fs::write(t.0.join("b.json"), "{ quebrado").unwrap();
        std::fs::write(t.0.join("indice.json"), "nada").unwrap();
        assert_eq!(ids(&t.0), ["a"]);
        assert_eq!(t.nomes(), ["a.json", "b.json.bak", "indice.json.bak"]);
        // um segundo arquivo ruim não passa por cima do backup, nem ao salvar
        std::fs::write(t.0.join("b.json"), "outro").unwrap();
        salvar(&t.0, &pagina("b", "B")).unwrap();
        assert_eq!(std::fs::read_to_string(t.0.join("b.json.bak")).unwrap(), "{ quebrado");
        assert_eq!(std::fs::read_to_string(t.0.join("b.json.bak-1")).unwrap(), "outro");
        assert_eq!(ids(&t.0), ["a", "b"]);
    }

    #[test]
    fn o_id_e_o_nome_do_arquivo() {
        let t = Tmp::novo();
        salvar(&t.0, &pagina("a", "A")).unwrap();
        std::fs::copy(t.0.join("a.json"), t.0.join("copia.json")).unwrap();
        assert_eq!(ids(&t.0), ["a", "copia"]);
    }

    #[test]
    fn nao_salva_pagina_sem_id() {
        let t = Tmp::novo();
        let erro = salvar(&t.0, &pagina("", "T")).unwrap_err();
        assert_eq!(erro.kind(), std::io::ErrorKind::InvalidInput);
        assert!(!t.0.exists());
    }

    #[test]
    fn pasta_fica_na_config() {
        assert_eq!(pasta(), crate::config::dir().join("paginas"));
    }
}
