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

/// Onde ficam as apagadas: nunca se apaga de vez sem passar por aqui.
pub fn pasta_lixeira(dir: &Path) -> PathBuf {
    dir.join("lixeira")
}

/// `id`, ou `id-n` se já existe página ou pasta de imagens com esse nome em `dir`.
fn livre(dir: &Path, id: &str) -> String {
    let existe = |s: &str| dir.join(format!("{s}.json")).exists() || pasta_imagens(dir, s).exists();
    let mut novo = id.to_string();
    let mut n = 1;
    while existe(&novo) {
        novo = format!("{id}-{n}");
        n += 1;
    }
    novo
}

/// Move `<de>/<id>.json` e `<id>.imagens/` para `<para>/<novo>.*`; falhando no meio, desfaz.
fn mover(de: &Path, id: &str, para: &Path, novo: &str) -> io::Result<()> {
    std::fs::create_dir_all(para)?;
    let json = (de.join(format!("{id}.json")), para.join(format!("{novo}.json")));
    std::fs::rename(&json.0, &json.1)?;
    let (imgs, imgs_novo) = (pasta_imagens(de, id), pasta_imagens(para, novo));
    if imgs.is_dir() {
        if let Err(e) = std::fs::rename(&imgs, &imgs_novo) {
            let _ = std::fs::rename(&json.1, &json.0);
            return Err(e);
        }
    }
    Ok(())
}

fn id_valido(id: &str) -> io::Result<()> {
    if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "id inválido"));
    }
    Ok(())
}

/// Manda a página (e as imagens) para a lixeira e a tira do índice. Nome repetido na
/// lixeira ganha sufixo (`id-1`).
pub fn apagar(dir: &Path, id: &str) -> io::Result<()> {
    id_valido(id)?;
    let lixeira = pasta_lixeira(dir);
    let novo = livre(&lixeira, id);
    mover(dir, id, &lixeira, &novo)?;
    let ordem: Vec<String> = abrir(&dir.join(INDICE)).unwrap_or_default();
    salvar_indice(dir, &ordem.into_iter().filter(|i| i != id).collect::<Vec<_>>()).inspect_err(|_| {
        // sem o índice a página voltaria na lista e também estaria na lixeira: desfaz
        if let Err(e) = mover(&lixeira, &novo, dir, id) {
            crate::log(&format!("paginas: não consegui tirar da lixeira de volta ({e})"));
        }
    })
}

pub fn listar_lixeira(dir: &Path) -> Vec<Pagina> {
    listar(&pasta_lixeira(dir))
}

/// Tira da lixeira (com outro id se o seu já está em uso) e põe no fim do índice.
/// Devolve o id final.
pub fn restaurar(dir: &Path, id: &str) -> io::Result<String> {
    id_valido(id)?;
    let novo = livre(dir, id);
    mover(&pasta_lixeira(dir), id, dir, &novo)?;
    let mut ordem: Vec<String> = abrir(&dir.join(INDICE)).unwrap_or_default();
    ordem.push(novo.clone());
    salvar_indice(dir, &ordem)?;
    Ok(novo)
}

/// Como `restaurar`, e também as subpáginas (filhas, netas...) que estão na lixeira. Devolve o id
/// final da página. Id trocado (`livre`) leva o `pai` das filhas junto.
pub fn restaurar_com_filhas(dir: &Path, id: &str) -> io::Result<String> {
    let lixeira = listar_lixeira(dir);
    let filhas = super::blocos_ui::descendentes(&lixeira, id);
    let novo = restaurar(dir, id)?;
    let mut ids = vec![(id.to_string(), novo.clone())];
    for f in filhas {
        match restaurar(dir, &f) {
            Ok(n) => ids.push((f, n)),
            Err(e) => crate::log(&format!("paginas: não consegui restaurar a subpágina {f} ({e})")),
        }
    }
    for (_, nf) in &ids {
        let caminho = dir.join(format!("{nf}.json"));
        let Some(mut p) = abrir::<Pagina>(&caminho) else { continue };
        if let Some((_, n)) = ids.iter().find(|(velho, n)| velho != n && p.pai.as_deref() == Some(velho.as_str())) {
            p.pai = Some(n.clone());
            gravar(&caminho, &p)?;
        }
    }
    Ok(novo)
}

