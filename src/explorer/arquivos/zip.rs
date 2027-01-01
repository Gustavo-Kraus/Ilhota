//! Zip em paralelo.
//!
//! Compactar: as threads comprimem pedaços de 1 MiB e a thread que chamou grava em ordem.
//! Um arquivo grande vira vários pedaços de deflate que se emendam num fluxo só. O contêiner
//! é escrito aqui porque a crate `zip` não aceita dados já comprimidos por fora.
//! Extrair: a crate `zip` lê, cada thread cuida de uma entrada.

use super::{nome_livre, nome_seguro, threads, Item, PEDACO};
use crate::explorer::fs::prioridade_baixa;
use flate2::{Compress, Compression, FlushCompress, Status};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{File, FileTimes, OpenOptions};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::windows::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::FILETIME;

const NIVEL: u32 = 6;
/// Já vêm comprimidos: tentar de novo só gasta tempo.
const COMPRIMIDOS: &[&str] = &[
    "zip", "7z", "rar", "gz", "tgz", "xz", "bz2", "zst", "lz4", "br", "cab", "jar", "apk", "msix", "appx", "nupkg", "whl", "crx", "xpi", "jpg", "jpeg", "png", "gif", "webp", "avif", "heic", "jxl", "mp4", "m4v", "mkv", "mov",
    "webm", "avi", "wmv", "mp3", "m4a", "aac", "ogg", "opus", "flac", "wma", "docx", "xlsx", "pptx", "odt", "ods", "odp", "epub", "woff", "woff2",
];
const MAX32: u64 = 0xFFFF_FFFF;
/// Daqui para cima o cabeçalho já reserva os tamanhos de 64 bits (folga para o deflate crescer).
const RESERVA_ZIP64: u64 = 0xF000_0000;

// ---------- compactar ----------

struct Pedaco {
    item: usize,
    ini: u64,
    /// `None` = arquivo de um pedaço só: lê até o fim, seja qual for o tamanho.
    len: Option<usize>,
    primeiro: bool,
    ultimo: bool,
}

struct Pronto {
    dados: Vec<u8>,
    crc: crc32fast::Hasher,
    len: u64,
    deflate: bool,
}

fn pedacos(itens: &[Item]) -> Vec<Pedaco> {
    let mut v = Vec::with_capacity(itens.len());
    for (item, it) in itens.iter().enumerate() {
        if it.pasta || it.tam <= PEDACO as u64 {
            v.push(Pedaco { item, ini: 0, len: None, primeiro: true, ultimo: true });
            continue;
        }
        let mut ini = 0;
        while ini < it.tam {
            let len = (it.tam - ini).min(PEDACO as u64);
            v.push(Pedaco { item, ini, len: Some(len as usize), primeiro: ini == 0, ultimo: ini + len == it.tam });
            ini += len;
        }
    }
    v
}

/// Distribui os pedaços sem deixar as threads correrem muito à frente do gravador
/// (senão a memória cresce quando o disco é lento).
struct Fila {
    estado: Mutex<Estado>,
    vaga: Condvar,
    total: usize,
    janela: usize,
}

struct Estado {
    proximo: usize,
    gravados: usize,
    parou: bool,
}

impl Fila {
    fn pegar(&self) -> Option<usize> {
        let mut g = self.estado.lock().ok()?;
        loop {
            if g.parou || g.proximo >= self.total {
                return None;
            }
            if g.proximo < g.gravados + self.janela {
                g.proximo += 1;
                return Some(g.proximo - 1);
            }
            g = self.vaga.wait(g).ok()?;
        }
    }

    fn avisar(&self, f: impl FnOnce(&mut Estado)) {
        if let Ok(mut g) = self.estado.lock() {
            f(&mut g);
        }
        self.vaga.notify_all();
    }
}

pub(super) fn gravar(itens: &[Item], arq: File) -> Result<(), String> {
    let pedacos = pedacos(itens);
    let n = threads(pedacos.len());
    let fila = Fila { estado: Mutex::new(Estado { proximo: 0, gravados: 0, parou: false }), vaga: Condvar::new(), total: pedacos.len(), janela: n * 4 };
    let (tx, rx) = mpsc::channel();
    std::thread::scope(|s| {
        for _ in 0..n {
            let (tx, fila, pedacos) = (tx.clone(), &fila, &pedacos);
            let r = std::thread::Builder::new().name("zip".into()).spawn_scoped(s, move || {
                prioridade_baixa();
                let mut c = Compress::new(Compression::new(NIVEL), false);
                let mut buf = Vec::new();
                let mut aberto = None;
                while let Some(i) = fila.pegar() {
                    let p = &pedacos[i];
                    let it = &itens[p.item];
                    let r = comprimir(it, p, &mut c, &mut buf, &mut aberto).map_err(|e| format!("{}: {e}", it.nome));
                    if tx.send((i, r)).is_err() {
                        break;
                    }
                }
            });
            if let Err(e) = r {
                fila.avisar(|g| g.parou = true);
                return Err(e.to_string());
            }
        }
        drop(tx);
        let r = escrever(itens, &pedacos, &fila, rx, arq);
        // com erro, solta quem está esperando vaga; sem erro, já acabou
        fila.avisar(|g| g.parou = true);
        r
    })
}

