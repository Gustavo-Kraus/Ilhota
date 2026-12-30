//! Copiar, mover e apagar no Linux, sem nunca perder o original: a cópia nasce com um
//! nome temporário ao lado do destino e só ganha o nome final quando termina; ao mover
//! entre unidades a origem só sai depois que tudo está gravado no disco; "Substituir"
//! manda o antigo para a Lixeira. Links simbólicos são tratados como links, nunca seguidos.

use super::fs::{casa, existe, motivo, renomear};
use super::lixeira::{self, Lixo};
use std::fs::{File, Metadata};
use std::io::{Error, ErrorKind};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};

/// Copia em pedaços deste tamanho: entre um e outro dá para cancelar e mostrar o progresso.
const PEDACO: u64 = 16 << 20;
const PARTE: &str = ".ilhota-parte-";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Escolha {
    Substituir,
    Ambos,
    Pular,
    Cancelar,
}

/// Já existe algo com esse nome no destino.
#[derive(Clone, Debug)]
pub struct Colisao {
    pub origem: PathBuf,
    pub destino: PathBuf,
}

#[derive(Default)]
struct Conversa {
    aberta: Option<Colisao>,
    resposta: Option<Escolha>,
    sempre: Option<Escolha>,
}

/// Andamento de uma operação, dividido entre a thread dela e a janela.
#[derive(Default)]
pub struct Controle {
    pub cancelar: AtomicBool,
    pub feito: AtomicU64,
    /// Bytes a copiar; 0 = ainda não se sabe (ou nada a copiar).
    pub total: AtomicU64,
    pub item: AtomicUsize,
    pub itens: AtomicUsize,
    conversa: Mutex<Conversa>,
    respondeu: Condvar,
}

impl Controle {
    pub fn cancelado(&self) -> bool {
        self.cancelar.load(Relaxed)
    }

    pub fn cancelar(&self) {
        self.cancelar.store(true, Relaxed);
        // com a trava na mão: a thread não pode dormir entre conferir e esperar
        let _g = self.conversa.lock().unwrap();
        self.respondeu.notify_all();
    }

    /// Pergunta em aberto, para a janela mostrar.
    pub fn colisao(&self) -> Option<Colisao> {
        self.conversa.lock().unwrap().aberta.clone()
    }

    pub fn responder(&self, e: Escolha, sempre: bool) {
        let mut g = self.conversa.lock().unwrap();
        g.aberta = None;
        g.resposta = Some(e);
        if sempre {
            g.sempre = Some(e);
        }
        self.respondeu.notify_all();
    }

    /// Na thread da operação: espera a resposta da janela.
    pub fn perguntar(&self, c: Colisao, avisa: &dyn Fn()) -> Escolha {
        let mut g = self.conversa.lock().unwrap();
        if let Some(e) = g.sempre {
            return e;
        }
        g.resposta = None;
        g.aberta = Some(c);
        avisa();
        loop {
            if self.cancelado() {
                g.aberta = None;
                return Escolha::Cancelar;
            }
            if let Some(e) = g.resposta.take() {
                return e;
            }
            g = self.respondeu.wait(g).unwrap();
        }
    }
}

#[derive(Default, Debug)]
pub struct Resultado {
    /// (onde está agora, onde estava)
    pub movidos: Vec<(PathBuf, PathBuf)>,
    pub criados: Vec<PathBuf>,
    pub lixo: Vec<Lixo>,
    /// Origens atendidas (a cesta tira só essas).
    pub origens: Vec<PathBuf>,
    pub apagados: usize,
    pub erros: Vec<String>,
    pub cancelado: bool,
}

fn nome(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.display().to_string())
}

/// Caminho com a pasta resolvida, mas sem seguir o último nome (ele pode ser um link).
pub fn real(p: &Path) -> Result<PathBuf, String> {
    let n = p.file_name().ok_or("não dá para mexer na raiz")?;
    Ok(p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new(".")).canonicalize().map_err(|e| motivo(&e))?.join(n))
}

