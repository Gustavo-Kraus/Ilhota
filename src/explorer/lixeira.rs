//! Lixeira pela especificação freedesktop: a da pasta pessoal e, nas outras unidades,
//! `.Trash/UID` ou `.Trash-UID` na raiz delas. As mesmas que o Dolphin usa.

use super::fs::{existe, motivo, renomear};
use super::operacoes::{apagar_um, mover_para, protegido, real, Controle};
use crate::linux::janelas::{caminho_de, uri};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Component, Path, PathBuf};

/// Algo que foi para a Lixeira.
#[derive(Clone, Debug)]
pub struct Lixo {
    pub de: PathBuf,
    /// Onde ficou (`…/files/nome`).
    pub arquivo: PathBuf,
}

pub fn da_casa() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("ilhota-lixeira-teste-{}", std::process::id()));
    }
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| super::fs::casa().unwrap_or_default().join(".local/share")).join("Trash")
}

/// É a lista da Lixeira (que junta as de todas as unidades)?
pub fn e_raiz(p: &Path) -> bool {
    p == da_casa().join("files")
}

/// Caminho da barra de endereço dentro da Lixeira: "Lixeira › pasta".
pub fn migalhas(p: &Path) -> Option<Vec<(String, Option<PathBuf>)>> {
    let base = base_de(p)?.join("files");
    let mut v = vec![("Lixeira".to_string(), Some(da_casa().join("files")))];
    let mut cur = base.clone();
    for c in p.strip_prefix(&base).ok()? {
        cur = cur.join(c);
        v.push((c.to_string_lossy().into_owned(), Some(cur.clone())));
    }
    Some(v)
}

fn uid() -> u32 {
    unsafe { libc::getuid() }
}

/// Pasta nossa de verdade (não um link que outro plantou).
fn pasta_nossa(p: &Path) -> bool {
    p.symlink_metadata().is_ok_and(|m| m.is_dir() && m.uid() == uid())
}

/// Lixeira que já existe na raiz `topo` de uma unidade.
fn no_topo(topo: &Path) -> impl Iterator<Item = PathBuf> {
    let geral = topo.join(".Trash");
    let boa = geral.symlink_metadata().is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0);
    let v = [boa.then(|| geral.join(uid().to_string())), Some(topo.join(format!(".Trash-{}", uid())))];
    v.into_iter().flatten().filter(|p| pasta_nossa(p))
}

/// Todas as Lixeiras que existem agora (a da casa primeiro).
pub fn todas() -> Vec<PathBuf> {
    let mut v = vec![da_casa()];
    if !cfg!(test) {
        for m in super::unidades::montagens().iter().filter(|m| m.local()) {
            v.extend(no_topo(&m.alvo).filter(|p| !v.contains(p)).collect::<Vec<_>>());
        }
    }
    v
}

/// A Lixeira que contém `p` (ou a própria lista dela).
pub fn base_de(p: &Path) -> Option<PathBuf> {
    p.ancestors().filter(|a| a.file_name().is_some_and(|n| n == "files")).filter_map(Path::parent).find(|b| {
        let n = b.file_name().unwrap_or_default().to_string_lossy();
        **b == da_casa() || n == format!(".Trash-{}", uid()) || (n == uid().to_string() && b.parent().is_some_and(|d| d.ends_with(".Trash")))
    }).map(Path::to_path_buf)
}

/// Os caminhos dentro da Lixeira que foram jogados lá (e não algo dentro de uma pasta jogada).
pub fn restauravel(p: &Path) -> bool {
    base_de(p).is_some_and(|b| p.parent() == Some(&b.join("files")))
}