fn ja_comprimido(p: &Path) -> bool {
    p.extension().is_some_and(|e| COMPRIMIDOS.iter().any(|c| e.eq_ignore_ascii_case(c)))
}

fn comprimir(it: &Item, p: &Pedaco, c: &mut Compress, buf: &mut Vec<u8>, aberto: &mut Option<(usize, File)>) -> io::Result<Pronto> {
    let mut crc = crc32fast::Hasher::new();
    if it.pasta {
        return Ok(Pronto { dados: Vec::new(), crc, len: 0, deflate: false });
    }
    buf.clear();
    if let Some(len) = p.len {
        if !matches!(aberto, Some((i, _)) if *i == p.item) {
            *aberto = Some((p.item, File::open(&it.caminho)?));
        }
        buf.resize(len, 0);
        let mut lido = 0;
        while let (Some((_, f)), true) = (&*aberto, lido < len) {
            match f.seek_read(&mut buf[lido..], p.ini + lido as u64)? {
                0 => return Err(io::Error::other("o arquivo diminuiu enquanto era lido")),
                k => lido += k,
            }
        }
    } else {
        // shortcut: arquivo que cresceu entre a listagem e a leitura entra inteiro na memória, até 64 MiB
        let max = 64 * PEDACO as u64;
        File::open(&it.caminho)?.take(max + 1).read_to_end(buf)?;
        if buf.len() as u64 > max {
            return Err(io::Error::other("o arquivo mudou enquanto era lido"));
        }
    }
    crc.update(buf);
    let len = buf.len() as u64;
    if !buf.is_empty() && !ja_comprimido(&it.caminho) {
        let dados = deflate(c, buf, p.ultimo)?;
        // num arquivo de vários pedaços o método já foi decidido no primeiro
        if p.len.is_some() || dados.len() < buf.len() {
            return Ok(Pronto { dados, crc, len, deflate: true });
        }
    }
    Ok(Pronto { dados: buf.clone(), crc, len, deflate: false })
}

/// Deflate cru. Fora do último pedaço termina em limite de byte (`Sync`), para o próximo emendar.
fn deflate(c: &mut Compress, entrada: &[u8], ultimo: bool) -> io::Result<Vec<u8>> {
    c.reset();
    let flush = if ultimo { FlushCompress::Finish } else { FlushCompress::Sync };
    let mut out = Vec::with_capacity(entrada.len() / 2 + 1024);
    loop {
        let lido = c.total_in() as usize;
        let st = c.compress_vec(&entrada[lido..], &mut out, flush).map_err(io::Error::other)?;
        // `compress_vec` não aumenta o Vec: sobrou espaço = saiu tudo
        let sobrou = out.len() < out.capacity();
        if st == Status::StreamEnd || (!ultimo && sobrou && c.total_in() as usize == entrada.len()) {
            return Ok(out);
        }
        out.reserve(out.capacity().max(1024) / 2);
    }
}

/// Uma entrada do zip, como vai nos cabeçalhos.
struct Entrada<'a> {
    nome: &'a str,
    pasta: bool,
    metodo: u16,
    dos: (u16, u16),
    unix: Option<i32>,
    crc: crc32fast::Hasher,
    comp: u64,
    len: u64,
    ini: u64,
    zip64: bool,
}

struct Bytes(Vec<u8>);
impl Bytes {
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
}

fn sat(v: u64) -> u32 {
    v.min(MAX32) as u32
}

impl Entrada<'_> {
    /// Do campo "versão" até o tamanho do nome: igual nos dois cabeçalhos.
    fn comum(&self, b: &mut Bytes, comp: u32, len: u32, extra: u16) {
        // bit 11: nomes em UTF-8
        b.u16(45).u16(0x0800).u16(self.metodo).u16(self.dos.1).u16(self.dos.0).u32(self.crc.clone().finalize());
        b.u32(comp).u32(len).u16((self.nome.len() + self.pasta as usize) as u16).u16(extra);
    }

    fn nome(&self, b: &mut Bytes) {
        b.0.extend_from_slice(self.nome.as_bytes());
        if self.pasta {
            b.0.push(b'/');
        }
    }

    /// Data em UTC: a do DOS é local e só tem 2 s de precisão.
    fn data(&self, b: &mut Bytes) {
        if let Some(t) = self.unix {
            b.u16(0x5455).u16(5).0.push(1);
            b.u32(t as u32);
        }
    }

    fn local(&self) -> Vec<u8> {
        let mut b = Bytes(Vec::with_capacity(64 + self.nome.len()));
        b.u32(0x0403_4B50);
        let extra = if self.unix.is_some() { 9 } else { 0 } + if self.zip64 { 20 } else { 0 };
        let (c, l) = if self.zip64 { (u32::MAX, u32::MAX) } else { (sat(self.comp), sat(self.len)) };
        self.comum(&mut b, c, l, extra);
        self.nome(&mut b);
        self.data(&mut b);
        if self.zip64 {
            b.u16(1).u16(16).u64(self.len).u64(self.comp);
        }
        b.0
    }

    fn central(&self, b: &mut Bytes) {
        let grandes: Vec<u64> = [self.len, self.comp, self.ini].into_iter().filter(|v| *v >= MAX32).collect();
        let extra = if self.unix.is_some() { 9 } else { 0 } + if grandes.is_empty() { 0 } else { 4 + 8 * grandes.len() as u16 };
        b.u32(0x0201_4B50).u16(45);
        self.comum(b, sat(self.comp), sat(self.len), extra);
        b.u16(0).u16(0).u16(0).u32(if self.pasta { 0x10 } else { 0x20 }).u32(sat(self.ini));
        self.nome(b);
        self.data(b);
        if !grandes.is_empty() {
            b.u16(1).u16(8 * grandes.len() as u16);
            grandes.iter().for_each(|v| {
                b.u64(*v);
            });
        }
    }
}