/// Nome livre: "foto.jpg" → "foto (2).jpg".
pub fn livre(p: &Path, dir: bool) -> PathBuf {
    let n = nome(p);
    let corte = if dir { n.len() } else { n.rfind('.').filter(|i| *i > 0).unwrap_or(n.len()) };
    // "fotos.tar.gz" → "fotos (2).tar.gz"
    let corte = n[..corte].strip_suffix(".tar").filter(|b| !b.is_empty()).map_or(corte, str::len);
    (2..).map(|i| p.with_file_name(format!("{} ({i}){}", &n[..corte], &n[corte..]))).find(|c| !existe(c)).unwrap()
}

/// Coisas que nenhuma operação pode levar embora: raiz, pasta pessoal (e o que a contém) e
/// pastas com outra unidade montada dentro.
pub fn protegido(p: &Path) -> Result<(), String> {
    if casa().and_then(|c| c.canonicalize().ok()).is_some_and(|c| c.starts_with(p)) {
        return Err("é a sua pasta pessoal ou contém ela".into());
    }
    if super::unidades::montagens().iter().any(|m| m.alvo.starts_with(p)) {
        return Err("tem uma unidade montada ali; desmonte antes".into());
    }
    Ok(())
}

/// Bytes de tudo que há em `p`, sem seguir links.
fn medir(p: &Path, c: &Controle) -> u64 {
    let (mut fila, mut n) = (vec![p.to_path_buf()], 0);
    while let Some(d) = fila.pop() {
        let Ok(m) = d.symlink_metadata() else { continue };
        if m.is_dir() && !c.cancelado() {
            fila.extend(std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()));
        } else if m.is_file() {
            n += m.len();
        }
    }
    n
}

pub fn transferir(itens: &[PathBuf], dest: &Path, mover: bool, c: &Controle, perguntar: &mut dyn FnMut(Colisao) -> Escolha) -> Resultado {
    let mut r = Resultado::default();
    let real_dest = match dest.canonicalize() {
        Ok(d) if d.is_dir() => d,
        Ok(_) => {
            r.erros.push(format!("{} não é uma pasta", dest.display()));
            return r;
        }
        Err(e) => {
            r.erros.push(format!("{}: {}", dest.display(), motivo(&e)));
            return r;
        }
    };
    c.itens.store(itens.len(), Relaxed);
    if !mover {
        c.total.store(itens.iter().map(|p| medir(p, c)).sum(), Relaxed);
    }
    for (i, p) in itens.iter().enumerate() {
        if c.cancelado() {
            break;
        }
        c.item.store(i + 1, Relaxed);
        if let Err(e) = um(p, dest, &real_dest, mover, c, perguntar, &mut r) {
            if !c.cancelado() {
                r.erros.push(format!("{}: {e}", nome(p)));
            }
        }
    }
    r.cancelado = c.cancelado();
    r
}