pub fn jogar(p: &Path) -> Result<Lixo, String> {
    let de = real(p)?;
    let m = de.symlink_metadata().map_err(|e| motivo(&e))?;
    protegido(&de)?;
    if base_de(&de).is_some() {
        return Err("já está na Lixeira".into());
    }
    let casa = da_casa();
    if casa.starts_with(&de) {
        return Err("a Lixeira fica dentro dela".into());
    }
    let nega = |e: std::io::Error| format!("esta unidade não aceita Lixeira: {}. Shift+Delete apaga de vez", motivo(&e));
    let nova = |b: &Path| std::fs::DirBuilder::new().recursive(true).mode(0o700).create(b);
    nova(&casa).map_err(nega)?;
    if casa.metadata().is_ok_and(|c| c.dev() == m.dev()) {
        return em(&casa, None, &de);
    }
    // raiz da unidade: sobe enquanto for o mesmo disco
    let topo = de.ancestors().skip(1).take_while(|d| d.symlink_metadata().is_ok_and(|x| x.dev() == m.dev())).last().ok_or("não achei a raiz da unidade")?;
    let geral = topo.join(".Trash");
    if geral.symlink_metadata().is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0) {
        let _ = nova(&geral.join(uid().to_string()));
    }
    if no_topo(topo).next().is_none() {
        nova(&topo.join(format!(".Trash-{}", uid()))).map_err(nega)?;
    }
    let base = no_topo(topo).next().ok_or("a Lixeira desta unidade não é sua. Shift+Delete apaga de vez")?;
    em(&base, Some(topo), &de)
}

/// `topo`: nas outras unidades o caminho guardado é relativo à raiz delas.
fn em(base: &Path, topo: Option<&Path>, de: &Path) -> Result<Lixo, String> {
    let (files, infos) = (base.join("files"), base.join("info"));
    for d in [&files, &infos] {
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(d).map_err(|e| motivo(&e))?;
    }
    let guardado = topo.and_then(|t| de.strip_prefix(t).ok()).unwrap_or(de);
    let t = crate::platform::local_time();
    let texto = format!(
        "[Trash Info]\nPath={}\nDeletionDate={:04}-{:02}-{:02}T{:02}:{:02}:{:02}\n",
        uri(guardado).trim_start_matches("file://"),
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
    let nome = de.file_name().ok_or("sem nome")?;
    for i in 1..10_000 {
        let mut n = nome.to_os_string();
        if i > 1 {
            n.push(format!(".{i}"));
        }
        let mut ni = n.clone();
        ni.push(".trashinfo");
        let (arquivo, info) = (files.join(&n), infos.join(&ni));
        // criar o .trashinfo com exclusividade reserva o nome
        let mut f = match std::fs::File::options().write(true).create_new(true).open(&info) {
            Ok(f) => f,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(motivo(&e)),
        };
        let r = f.write_all(texto.as_bytes()).and_then(|()| renomear(de, &arquivo));
        match r {
            Ok(()) => return Ok(Lixo { de: de.to_path_buf(), arquivo }),
            Err(e) => {
                let _ = std::fs::remove_file(&info);
                if e.kind() != ErrorKind::AlreadyExists {
                    return Err(motivo(&e));
                }
            }
        }
    }
    Err("muitos itens com esse nome na Lixeira".into())
}

fn info_de(arquivo: &Path) -> Result<(PathBuf, PathBuf), String> {
    let base = base_de(arquivo).filter(|_| restauravel(arquivo)).ok_or("só dá para restaurar o item inteiro que foi para a Lixeira")?;
    let mut n = arquivo.file_name().unwrap_or_default().to_os_string();
    n.push(".trashinfo");
    let info = base.join("info").join(n);
    Ok((base, info))
}

/// De onde o item veio.
pub fn origem(arquivo: &Path) -> Result<PathBuf, String> {
    let (base, info) = info_de(arquivo)?;
    let t = std::fs::read_to_string(&info).map_err(|_| "a Lixeira não guardou de onde ele veio")?;
    let p = t.lines().find_map(|l| l.strip_prefix("Path=")).ok_or("a Lixeira não guardou de onde ele veio")?;
    if p.starts_with('/') {
        return caminho_de(&format!("file://{p}")).ok_or("caminho inválido na Lixeira".into());
    }
    let rel = caminho_de(&format!("file:///{p}")).and_then(|p| p.strip_prefix("/").ok().map(Path::to_path_buf)).ok_or("caminho inválido na Lixeira")?;
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Err("caminho inválido na Lixeira".into());
    }
    let topo = base.parent().map(|d| if d.ends_with(".Trash") { d.parent().unwrap_or(d) } else { d }).ok_or("sem raiz")?;
    Ok(topo.join(rel))
}