type Recebido = (usize, Result<Pronto, String>);

fn escrever(itens: &[Item], pedacos: &[Pedaco], fila: &Fila, rx: mpsc::Receiver<Recebido>, arq: File) -> Result<(), String> {
    let io = |e: io::Error| e.to_string();
    let mut w = BufWriter::with_capacity(PEDACO, arq);
    let mut pos = 0u64;
    let mut central = Bytes(Vec::new());
    let mut espera = BTreeMap::new();
    let mut atual: Option<Entrada> = None;
    for (i, p) in pedacos.iter().enumerate() {
        let pronto = loop {
            if let Some(x) = espera.remove(&i) {
                break x;
            }
            let (k, r) = rx.recv().map_err(|_| "a compactação parou no meio")?;
            espera.insert(k, r?);
        };
        let it = &itens[p.item];
        if p.primeiro {
            if it.nome.len() >= u16::MAX as usize {
                return Err(format!("{}: caminho comprido demais", it.nome));
            }
            let e = Entrada {
                nome: &it.nome,
                pasta: it.pasta,
                metodo: if pronto.deflate { 8 } else { 0 },
                dos: para_dos(it.modificado),
                unix: para_unix(it.modificado),
                crc: pronto.crc.clone(),
                comp: pronto.dados.len() as u64,
                len: pronto.len,
                ini: pos,
                zip64: !p.ultimo && it.tam >= RESERVA_ZIP64,
            };
            let cab = e.local();
            w.write_all(&cab).map_err(io)?;
            pos += cab.len() as u64;
            atual = Some(e);
        } else if let Some(e) = &mut atual {
            e.crc.combine(&pronto.crc);
            e.comp += pronto.dados.len() as u64;
            e.len += pronto.len;
        }
        w.write_all(&pronto.dados).map_err(io)?;
        pos += pronto.dados.len() as u64;
        if let (true, Some(e)) = (p.ultimo, &atual) {
            if !p.primeiro {
                // agora os tamanhos e o CRC são conhecidos: regrava o cabeçalho (mesmo comprimento)
                w.seek(SeekFrom::Start(e.ini)).map_err(io)?;
                w.write_all(&e.local()).map_err(io)?;
                w.seek(SeekFrom::Start(pos)).map_err(io)?;
            }
            e.central(&mut central);
        }
        fila.avisar(|g| g.gravados = i + 1);
    }
    let (n, tam) = (itens.len() as u64, central.0.len() as u64);
    let mut fim = central;
    if n >= 0xFFFF || tam >= MAX32 || pos >= MAX32 {
        fim.u32(0x0606_4B50).u64(44).u16(45).u16(45).u32(0).u32(0).u64(n).u64(n).u64(tam).u64(pos);
        fim.u32(0x0706_4B50).u32(0).u64(pos + tam).u32(1);
    }
    let n16 = n.min(0xFFFF) as u16;
    fim.u32(0x0605_4B50).u16(0).u16(0).u16(n16).u16(n16).u32(sat(tam)).u32(sat(pos)).u16(0);
    w.write_all(&fim.0).map_err(io)?;
    w.flush().map_err(io)
}

// ---------- datas ----------

/// 100 ns entre 1601 (Windows) e 1970 (Unix).
const EPOCA: i64 = 116_444_736_000_000_000;

fn para_unix(ft: u64) -> Option<i32> {
    i32::try_from((ft as i64 - EPOCA).div_euclid(10_000_000)).ok()
}

/// (data, hora) no formato do DOS, em hora local.
fn para_dos(ft: u64) -> (u16, u16) {
    use windows::Win32::Storage::FileSystem::FileTimeToLocalFileTime;
    use windows::Win32::System::WindowsProgramming::FileTimeToDosDateTime;
    let utc = FILETIME { dwLowDateTime: ft as u32, dwHighDateTime: (ft >> 32) as u32 };
    let (mut local, mut data, mut hora) = (FILETIME::default(), 0, 0);
    let ok = unsafe { FileTimeToLocalFileTime(&utc, &mut local).and_then(|_| FileTimeToDosDateTime(&local, &mut data, &mut hora)) };
    // fora de 1980–2107: 1º de janeiro de 1980
    ok.map_or((0x21, 0), |_| (data, hora))
}