fn um(origem: &Path, dest: &Path, real_dest: &Path, mover: bool, c: &Controle, perguntar: &mut dyn FnMut(Colisao) -> Escolha, r: &mut Resultado) -> Result<(), String> {
    let m = origem.symlink_metadata().map_err(|e| motivo(&e))?;
    let de = real(origem)?;
    if m.is_dir() && real_dest.starts_with(&de) {
        return Err("o destino fica dentro da própria pasta".into());
    }
    if mover {
        protegido(&de)?;
    }
    let n = de.file_name().unwrap_or_default();
    let mut alvo = dest.join(n);
    let mut substituir = false;
    if de.parent() == Some(real_dest) {
        if mover {
            return Ok(()); // já está lá
        }
        alvo = livre(&alvo, m.is_dir());
    } else if let Ok(la) = alvo.symlink_metadata() {
        match perguntar(Colisao { origem: origem.to_path_buf(), destino: alvo.clone() }) {
            Escolha::Pular => return Ok(()),
            Escolha::Cancelar => {
                c.cancelar.store(true, Relaxed);
                return Ok(());
            }
            Escolha::Ambos => alvo = livre(&alvo, m.is_dir()),
            Escolha::Substituir => {
                if (la.dev(), la.ino()) == (m.dev(), m.ino()) {
                    return Err("a origem e o destino são o mesmo arquivo".into());
                }
                if de.starts_with(real_dest.join(n)) {
                    return Err("o item está dentro da pasta que seria substituída".into());
                }
                substituir = true;
            }
        }
    }
    if mover {
        let velho = if substituir { Some(guardar(&alvo)?) } else { None };
        match renomear(&de, &alvo) {
            Ok(()) => {
                r.lixo.extend(velho);
                r.movidos.push((alvo, origem.to_path_buf()));
                r.origens.push(origem.to_path_buf());
                return Ok(());
            }
            Err(e) => {
                if let Some(v) = velho {
                    devolver(&v)?;
                }
                if e.raw_os_error() != Some(libc::EXDEV) {
                    return Err(motivo(&e));
                }
            }
        }
        // outra unidade: copia, grava e só então tira a origem
        c.total.fetch_add(medir(&de, c), Relaxed);
    }
    let (apagou, lixo, erros) = copiar_para(&de, &m, &mut alvo, substituir, mover, c)?;
    r.lixo.extend(lixo);
    r.erros.extend(erros);
    r.origens.push(origem.to_path_buf());
    match apagou {
        Some(Ok(())) => r.movidos.push((alvo, origem.to_path_buf())),
        // a cópia ficou inteira; o que não saiu da origem continua lá
        Some(Err(e)) => r.erros.push(format!("{}: copiado, mas a origem não saiu ({e})", nome(origem))),
        None => r.criados.push(alvo),
    }
    Ok(())
}

fn guardar(alvo: &Path) -> Result<Lixo, String> {
    lixeira::jogar(alvo).map_err(|e| format!("não substituí: o antigo não foi para a Lixeira ({e})"))
}

fn devolver(v: &Lixo) -> Result<(), String> {
    lixeira::restaurar(&v.arquivo).map(drop).map_err(|e| format!("o antigo ficou na Lixeira ({e})"))
}

/// Move para o caminho exato (desfazer, restaurar): nunca por cima do que existe.
pub fn mover_para(de: &Path, alvo: &Path, c: &Controle) -> Result<(), String> {
    let m = de.symlink_metadata().map_err(|e| motivo(&e))?;
    match renomear(de, alvo) {
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {}
        r => return r.map_err(|e| motivo(&e)),
    }
    let mut fim = alvo.to_path_buf();
    match copiar_para(de, &m, &mut fim, false, true, c)?.0 {
        Some(Err(e)) => Err(format!("copiado, mas a origem não saiu ({e})")),
        _ if fim != alvo => Err(format!("o nome já existia; ficou em \"{}\"", nome(&fim))),
        _ => Ok(()),
    }
}

type Copiado = (Option<Result<(), String>>, Option<Lixo>, Vec<String>);

/// Copia com nome temporário e troca pelo final. Devolve como foi tirar a origem (se
/// `mover`), o que foi substituído e os itens de dentro que não deram (só ao copiar).
fn copiar_para(de: &Path, m: &Metadata, alvo: &mut PathBuf, substituir: bool, mover: bool, c: &Controle) -> Result<Copiado, String> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let temp = alvo.with_file_name(format!("{PARTE}{}-{}", std::process::id(), SEQ.fetch_add(1, Relaxed)));
    let mut cop = Copia { c, mover, lista: Vec::new(), erros: Vec::new(), fatal: false };
    let r = cop.copiar(de, &temp, m).and_then(|()| match cop.erros.first() {
        Some(e) if mover => Err(e.clone()), // mover é tudo ou nada
        _ if c.cancelado() => Err("cancelado".into()),
        _ => Ok(()),
    });
    let r = r.and_then(|()| if mover { gravar(&temp) } else { Ok(()) });
    let lixo = r.and_then(|()| if substituir { guardar(alvo).map(Some) } else { Ok(None) });
    let lixo = lixo.inspect_err(|_| limpar(&temp))?;
    let mut r = renomear(&temp, alvo);
    if r.as_ref().is_err_and(|e| e.kind() == ErrorKind::AlreadyExists) {
        // alguém criou o mesmo nome enquanto copiava
        *alvo = livre(alvo, m.is_dir());
        r = renomear(&temp, alvo);
    }
    if let Err(e) = r {
        limpar(&temp);
        if let Some(v) = &lixo {
            devolver(v)?;
        }
        return Err(motivo(&e));
    }
    Ok((mover.then(|| tirar(&cop.lista)), lixo, cop.erros))
}