/// A única função que apaga de vez (a tela pede confirmação antes).
pub fn esvaziar_item(dir: &Path, id: &str) -> io::Result<()> {
    id_valido(id)?;
    let lixeira = pasta_lixeira(dir);
    std::fs::remove_file(lixeira.join(format!("{id}.json")))?;
    let imgs = pasta_imagens(&lixeira, id);
    if imgs.is_dir() {
        std::fs::remove_dir_all(imgs)?;
    }
    Ok(())
}

/// Grava uma cópia de `orig` com id novo (e as imagens copiadas). A ordem no índice é de quem chama.
pub fn duplicar(dir: &Path, orig: &Pagina, titulo: String) -> io::Result<Pagina> {
    let copia = Pagina { id: livre(dir, &crate::conexoes::novo_id()), titulo, ..orig.clone() };
    let origem = pasta_imagens(dir, &orig.id);
    if origem.is_dir() {
        let destino = pasta_imagens(dir, &copia.id);
        std::fs::create_dir_all(&destino)?;
        for e in std::fs::read_dir(origem)?.flatten().filter(|e| e.path().is_file()) {
            std::fs::copy(e.path(), destino.join(e.file_name()))?;
        }
    }
    salvar(dir, &copia)?;
    Ok(copia)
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
    fn apagar_vai_para_a_lixeira_e_volta() {
        let t = Tmp::novo();
        for id in ["a", "b", "c"] {
            salvar(&t.0, &pagina(id, id)).unwrap();
        }
        salvar_indice(&t.0, &["c".into(), "a".into(), "b".into()]).unwrap();
        std::fs::create_dir_all(pasta_imagens(&t.0, "a")).unwrap();
        std::fs::write(pasta_imagens(&t.0, "a").join("x.png"), "img").unwrap();
        apagar(&t.0, "a").unwrap();
        assert_eq!(ids(&t.0), ["c", "b"]);
        assert!(!pasta_imagens(&t.0, "a").exists());
        assert_eq!(listar_lixeira(&t.0), [pagina("a", "a")]);
        assert_eq!(std::fs::read_to_string(pasta_imagens(&pasta_lixeira(&t.0), "a").join("x.png")).unwrap(), "img");
        // a lixeira não aparece como página
        assert_eq!(t.nomes(), ["b.json", "c.json", "indice.json", "lixeira"]);
        assert_eq!(restaurar(&t.0, "a").unwrap(), "a");
        assert_eq!(ids(&t.0), ["c", "b", "a"]);
        assert!(listar_lixeira(&t.0).is_empty());
        assert_eq!(std::fs::read_to_string(pasta_imagens(&t.0, "a").join("x.png")).unwrap(), "img");
        // página que nunca foi gravada: erro, nada some
        assert!(apagar(&t.0, "zzz").is_err());
        assert_eq!(ids(&t.0), ["c", "b", "a"]);
    }

    #[test]
    fn nome_repetido_na_lixeira_ganha_sufixo() {
        let t = Tmp::novo();
        for vez in ["um", "dois", "tres"] {
            salvar(&t.0, &pagina("a", vez)).unwrap();
            apagar(&t.0, "a").unwrap();
        }
        let l = listar_lixeira(&t.0);
        assert_eq!(l.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["a", "a-1", "a-2"]);
        assert_eq!(l.iter().map(|p| p.titulo.as_str()).collect::<Vec<_>>(), ["um", "dois", "tres"]);
        // restaurar com o id já em uso também ganha sufixo
        salvar(&t.0, &pagina("a", "viva")).unwrap();
        assert_eq!(restaurar(&t.0, "a").unwrap(), "a-1");
        assert_eq!(ids(&t.0), ["a-1", "a"]); // só a restaurada está no índice
        assert_eq!(listar(&t.0)[0].titulo, "um");
    }

    #[test]
    fn esvaziar_item_so_apaga_aquele() {
        let t = Tmp::novo();
        for id in ["a", "b"] {
            salvar(&t.0, &pagina(id, id)).unwrap();
            std::fs::create_dir_all(pasta_imagens(&t.0, id)).unwrap();
            apagar(&t.0, id).unwrap();
        }
        esvaziar_item(&t.0, "a").unwrap();
        let lix = pasta_lixeira(&t.0);
        assert_eq!(listar_lixeira(&t.0), [pagina("b", "b")]);
        assert!(!pasta_imagens(&lix, "a").exists() && pasta_imagens(&lix, "b").is_dir());
        // id com caminho nunca sai da lixeira
        assert!(esvaziar_item(&t.0, "..\\b").is_err());
        assert!(restaurar(&t.0, "../x").is_err());
    }

    #[test]
    fn duplicar_copia_imagens() {
        let t = Tmp::novo();
        salvar(&t.0, &pagina("a", "A")).unwrap();
        std::fs::create_dir_all(pasta_imagens(&t.0, "a")).unwrap();
        std::fs::write(pasta_imagens(&t.0, "a").join("x.png"), "img").unwrap();
        let c = duplicar(&t.0, &pagina("a", "A"), "A (cópia)".into()).unwrap();
        assert_ne!(c.id, "a");
        assert_eq!(listar(&t.0).len(), 2);
        assert_eq!(std::fs::read_to_string(pasta_imagens(&t.0, &c.id).join("x.png")).unwrap(), "img");
        assert!(pasta_imagens(&t.0, "a").join("x.png").is_file());
    }

    #[test]
    fn pasta_fica_na_config() {
        assert_eq!(pasta(), crate::config::dir().join("paginas"));
    }

    #[test]
    fn restaurar_traz_as_subpaginas_e_acerta_o_pai_se_o_id_mudou() {
        let t = Tmp::novo();
        let filha = |id: &str, pai: &str| Pagina { pai: Some(pai.into()), ..pagina(id, id) };
        for p in [pagina("a", "a"), filha("b", "a"), filha("c", "b"), pagina("z", "z")] {
            salvar(&t.0, &p).unwrap();
        }
        for id in ["c", "b", "a"] {
            apagar(&t.0, id).unwrap();
        }
        assert_eq!(ids(&t.0), ["z"]);
        assert_eq!(listar_lixeira(&t.0).len(), 3);
        // outra página tomou o id "a": a restaurada vira "a-1" e a filha direta acompanha
        salvar(&t.0, &pagina("a", "nova")).unwrap();
        assert_eq!(restaurar_com_filhas(&t.0, "a").unwrap(), "a-1");
        let l = listar(&t.0);
        let por = |id: &str| l.iter().find(|p| p.id == id).unwrap().pai.clone();
        assert_eq!((por("b").as_deref(), por("c").as_deref()), (Some("a-1"), Some("b")));
        assert!(listar_lixeira(&t.0).is_empty());
        // só a filha na lixeira: restaurar não puxa o pai nem as irmãs
        apagar(&t.0, "c").unwrap();
        assert_eq!(restaurar_com_filhas(&t.0, "c").unwrap(), "c");
        assert_eq!(ids(&t.0).len(), 5);
    }

    #[test]
    fn apagar_volta_tudo_se_o_indice_falhar() {
        let dir = std::env::temp_dir().join(format!("ilhota-paginas-indice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        salvar(&dir, &Pagina { id: "a".into(), ..Default::default() }).unwrap();
        std::fs::create_dir_all(pasta_imagens(&dir, "a")).unwrap();
        std::fs::create_dir(dir.join("indice.json.tmp")).unwrap();
        assert!(apagar(&dir, "a").is_err());
        assert!(dir.join("a.json").is_file() && pasta_imagens(&dir, "a").is_dir());
        assert!(listar_lixeira(&dir).is_empty() && !pasta_imagens(&pasta_lixeira(&dir), "a").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