fn de_dos(data: u16, hora: u16) -> Option<SystemTime> {
    use windows::Win32::Storage::FileSystem::LocalFileTimeToFileTime;
    use windows::Win32::System::WindowsProgramming::DosDateTimeToFileTime;
    let (mut local, mut utc) = (FILETIME::default(), FILETIME::default());
    unsafe { DosDateTimeToFileTime(data, hora, &mut local).and_then(|_| LocalFileTimeToFileTime(&local, &mut utc)).ok()? };
    let ft = (utc.dwHighDateTime as i64) << 32 | utc.dwLowDateTime as i64;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(u64::try_from(ft - EPOCA).ok()?.checked_mul(100)?))
}

fn modificado<R: Read>(e: &::zip::read::ZipFile<R>) -> Option<SystemTime> {
    let utc = e.extra_data_fields().find_map(|x| match x {
        ::zip::ExtraField::ExtendedTimestamp(t) => t.mod_time(),
        _ => None,
    });
    match utc {
        // o campo é um i32: negativo é antes de 1970
        Some(t) if t as i32 >= 0 => SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(t as u64)),
        Some(t) => SystemTime::UNIX_EPOCH.checked_sub(Duration::from_secs((t as i32).unsigned_abs() as u64)),
        None => e.last_modified().and_then(|d| de_dos(d.datepart(), d.timepart())),
    }
}

// ---------- extrair ----------

/// Leitor com arquivo próprio em cada cópia (o Windows põe em fila as leituras de um mesmo
/// arquivo aberto) e que não joga o buffer fora em saltos curtos, como faz o `BufReader`.
pub(super) struct Leitor {
    caminho: Arc<Path>,
    aberto: Option<BufReader<File>>,
    pos: u64,
}

impl Clone for Leitor {
    fn clone(&self) -> Self {
        Leitor { caminho: self.caminho.clone(), aberto: None, pos: 0 }
    }
}

impl Leitor {
    fn arq(&mut self) -> io::Result<&mut BufReader<File>> {
        if self.aberto.is_none() {
            let mut b = BufReader::with_capacity(64 * 1024, File::open(&self.caminho)?);
            b.seek(SeekFrom::Start(self.pos))?;
            self.aberto = Some(b);
        }
        self.aberto.as_mut().ok_or_else(|| io::Error::other("arquivo fechado"))
    }
}

impl Read for Leitor {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.arq()?.read(buf)?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Leitor {
    fn seek(&mut self, para: SeekFrom) -> io::Result<u64> {
        let pos = self.pos;
        let b = self.arq()?;
        let novo = match para {
            SeekFrom::Start(n) => match i64::try_from(n as i128 - pos as i128) {
                Ok(d) => b.seek_relative(d).map(|_| n)?,
                Err(_) => b.seek(para)?,
            },
            _ => b.seek(para)?,
        };
        self.pos = novo;
        Ok(novo)
    }
}

type Zip = ::zip::ZipArchive<Leitor>;

/// O que sai para onde, já conferido.
pub(super) struct Aberto {
    zip: Zip,
    /// (entrada, caminho relativo)
    arquivos: Vec<(usize, String)>,
    pastas: Vec<(usize, String)>,
}

fn erro(e: ::zip::result::ZipError) -> String {
    use ::zip::result::ZipError::*;
    match e {
        InvalidArchive(_) => "zip corrompido".into(),
        UnsupportedArchive(::zip::result::ZipError::PASSWORD_REQUIRED) => "o zip tem senha (ainda não suportado)".into(),
        CompressionMethodNotSupported(m) => format!("tipo de compressão {m} não suportado"),
        e => e.to_string(),
    }
}

/// Zips antigos e os do próprio Windows guardam o nome na página de código do sistema.
fn nome_da_entrada(cru: &[u8]) -> String {
    use windows::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
    if let Ok(s) = std::str::from_utf8(cru) {
        return s.to_string();
    }
    // nenhuma página de código gera mais de um u16 por byte
    let mut w = vec![0u16; cru.len()];
    let n = unsafe { MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), cru, Some(&mut w)) };
    if n > 0 {
        String::from_utf16_lossy(&w[..n as usize])
    } else {
        String::from_utf8_lossy(cru).to_string()
    }
}