/// Garante no disco o que acabou de ser copiado (a origem vai ser apagada).
fn gravar(p: &Path) -> Result<(), String> {
    let f = File::open(p.parent().unwrap_or(p)).map_err(|e| motivo(&e))?;
    match unsafe { libc::syncfs(f.as_raw_fd()) } {
        0 => Ok(()),
        _ => Err(motivo(&Error::last_os_error())),
    }
}

/// Apaga um temporário nosso (pasta copiada pode ter ficado só de leitura).
fn limpar(p: &Path) {
    let Ok(m) = p.symlink_metadata() else { return };
    if !m.is_dir() {
        let _ = std::fs::remove_file(p);
        return;
    }
    let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
    for e in std::fs::read_dir(p).into_iter().flatten().flatten() {
        limpar(&e.path());
    }
    let _ = std::fs::remove_dir(p);
}

struct Origem {
    caminho: PathBuf,
    pasta: bool,
    marca: (u64, i64, i64),
}

fn marca(m: &Metadata) -> (u64, i64, i64) {
    (m.len(), m.mtime(), m.mtime_nsec())
}

/// Tira da origem só o que foi copiado e não mudou desde então; pasta que ganhou
/// arquivo novo no meio fica (o `remove_dir` recusa).
fn tirar(lista: &[Origem]) -> Result<(), String> {
    let mut erro = None;
    for o in lista {
        let r = if o.pasta {
            std::fs::remove_dir(&o.caminho)
        } else if o.caminho.symlink_metadata().is_ok_and(|m| marca(&m) != o.marca) {
            Err(Error::other("mudou durante a cópia"))
        } else {
            std::fs::remove_file(&o.caminho)
        };
        if let Err(e) = r {
            erro.get_or_insert(format!("{}: {}", nome(&o.caminho), motivo(&e)));
        }
    }
    erro.map_or(Ok(()), Err)
}

struct Copia<'a> {
    c: &'a Controle,
    mover: bool,
    /// O que já foi copiado, os de dentro antes da pasta.
    lista: Vec<Origem>,
    erros: Vec<String>,
    /// Disco cheio e afins: não adianta tentar os outros.
    fatal: bool,
}