/// Volta para onde estava; nunca por cima do que existe lá.
pub fn restaurar(arquivo: &Path) -> Result<PathBuf, String> {
    let para = origem(arquivo)?;
    if existe(&para) {
        return Err(format!("já existe outro em {}", para.display()));
    }
    if let Some(d) = para.parent() {
        std::fs::create_dir_all(d).map_err(|e| motivo(&e))?;
    }
    mover_para(arquivo, &para, &Controle::default())?;
    let _ = std::fs::remove_file(info_de(arquivo)?.1);
    Ok(para)
}

/// Apaga de vez um item da Lixeira.
pub fn apagar(arquivo: &Path) -> Result<(), String> {
    apagar_um(arquivo)?;
    if let Ok((_, info)) = info_de(arquivo) {
        let _ = std::fs::remove_file(info);
    }
    Ok(())
}

/// O item saiu da Lixeira por outro caminho (arrastado, recortado): solta a anotação dele.
pub fn esquecer(arquivo: &Path) {
    if let (false, Ok((_, info))) = (existe(arquivo), info_de(arquivo)) {
        let _ = std::fs::remove_file(info);
    }
}

/// Tudo que está em todas as Lixeiras.
pub fn itens() -> Vec<PathBuf> {
    todas().iter().flat_map(|b| std::fs::read_dir(b.join("files")).into_iter().flatten().flatten().map(|e| e.path())).collect()
}

#[cfg(test)]
mod testes {
    use super::super::operacoes::testes::{ler, Temp};
    use super::*;

    #[test]
    fn vai_e_volta_com_nome_dificil() {
        let t = Temp::nova("lixo", false);
        let p = t.com("Área/100% #1 ção.txt", "a");
        let l = jogar(&p).unwrap();
        assert!(!existe(&p) && ler(&l.arquivo) == "a" && restauravel(&l.arquivo));
        // outro com o mesmo nome não pisa no primeiro
        t.com("Área/100% #1 ção.txt", "b");
        let l2 = jogar(&p).unwrap();
        assert_ne!(l.arquivo, l2.arquivo);
        // a pasta sumiu: restaurar recria
        std::fs::remove_dir(p.parent().unwrap()).unwrap();
        assert_eq!(restaurar(&l.arquivo).unwrap(), p);
        assert_eq!(ler(&p), "a");
        // lugar ocupado: recusa, e o item continua na Lixeira
        assert!(restaurar(&l2.arquivo).is_err());
        assert_eq!((ler(&l2.arquivo), ler(&p)), ("b".into(), "a".into()));
        apagar(&l2.arquivo).unwrap();
        assert!(!existe(&l2.arquivo) && !existe(&info_de(&l2.arquivo).unwrap().1) && !existe(&info_de(&l.arquivo).unwrap().1));
    }

    #[test]
    fn em_outra_unidade_guarda_caminho_relativo() {
        let t = Temp::nova("lixo-topo", false);
        let p = t.com("fotos/a b.png", "png");
        let base = t.0.join(format!(".Trash-{}", uid()));
        let l = em(&base, Some(&t.0), &p).unwrap();
        let info = std::fs::read_to_string(base.join("info/a b.png.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=fotos/a%20b.png\nDeletionDate=20"), "{info}");
        assert_eq!(origem(&l.arquivo).unwrap(), p);
        assert_eq!(restaurar(&l.arquivo).unwrap(), p);
        assert_eq!(ler(&p), "png");
        // um .trashinfo maldoso não escapa da unidade
        let l = em(&base, Some(&t.0), &p).unwrap();
        std::fs::write(base.join("info/a b.png.trashinfo"), "[Trash Info]\nPath=../../fora\n").unwrap();
        assert!(restaurar(&l.arquivo).is_err());
    }

    /// Fora do /tmp a Lixeira da casa (aqui, em /tmp) é outra unidade: vai para a raiz do
    /// disco, que não é nossa, e o erro não pode perder o arquivo.
    #[test]
    fn unidade_sem_lixeira_nao_perde() {
        let t = Temp::nova("lixo-disco", true);
        let p = t.com("x.txt", "x");
        match jogar(&p) {
            Ok(l) => assert_eq!(restaurar(&l.arquivo).unwrap(), p),
            Err(e) => assert!(e.contains("Shift+Delete"), "{e}"),
        }
        assert_eq!(ler(&p), "x");
    }
}