/// Abre e confere tudo que dá antes de criar qualquer coisa no disco.
pub(super) fn abrir(file: &Path) -> Result<Aberto, String> {
    use ::zip::CompressionMethod as M;
    let zip = Zip::new(Leitor { caminho: file.into(), aberto: None, pos: 0 }).map_err(erro)?;
    let (mut arquivos, mut pastas): (Vec<(usize, String)>, Vec<_>) = Default::default();
    // caminho em minúsculas -> (nome cru, posição em `arquivos`)
    let mut vistos: HashMap<String, (Vec<u8>, usize)> = HashMap::new();
    for i in 0..zip.len() {
        let e = zip.by_index_data(i).map_err(erro)?;
        let nome = nome_da_entrada(e.name_raw());
        if e.encrypted() {
            return Err("o zip tem senha (ainda não suportado)".into());
        }
        if !matches!(e.compression(), M::Stored | M::Deflated | M::Deflate64 | M::Bzip2 | M::Lzma | M::Xz | M::Ppmd) {
            return Err(format!("{nome}: tipo de compressão não suportado"));
        }
        let rel = nome_seguro(&nome)?;
        if nome.ends_with(['/', '\\']) {
            pastas.push((i, rel));
            continue;
        }
        if rel.is_empty() {
            return Err(format!("nome inválido no zip: {nome:?}"));
        }
        match vistos.get(&rel.to_lowercase()) {
            // a mesma entrada duas vezes: vale a última
            Some((cru, k)) if cru == e.name_raw() => arquivos[*k].0 = i,
            // nomes diferentes que no Windows são o mesmo ("LEIA" e "leia"): guarda os dois
            _ => {
                let livre = nome_livre(&rel, |n| vistos.contains_key(&n.to_lowercase()));
                vistos.insert(livre.to_lowercase(), (e.name_raw().to_vec(), arquivos.len()));
                arquivos.push((i, livre));
            }
        }
    }
    Ok(Aberto { zip, arquivos, pastas })
}

pub(super) fn extrair(a: Aberto, dest: &Path) -> Result<(), String> {
    let Aberto { mut zip, mut arquivos, pastas } = a;
    // o NTFS cria um arquivo por vez em cada pasta: alterna as pastas para as threads não
    // ficarem todas esperando a mesma
    let mut na_pasta: HashMap<PathBuf, usize> = HashMap::new();
    arquivos.sort_by_cached_key(|(_, r)| {
        let n = na_pasta.entry(Path::new(r).parent().map(Path::to_path_buf).unwrap_or_default()).or_default();
        *n += 1;
        *n
    });
    let mut criadas = HashSet::new();
    let pais = arquivos.iter().filter_map(|(_, r)| Path::new(r).parent());
    for p in pastas.iter().map(|(_, r)| Path::new(r)).chain(pais) {
        if criadas.insert(p) {
            std::fs::create_dir_all(dest.join(p)).map_err(|e| format!("{}: {e}", p.display()))?;
        }
    }
    let proximo = AtomicUsize::new(0);
    let parou = AtomicBool::new(false);
    let falha = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..threads(arquivos.len()) {
            let (mut zip, arquivos, proximo, parou, falha) = (zip.clone(), &arquivos, &proximo, &parou, &falha);
            let r = std::thread::Builder::new().name("unzip".into()).spawn_scoped(s, move || {
                prioridade_baixa();
                let mut buf = Vec::new();
                while !parou.load(Ordering::Relaxed) {
                    let Some((i, rel)) = arquivos.get(proximo.fetch_add(1, Ordering::Relaxed)) else { return };
                    if let Err(e) = um_arquivo(&mut zip, *i, &dest.join(rel), &mut buf) {
                        parou.store(true, Ordering::Relaxed);
                        if let Ok(mut g) = falha.lock() {
                            g.get_or_insert(format!("{rel}: {e}"));
                        }
                    }
                }
            });
            if let Err(e) = r {
                parou.store(true, Ordering::Relaxed);
                return Err(e.to_string());
            }
        }
        Ok(())
    })?;
    if let Some(e) = falha.into_inner().map_err(|e| e.to_string())? {
        return Err(e);
    }
    // por último: criar os arquivos muda a data da pasta
    for (i, rel) in &pastas {
        if let Some(t) = zip.by_index(*i).ok().and_then(|e| modificado(&e)) {
            data_da_pasta(&dest.join(rel), t);
        }
    }
    Ok(())
}

fn um_arquivo(zip: &mut Zip, i: usize, para: &PathBuf, buf: &mut Vec<u8>) -> Result<(), String> {
    let mut e = zip.by_index(i).map_err(erro)?;
    let quando = modificado(&e);
    let mut f = File::create_new(para).map_err(|e| e.to_string())?;
    loop {
        // cresce com o que chega, não com o tamanho que o zip diz ter; o CRC é conferido no fim
        buf.clear();
        if (&mut e).take(PEDACO as u64).read_to_end(buf).map_err(|e| if e.raw_os_error().is_some() { e.to_string() } else { "zip corrompido".into() })? == 0 {
            break;
        }
        f.write_all(buf).map_err(|e| e.to_string())?;
    }
    if let Some(t) = quando {
        let _ = f.set_times(FileTimes::new().set_modified(t));
    }
    Ok(())
}