impl Copia<'_> {
    fn erro(&mut self, e: Error) -> String {
        self.fatal |= matches!(e.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT | libc::EROFS | libc::EIO | libc::ENODEV));
        motivo(&e)
    }

    fn copiar(&mut self, de: &Path, para: &Path, m: &Metadata) -> Result<(), String> {
        if self.c.cancelado() {
            return Err("cancelado".into());
        }
        let t = m.file_type();
        if t.is_symlink() {
            std::fs::read_link(de).and_then(|l| std::os::unix::fs::symlink(l, para)).map_err(|e| self.erro(e))?;
        } else if t.is_dir() {
            self.pasta(de, para, m)?;
        } else if t.is_file() {
            self.arquivo(de, para).map_err(|e| self.erro(e))?;
        } else {
            return Err("não é um arquivo comum (soquete, dispositivo...)".into());
        }
        self.lista.push(Origem { caminho: de.to_path_buf(), pasta: t.is_dir(), marca: marca(m) });
        Ok(())
    }

    fn pasta(&mut self, de: &Path, para: &Path, m: &Metadata) -> Result<(), String> {
        let filhos: Vec<PathBuf> = std::fs::read_dir(de).and_then(|r| r.map(|e| e.map(|e| e.path())).collect()).map_err(|e| self.erro(e))?;
        std::fs::DirBuilder::new().mode(0o700).create(para).map_err(|e| self.erro(e))?;
        for f in filhos {
            let r = f.symlink_metadata().map_err(|e| motivo(&e)).and_then(|mf| self.copiar(&f, &para.join(f.file_name().unwrap_or_default()), &mf));
            if let Err(e) = r {
                if self.fatal || self.c.cancelado() {
                    return Err(e);
                }
                self.erros.push(format!("{}: {e}", f.display()));
            }
        }
        if let (Ok(a), Ok(b)) = (File::open(de), File::open(para)) {
            self.atributos(&a, &b, m);
        }
        Ok(())
    }

    fn arquivo(&mut self, de: &Path, para: &Path) -> std::io::Result<()> {
        // sem seguir link nem travar num cano que apareceu no lugar do arquivo
        let a = File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(de)?;
        let m = a.metadata()?;
        let mut b = File::options().write(true).create_new(true).mode(0o600).open(para)?;
        let r = loop {
            if self.c.cancelado() {
                break Err(Error::other("cancelado"));
            }
            // o std usa copy_file_range: no btrfs/xfs vira reflink, sem gastar disco
            match std::io::copy(&mut std::io::Read::take(&a, PEDACO), &mut b) {
                Ok(0) => break Ok(()),
                Ok(n) => drop(self.c.feito.fetch_add(n, Relaxed)),
                Err(e) => break Err(e),
            }
        };
        let r = r.and_then(|()| if self.mover && marca(&a.metadata()?) != marca(&m) { Err(Error::other("mudou durante a cópia")) } else { Ok(()) });
        match r {
            Ok(()) => self.atributos(&a, &b, &m),
            Err(_) => drop(std::fs::remove_file(para)),
        }
        r
    }

    /// Datas, permissões e atributos `user.*` (etiquetas do Dolphin). O que o destino não
    /// aceita (FAT) fica sem.
    fn atributos(&self, a: &File, b: &File, m: &Metadata) {
        xattrs(a, b);
        let modo = m.mode() & if self.mover { 0o7777 } else { 0o777 };
        let _ = b.set_permissions(std::fs::Permissions::from_mode(modo));
        let mut t = std::fs::FileTimes::new();
        if let Ok(d) = m.modified() {
            t = t.set_modified(d);
        }
        if let Ok(d) = m.accessed() {
            t = t.set_accessed(d);
        }
        let _ = b.set_times(t);
    }
}

fn xattrs(a: &File, b: &File) {
    let mut nomes = vec![0u8; 4096];
    let n = unsafe { libc::flistxattr(a.as_raw_fd(), nomes.as_mut_ptr().cast(), nomes.len()) };
    if n <= 0 {
        return;
    }
    let mut v = vec![0u8; 65536];
    for k in nomes[..n as usize].split_inclusive(|c| *c == 0).filter(|k| k.starts_with(b"user.")) {
        // `k` já termina em 0, como o C pede
        unsafe {
            let t = libc::fgetxattr(a.as_raw_fd(), k.as_ptr().cast(), v.as_mut_ptr().cast(), v.len());
            if t >= 0 {
                libc::fsetxattr(b.as_raw_fd(), k.as_ptr().cast(), v.as_ptr().cast(), t as usize, 0);
            }
        }
    }
}

/// Apaga de vez (sem Lixeira). Link: só o link.
pub fn apagar(itens: &[PathBuf], c: &Controle) -> Resultado {
    let mut r = Resultado::default();
    c.itens.store(itens.len(), Relaxed);
    for (i, p) in itens.iter().enumerate() {
        if c.cancelado() {
            break;
        }
        c.item.store(i + 1, Relaxed);
        match apagar_um(p) {
            Ok(()) => r.apagados += 1,
            Err(e) => r.erros.push(format!("{}: {e}", nome(p))),
        }
    }
    r.cancelado = c.cancelado();
    r
}

pub fn apagar_um(p: &Path) -> Result<(), String> {
    let de = real(p)?;
    protegido(&de)?;
    let m = de.symlink_metadata().map_err(|e| motivo(&e))?;
    if m.is_dir() { std::fs::remove_dir_all(&de) } else { std::fs::remove_file(&de) }.map_err(|e| motivo(&e))
}