fn data_da_pasta(p: &Path, t: SystemTime) {
    // FILE_WRITE_ATTRIBUTES e FILE_FLAG_BACKUP_SEMANTICS: o jeito de abrir uma pasta
    if let Ok(f) = OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(p) {
        let _ = f.set_times(FileTimes::new().set_modified(t));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{compactar, extrair, Formato};
    use super::*;

    /// Pasta temporária que some no fim, mesmo se o teste falhar.
    struct Pasta(PathBuf);
    impl Pasta {
        fn nova(nome: &str) -> Pasta {
            let p = std::env::temp_dir().join(format!("ilhota-zip-{nome}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Pasta(p)
        }
        fn arq(&self, nome: &str, dados: &[u8]) -> PathBuf {
            let p = self.0.join(nome);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, dados).unwrap();
            p
        }
    }
    impl Drop for Pasta {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Dados que comprimem mais ou menos como texto, sempre os mesmos.
    fn texto(n: usize, semente: u32) -> Vec<u8> {
        const PALAVRAS: [&str; 16] = ["ilha ", "dock ", "zip ", "arquivo ", "pasta ", "de ", "o ", "rust ", "núcleo ", "1234 ", "fn ", "{\n", "}\n", "janela ", "= ", "ação "];
        let (mut v, mut x) = (Vec::with_capacity(n + 16), semente | 1);
        while v.len() < n {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            v.extend_from_slice(PALAVRAS[(x >> 7) as usize % 16].as_bytes());
            if x % 5 == 0 {
                v.extend_from_slice(&x.to_le_bytes());
            }
        }
        v.truncate(n);
        v
    }

    fn tar(args: &[&std::ffi::OsStr], em: &Path) {
        let s = std::process::Command::new(r"C:\Windows\System32\tar.exe").args(args).current_dir(em).output().unwrap();
        assert!(s.status.success(), "{}", String::from_utf8_lossy(&s.stderr));
    }

    fn sobras(p: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(p).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().to_string()).collect();
        v.sort();
        v
    }

    #[test]
    fn ida_e_volta() {
        let d = Pasta::nova("volta");
        let m = PEDACO;
        // os limites dos pedaços são onde a emenda pode falhar
        let casos = [("vazio.txt", 0), ("um.txt", 1), ("quase.txt", m - 1), ("exato.txt", m), ("passou.txt", m + 1), ("dois.bin", 2 * m), ("sub/grande ação.txt", 5 * m + 123), ("foto.JPG", 3 * m + 7), ("curta.png", 999)];
        for (k, (n, tam)) in casos.iter().enumerate() {
            d.arq(&format!("v1.2/{n}"), &texto(*tam, k as u32 + 9));
        }
        std::fs::create_dir(d.0.join("v1.2/pasta vazia")).unwrap();
        let antes = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_001);
        let muda = |p: PathBuf| File::options().write(true).open(p).unwrap().set_times(FileTimes::new().set_modified(antes)).unwrap();
        muda(d.0.join("v1.2/um.txt"));
        data_da_pasta(&d.0.join("v1.2/pasta vazia"), antes);

        let z = compactar(Formato::Zip, &d.0, &[d.0.join("v1.2")]).unwrap();
        assert_eq!(z.file_name().unwrap(), "v1.2.zip");
        // o nosso leitor e o do Windows têm que concordar
        let nosso = extrair(&z).unwrap();
        assert_eq!(nosso.file_name().unwrap(), "v1.2 (2)");
        let dele = d.0.join("tar");
        std::fs::create_dir(&dele).unwrap();
        tar(&["-x".as_ref(), "-f".as_ref(), z.as_os_str(), "-C".as_ref(), dele.as_os_str()], &d.0);
        for fora in [&nosso, &dele] {
            for (k, (n, tam)) in casos.iter().enumerate() {
                assert!(std::fs::read(fora.join("v1.2").join(n)).unwrap() == texto(*tam, k as u32 + 9), "{n} em {}", fora.display());
            }
            for n in ["um.txt", "pasta vazia"] {
                assert_eq!(std::fs::metadata(fora.join("v1.2").join(n)).unwrap().modified().unwrap(), antes, "{n}");
            }
        }
    }

    #[test]
    fn le_o_zip_do_tar() {
        let d = Pasta::nova("dotar");
        // o tar grava o nome na página de código do Windows: a do inglês não tem "ã"
        let nome = if unsafe { windows::Win32::Globalization::GetOEMCP() } == 850 { "a/ação.txt" } else { "a/acao.txt" };
        d.arq(nome, &texto(300_000, 3));
        d.arq("a/b/c.txt", b"oi");
        tar(&["-a", "-c", "-f", "x.zip", "a"].map(|s| s.as_ref()), &d.0);
        let s = extrair(&d.0.join("x.zip")).unwrap();
        assert!(std::fs::read(s.join(nome)).unwrap() == texto(300_000, 3));
        assert_eq!(std::fs::read(s.join("a/b/c.txt")).unwrap(), b"oi");
    }

    /// Zip de entradas sem compressão com nomes à escolha (bytes crus).
    fn cru(entradas: &[(&[u8], &[u8])]) -> Vec<u8> {
        let (mut z, mut c) = (Bytes(Vec::new()), Bytes(Vec::new()));
        for (nome, dados) in entradas {
            let ini = z.0.len() as u32;
            let campos = |b: &mut Bytes| {
                b.u16(20).u16(0).u16(0).u16(0).u16(0x21).u32(crc32fast::hash(dados)).u32(dados.len() as u32).u32(dados.len() as u32).u16(nome.len() as u16).u16(0);
            };
            campos(z.u32(0x0403_4B50));
            z.0.extend_from_slice(nome);
            z.0.extend_from_slice(dados);
            campos(c.u32(0x0201_4B50).u16(20));
            c.u16(0).u16(0).u16(0).u32(0).u32(ini);
            c.0.extend_from_slice(nome);
        }
        let (n, ini, tam) = (entradas.len() as u16, z.0.len() as u32, c.0.len() as u32);
        z.0.extend_from_slice(&c.0);
        z.u32(0x0605_4B50).u16(0).u16(0).u16(n).u16(n).u32(tam).u32(ini).u16(0);
        z.0
    }

    #[test]
    fn nomes_de_dentro() {
        let d = Pasta::nova("nomes");
        let z = d.arq("n.zip", &cru(&[(b"LEIA.txt", b"1"), (b"leia.txt", b"2"), (b"a:b", b"3"), (b"a?b", b"4"), (b"igual", b"5"), (b"igual", b"6"), (b"p\\q.txt", b"7")]));
        let s = extrair(&z).unwrap();
        for (n, v) in [("LEIA.txt", "1"), ("leia (2).txt", "2"), ("a_b", "3"), ("a_b (2)", "4"), ("igual", "6"), (r"p\q.txt", "7")] {
            assert_eq!(std::fs::read_to_string(s.join(n)).unwrap(), v, "{n}");
        }
        // espaço e ponto no fim do nome do zip
        let z = d.arq("nome .zip", &cru(&[(b"a/b.txt", b"8")]));
        assert_eq!(extrair(&z).unwrap(), d.0.join("nome"));
        assert_eq!(std::fs::read(d.0.join("nome/a/b.txt")).unwrap(), b"8");
        // ç e ã como o Windows em português grava (página 850)
        if unsafe { windows::Win32::Globalization::GetOEMCP() } == 850 {
            assert_eq!(nome_da_entrada(b"a\x87\xC6o.txt"), "ação.txt");
        }
    }

    #[test]
    fn falha_nao_deixa_nada() {
        let d = Pasta::nova("falha");
        d.arq("fora.zip", &cru(&[(b"ok.txt", b"1"), (b"../fugiu.txt", b"2")]));
        let mut ruim = cru(&[(b"a.txt", b"certo"), (b"b.txt", b"conteudo")]);
        let i = ruim.windows(8).position(|w| w == b"conteudo").unwrap();
        ruim[i] = b'X';
        d.arq("crc.zip", &ruim);
        d.arq("lixo.zip", b"nada de zip aqui");
        let antes = sobras(&d.0);
        assert!(extrair(&d.0.join("fora.zip")).unwrap_err().contains("perigoso"));
        assert!(extrair(&d.0.join("crc.zip")).unwrap_err().contains("corrompido"));
        assert!(extrair(&d.0.join("lixo.zip")).is_err());
        assert_eq!(sobras(&d.0), antes);
        assert!(!d.0.parent().unwrap().join("fugiu.txt").exists());

        // compactar com um arquivo trancado por outro programa, com muitos pedaços na fila
        let grandes: Vec<PathBuf> = (0..8).map(|k| d.arq(&format!("g/{k}.txt"), &texto(20 * PEDACO, k))).collect();
        let _tranca = OpenOptions::new().read(true).share_mode(0).open(&grandes[0]).unwrap();
        let antes = sobras(&d.0);
        assert!(compactar(Formato::Zip, &d.0, &grandes).unwrap_err().starts_with("0.txt"));
        assert_eq!(sobras(&d.0), antes);
    }

    /// Itens de pastas diferentes com o mesmo nome (busca, cesta) e links de pasta.
    #[test]
    fn itens_repetidos_e_links() {
        let d = Pasta::nova("itens");
        let (a, b) = (d.arq("1/x.txt", b"um"), d.arq("2/x.txt", b"dois"));
        for (link, alvo) in [(r"2\volta", "2"), (r"2\vizinha", "1")] {
            let ok = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(d.0.join(link)).arg(d.0.join(alvo)).output().unwrap();
            assert!(ok.status.success());
        }
        let z = compactar(Formato::Zip, &d.0, &[a, b, d.0.join("2")]).unwrap();
        let s = extrair(&z).unwrap();
        assert_eq!(std::fs::read(s.join("x.txt")).unwrap(), b"um");
        assert_eq!(std::fs::read(s.join("x (2).txt")).unwrap(), b"dois");
        assert_eq!(sobras(&s.join("2")), ["x.txt"]);
        // o link escolhido direto entra com o conteúdo
        let s = extrair(&compactar(Formato::Zip, &d.0, &[d.0.join(r"2\vizinha")]).unwrap()).unwrap();
        assert_eq!(std::fs::read(s.join(r"vizinha\x.txt")).unwrap(), b"um");
    }

    /// Mais de 65535 entradas usa o fim de zip64 (pastas: não tocam no disco).
    #[test]
    fn zip64_muitas_entradas() {
        let d = Pasta::nova("muitas");
        let itens: Vec<Item> = (0..70_000).map(|k| Item { caminho: PathBuf::new(), nome: format!("p{k}"), pasta: true, tam: 0, modificado: 133_000_000_000_000_000 }).collect();
        let z = d.0.join("m.zip");
        gravar(&itens, File::create_new(&z).unwrap()).unwrap();
        assert_eq!(abrir(&z).unwrap().pastas.len(), 70_000);
    }

    /// Arquivo com mais de 4 GiB: tamanhos de 64 bits. Ocupa 4 GiB por alguns segundos.
    #[test]
    #[ignore]
    fn zip64_arquivo_grande() {
        let d = Pasta::nova("4g");
        let tam = (4u64 << 30) + 5;
        let p = d.0.join("g.bin");
        File::create_new(&p).unwrap().set_len(tam).unwrap();
        let depois = d.arq("z.txt", b"fim");
        let z = compactar(Formato::Zip, &d.0, &[p, depois]).unwrap();
        tar(&["-t".as_ref(), "-f".as_ref(), z.as_os_str()], &d.0);
        let mut a = abrir(&z).unwrap();
        assert_eq!(io::copy(&mut a.zip.by_index(0).unwrap(), &mut io::sink()).unwrap(), tam);
        assert_eq!(io::read_to_string(a.zip.by_index(1).unwrap()).unwrap(), "fim");
    }

    /// Medição contra o tar.exe do Windows:
    /// `cargo test --release velocidade_do_zip -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn velocidade_do_zip() {
        let d = Pasta::nova("veloz");
        for k in 0..3000u32 {
            d.arq(&format!("muitos/{}/{k}.txt", k % 40), &texto(2000 + (k as usize * 37) % 30_000, k + 1));
        }
        d.arq("grande/um.txt", &texto(64 * PEDACO, 77));
        let mede = |f: &mut dyn FnMut()| {
            let t = std::time::Instant::now();
            f();
            t.elapsed().as_secs_f64() * 1000.0
        };
        for caso in ["muitos", "grande"] {
            // [compactar tar, compactar nosso, extrair tar, extrair nosso]; menor de 3, a 1ª volta aquece
            let mut ms = [f64::MAX; 4];
            let mut tams = [0; 2];
            for volta in 0..4 {
                let (zt, zn, st) = (d.0.join("t.zip"), d.0.join(format!("{caso}.zip")), d.0.join("st"));
                let mut agora = [0.0; 4];
                let mut nosso_c = || {
                    compactar(Formato::Zip, &d.0, &[d.0.join(caso)]).unwrap();
                };
                let mut tar_c = || tar(&["-a", "-c", "-f", "t.zip", caso].map(|s| s.as_ref()), &d.0);
                // alterna a ordem para o cache do disco não favorecer um lado
                if volta % 2 == 0 {
                    agora[0] = mede(&mut tar_c);
                    agora[1] = mede(&mut nosso_c);
                } else {
                    agora[1] = mede(&mut nosso_c);
                    agora[0] = mede(&mut tar_c);
                }
                tams = [&zt, &zn].map(|z| std::fs::metadata(z).unwrap().len());
                std::fs::create_dir(&st).unwrap();
                let mut sn = PathBuf::new();
                // os dois extraem o mesmo zip
                let mut tar_x = || tar(&["-x", "-f", "t.zip", "-C", "st"].map(|s| s.as_ref()), &d.0);
                let mut nosso_x = || sn = extrair(&zt).unwrap();
                if volta % 2 == 0 {
                    agora[2] = mede(&mut tar_x);
                    agora[3] = mede(&mut nosso_x);
                } else {
                    agora[3] = mede(&mut nosso_x);
                    agora[2] = mede(&mut tar_x);
                }
                std::fs::remove_dir_all(&st).unwrap();
                std::fs::remove_dir_all(&sn).unwrap();
                std::fs::remove_file(&zt).unwrap();
                std::fs::remove_file(&zn).unwrap();
                if volta > 0 {
                    (0..4).for_each(|i| ms[i] = ms[i].min(agora[i]));
                }
            }
            println!("{caso}: compactar tar {:.0} ms, nosso {:.0} ms ({:.1}x) | extrair tar {:.0} ms, nosso {:.0} ms ({:.1}x) | tamanho tar {} KB, nosso {} KB", ms[0], ms[1], ms[0] / ms[1], ms[2], ms[3], ms[2] / ms[3], tams[0] / 1024, tams[1] / 1024);
        }
    }
}