#[cfg(test)]
pub mod testes {
    use super::*;
    use std::os::unix::fs::symlink;

    /// Pasta só deste teste; some no fim. `disco`: fora do /tmp (outra unidade nesta máquina).
    pub struct Temp(pub PathBuf);
    impl Temp {
        pub fn nova(n: &str, disco: bool) -> Temp {
            let base = if disco { PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target") } else { std::env::temp_dir() };
            let p = base.join(format!("ilhota-op-{n}-{}", std::process::id()));
            limpar(&p);
            std::fs::create_dir_all(&p).unwrap();
            Temp(p.canonicalize().unwrap())
        }
        pub fn com(&self, n: &str, t: &str) -> PathBuf {
            let p = self.0.join(n);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, t).unwrap();
            p
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            limpar(&self.0);
        }
    }

    pub fn ler(p: impl AsRef<Path>) -> String {
        std::fs::read_to_string(p.as_ref()).unwrap_or_else(|e| panic!("{}: {e}", p.as_ref().display()))
    }

    fn nunca(c: Colisao) -> Escolha {
        panic!("perguntou por {c:?}")
    }

    fn sem_restos(p: &Path) {
        assert!(!std::fs::read_dir(p).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(PARTE)), "sobrou temporário em {}", p.display());
    }

    /// Dois lugares em unidades diferentes; sem isso o teste não prova nada e avisa.
    fn duas_unidades(n: &str) -> Option<(Temp, Temp)> {
        let (a, b) = (Temp::nova(&format!("{n}-a"), false), Temp::nova(&format!("{n}-b"), true));
        if a.0.metadata().unwrap().dev() == b.0.metadata().unwrap().dev() {
            eprintln!("/tmp e target na mesma unidade: teste entre unidades pulado");
            return None;
        }
        Some((a, b))
    }

    #[test]
    fn mover_entre_unidades_leva_tudo() {
        let Some((a, b)) = duas_unidades("mv") else { return };
        a.com("p/sub/x.txt", "x");
        a.com("p/exec.sh", "#!");
        std::fs::set_permissions(a.0.join("p/exec.sh"), std::fs::Permissions::from_mode(0o750)).unwrap();
        let fora = a.com("fora/dado.txt", "importante");
        symlink(&fora, a.0.join("p/atalho")).unwrap();
        symlink(a.0.join("fora"), a.0.join("p/pasta-link")).unwrap();
        symlink("nada", a.0.join("p/quebrado")).unwrap();
        let so_leitura = a.0.join("p/sub");
        let data = std::fs::metadata(a.0.join("p/sub/x.txt")).unwrap().modified().unwrap();
        let r = transferir(&[a.0.join("p")], &b.0, true, &Controle::default(), &mut nunca);
        assert!(r.erros.is_empty(), "{:?}", r.erros);
        assert_eq!(r.movidos, [(b.0.join("p"), a.0.join("p"))]);
        assert!(!existe(&a.0.join("p")) && !existe(&so_leitura));
        assert_eq!(ler(b.0.join("p/sub/x.txt")), "x");
        assert_eq!(std::fs::metadata(b.0.join("p/sub/x.txt")).unwrap().modified().unwrap(), data);
        assert_eq!(std::fs::metadata(b.0.join("p/exec.sh")).unwrap().mode() & 0o777, 0o750);
        // os links foram como links; os alvos continuam onde estavam
        assert_eq!(std::fs::read_link(b.0.join("p/atalho")).unwrap(), fora);
        assert_eq!(std::fs::read_link(b.0.join("p/quebrado")).unwrap(), Path::new("nada"));
        assert!(b.0.join("p/pasta-link").symlink_metadata().unwrap().is_symlink());
        assert_eq!(ler(&fora), "importante");
        sem_restos(&b.0);
    }

    #[test]
    fn mover_com_item_ilegivel_nao_apaga_nada() {
        let Some((a, b)) = duas_unidades("ilegivel") else { return };
        a.com("p/bom.txt", "bom");
        let ruim = a.com("p/ruim.txt", "ruim");
        std::fs::set_permissions(&ruim, std::fs::Permissions::from_mode(0)).unwrap();
        if File::open(&ruim).is_ok() {
            return; // rodando como root
        }
        let r = transferir(&[a.0.join("p")], &b.0, true, &Controle::default(), &mut nunca);
        assert_eq!(r.erros.len(), 1);
        assert_eq!(ler(a.0.join("p/bom.txt")), "bom");
        assert!(existe(&ruim) && !existe(&b.0.join("p")));
        sem_restos(&b.0);
        // copiar leva o que dá e conta o que faltou
        let r = transferir(&[a.0.join("p")], &b.0, false, &Controle::default(), &mut nunca);
        assert_eq!((r.erros.len(), r.criados.len()), (1, 1));
        assert_eq!(ler(b.0.join("p/bom.txt")), "bom");
    }

    #[test]
    fn cancelar_no_meio_deixa_o_original() {
        let Some((a, b)) = duas_unidades("cancela") else { return };
        let g = a.0.join("p/grande.bin");
        a.com("p/a.txt", "a");
        File::create(&g).unwrap().set_len(400 << 20).unwrap();
        let c = std::sync::Arc::new(Controle::default());
        let c2 = c.clone();
        let t = std::thread::spawn(move || {
            while c2.feito.load(Relaxed) < PEDACO {
                std::thread::yield_now();
            }
            c2.cancelar();
        });
        let r = transferir(&[a.0.join("p")], &b.0, true, &c, &mut nunca);
        t.join().unwrap();
        assert!(r.cancelado && r.movidos.is_empty() && r.erros.is_empty(), "{r:?}");
        assert_eq!(g.metadata().unwrap().len(), 400 << 20);
        assert_eq!(ler(a.0.join("p/a.txt")), "a");
        assert!(!existe(&b.0.join("p")));
        sem_restos(&b.0);
    }

    #[test]
    fn origem_que_mudou_nao_e_apagada() {
        let a = Temp::nova("mudou", false);
        let p = a.com("p/x.txt", "velho");
        let m = p.symlink_metadata().unwrap();
        let lista = [Origem { caminho: p.clone(), pasta: false, marca: marca(&m) }, Origem { caminho: a.0.join("p"), pasta: true, marca: marca(&m) }];
        std::fs::write(&p, "novo conteúdo").unwrap();
        assert!(tirar(&lista).is_err());
        assert_eq!(ler(&p), "novo conteúdo");
    }

    #[test]
    fn colisao_pergunta_e_nunca_perde_o_antigo() {
        for disco in [false, true] {
            let (a, b) = (Temp::nova("col-a", disco), Temp::nova("col-b", false)); // o destino precisa ter Lixeira
            for mover in [false, true] {
                let o = a.com("foto.tar.gz", "nova");
                b.com("foto.tar.gz", "antiga");
                let mut vezes = 0;
                let r = transferir(&[o.clone()], &b.0, mover, &Controle::default(), &mut |_| {
                    vezes += 1;
                    Escolha::Pular
                });
                assert!(vezes == 1 && r.origens.is_empty() && ler(&o) == "nova" && ler(b.0.join("foto.tar.gz")) == "antiga");
                let r = transferir(&[o.clone()], &b.0, mover, &Controle::default(), &mut |_| Escolha::Ambos);
                assert!(r.erros.is_empty(), "{:?}", r.erros);
                assert_eq!((ler(b.0.join("foto.tar.gz")), ler(b.0.join("foto (2).tar.gz"))), ("antiga".into(), "nova".into()));
                let o = a.com("foto.tar.gz", "nova");
                let r = transferir(&[o.clone()], &b.0, mover, &Controle::default(), &mut |_| Escolha::Substituir);
                assert!(r.erros.is_empty(), "{:?}", r.erros);
                assert_eq!(ler(b.0.join("foto.tar.gz")), "nova");
                assert_eq!(existe(&o), !mover);
                // o substituído está inteiro na Lixeira
                assert_eq!(ler(&r.lixo[0].arquivo), "antiga");
                lixeira::apagar(&r.lixo[0].arquivo).unwrap();
                std::fs::remove_file(b.0.join("foto (2).tar.gz")).unwrap();
                sem_restos(&b.0);
            }
        }
    }

    #[test]
    fn pasta_dentro_dela_mesma_e_recusada() {
        let a = Temp::nova("dentro", false);
        a.com("p/sub/x", "x");
        symlink(a.0.join("p/sub"), a.0.join("volta")).unwrap();
        for dest in ["p", "p/sub", "volta"] {
            for mover in [false, true] {
                let r = transferir(&[a.0.join("p")], &a.0.join(dest), mover, &Controle::default(), &mut nunca);
                assert_eq!(r.erros.len(), 1, "{dest}");
            }
        }
        assert_eq!(ler(a.0.join("p/sub/x")), "x");
        // trazer a pasta de dentro para o lugar da de fora também não
        a.com("q/q/y", "y");
        let r = transferir(&[a.0.join("q/q")], &a.0, true, &Controle::default(), &mut |_| Escolha::Substituir);
        assert_eq!(r.erros.len(), 1);
        assert_eq!(ler(a.0.join("q/q/y")), "y");
        // copiar na mesma pasta duplica
        let r = transferir(&[a.0.join("p")], &a.0, false, &Controle::default(), &mut nunca);
        assert_eq!(r.criados, [a.0.join("p (2)")]);
        assert_eq!(ler(a.0.join("p (2)/sub/x")), "x");
    }

    #[test]
    fn apagar_link_nao_toca_no_alvo() {
        let a = Temp::nova("link", false);
        let dado = a.com("alvo/dado.txt", "fica");
        for n in ["l1", "l2"] {
            symlink(a.0.join("alvo"), a.0.join(n)).unwrap();
        }
        let r = apagar(&[a.0.join("l1")], &Controle::default());
        assert_eq!((r.apagados, r.erros.len()), (1, 0));
        let l = lixeira::jogar(&a.0.join("l2")).unwrap();
        assert!(l.arquivo.symlink_metadata().unwrap().is_symlink());
        lixeira::apagar(&l.arquivo).unwrap();
        assert_eq!(ler(dado), "fica");
        // copiar o link copia o link
        symlink("alvo/dado.txt", a.0.join("l3")).unwrap();
        std::fs::create_dir(a.0.join("d")).unwrap();
        transferir(&[a.0.join("l3")], &a.0.join("d"), false, &Controle::default(), &mut nunca);
        assert_eq!(std::fs::read_link(a.0.join("d/l3")).unwrap(), Path::new("alvo/dado.txt"));
    }

    /// Só pergunta à proteção; nunca chama o apagar com um caminho de verdade.
    #[test]
    fn pasta_pessoal_e_raiz_sao_protegidas() {
        let c = casa().unwrap().canonicalize().unwrap();
        assert!(protegido(&c).is_err() && protegido(Path::new("/")).is_err() && protegido(c.parent().unwrap()).is_err());
        assert!(protegido(Path::new("/tmp")).is_err()); // ponto de montagem (ou contém um) nesta máquina
    }

    #[test]
    fn pergunta_responde_e_cancela() {
        let c = std::sync::Arc::new(Controle::default());
        let col = || Colisao { origem: "a".into(), destino: "b".into() };
        let c2 = c.clone();
        let t = std::thread::spawn(move || (c2.perguntar(col(), &|| ()), c2.perguntar(col(), &|| ())));
        while c.colisao().is_none() {
            std::thread::yield_now();
        }
        c.responder(Escolha::Ambos, true);
        assert_eq!(t.join().unwrap(), (Escolha::Ambos, Escolha::Ambos)); // a segunda nem pergunta
        let c = std::sync::Arc::new(Controle::default());
        let c2 = c.clone();
        let t = std::thread::spawn(move || c2.perguntar(col(), &|| ()));
        c.cancelar();
        assert_eq!(t.join().unwrap(), Escolha::Cancelar);
    }
}
