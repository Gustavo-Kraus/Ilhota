//! Miniaturas no padrão freedesktop (~/.cache/thumbnails): usa as que o Dolphin e os
//! outros já fizeram e guarda as novas para todos. PNG e JPEG são lidos aqui; o resto
//! usa o ffmpeg e o pdftoppm, se existirem.

use super::batch::unique;
use super::fs::motivo;
use crate::linux::terminal::no_path;
use crate::render::premultiplica;
use image::{DynamicImage, ImageDecoder};
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tiny_skia::Pixmap;

const TAMANHOS: [(&str, u32); 4] = [("normal", 128), ("large", 256), ("x-large", 512), ("xx-large", 1024)];

fn cache() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join(format!("ilhota-miniaturas-{}", std::process::id()));
    }
    std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| super::fs::casa().unwrap_or_default().join(".cache")).join("thumbnails")
}

/// Miniatura de `p` com até `px` de lado; `None` se este tipo não tem.
pub fn carregar(p: &Path, px: u32, so_cache: bool) -> Option<Pixmap> {
    let m = std::fs::metadata(p).ok().filter(|m| m.is_file() && m.len() > 0)?;
    let ext = p.extension()?.to_string_lossy().to_lowercase();
    if ext == "svg" {
        return (m.len() < 8 << 20).then(|| crate::render::carregar_icone(p, px)).flatten();
    }
    let real = p.canonicalize().ok()?;
    let nome = format!("{}.png", md5(uri(&real).as_bytes()));
    let base = cache();
    let mtime = m.mtime().to_string();
    let i = TAMANHOS.iter().position(|t| t.1 >= px).unwrap_or(3);
    let pronta = TAMANHOS[i..].iter().find_map(|(d, _)| {
        let b = std::fs::read(base.join(d).join(&nome)).ok()?;
        (texto_png(&b, "Thumb::MTIME")? == mtime).then(|| image::load_from_memory(&b).ok()).flatten()
    });
    if let Some(img) = pronta {
        return pixmap(encolher(img, px));
    }
    if so_cache {
        return None;
    }
    let lado = TAMANHOS[i].1;
    let img = decodificar(p, &ext, lado)?;
    let original = img.width().max(img.height());
    let img = encolher(img, lado);
    // o que já é pequeno, ou já é uma miniatura, não precisa de outra cópia
    if (original > 128 || !matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "jfif")) && !real.starts_with(&base) {
        let _ = guardar(&base.join(TAMANHOS[i].0), &nome, &img, &uri(&real), &mtime);
    }
    pixmap(encolher(img, px))
}

fn pixmap(i: DynamicImage) -> Option<Pixmap> {
    premultiplica(i.width(), i.height(), i.to_rgba8().as_raw())
}

fn encolher(i: DynamicImage, lado: u32) -> DynamicImage {
    let maior = i.width().max(i.height());
    if maior <= lado {
        i
    } else if maior > lado * 4 {
        i.thumbnail(lado * 2, lado * 2).resize(lado, lado, image::imageops::FilterType::CatmullRom)
    } else {
        i.resize(lado, lado, image::imageops::FilterType::CatmullRom)
    }
}

fn abrir_imagem(r: impl std::io::BufRead + std::io::Seek) -> Option<DynamicImage> {
    let mut l = image::ImageReader::new(r).with_guessed_format().ok()?;
    let mut lim = image::Limits::default();
    lim.max_alloc = Some(400 << 20); // cabeçalho absurdo não enche a memória
    l.limits(lim);
    let mut d = l.into_decoder().ok()?;
    let vira = d.orientation().ok();
    let mut img = DynamicImage::from_decoder(d).ok()?;
    if let Some(v) = vira {
        img.apply_orientation(v);
    }
    Some(img)
}

fn do_disco(p: &Path) -> Option<DynamicImage> {
    abrir_imagem(std::io::BufReader::new(std::fs::File::open(p).ok()?))
}

fn decodificar(p: &Path, ext: &str, lado: u32) -> Option<DynamicImage> {
    match ext {
        "png" | "jpg" | "jpeg" | "jfif" => do_disco(p),
        "bmp" => do_disco(p).or_else(|| ffmpeg(p, "0", Some(lado))),
        "pdf" => rodar("pdftoppm", |c| {
            c.args(["-png", "-singlefile", "-scale-to", &lado.to_string()]).arg(p);
        }),
        // capa de música e foto: o primeiro quadro; vídeo: um pouco adiante, que o começo costuma ser preto
        "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "m4v" => ffmpeg(p, "3", Some(lado)).or_else(|| ffmpeg(p, "0", Some(lado))),
        "gif" | "webp" | "heic" | "heif" | "tif" | "tiff" | "ico" | "avif" | "psd" | "mp3" | "flac" | "m4a" => ffmpeg(p, "0", Some(lado)),
        _ => None,
    }
}

fn ffmpeg(p: &Path, seg: &str, lado: Option<u32>) -> Option<DynamicImage> {
    rodar("ffmpeg", |c| {
        // "file:" e a lista de protocolos: um arquivo de mídia não consegue abrir endereços
        let mut entrada = std::ffi::OsString::from("file:");
        entrada.push(p);
        c.args(["-v", "error", "-nostdin", "-protocol_whitelist", "file,pipe", "-ss", seg, "-i"]).arg(entrada).args(["-an", "-frames:v", "1"]);
        if let Some(l) = lado {
            c.args(["-vf", &format!("scale='min({l},iw)':'min({l},ih)':force_original_aspect_ratio=decrease")]);
        }
        c.args(["-f", "image2pipe", "-c:v", "png", "-"]);
    })
}

/// Roda um conversor que escreve um PNG na saída (com prazo: arquivo ruim pode travar).
fn rodar(prog: &str, args: impl FnOnce(&mut Command)) -> Option<DynamicImage> {
    let mut c = Command::new(no_path("timeout")?);
    c.args(["-k", "1", "15", "nice", "-n", "10"]).arg(no_path(prog)?);
    args(&mut c);
    let mut f = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut b = Vec::new();
    let _ = f.stdout.take()?.take(200 << 20).read_to_end(&mut b);
    let _ = f.wait();
    abrir_imagem(std::io::Cursor::new(b))
}

/// Converte para PNG ou JPG ao lado; o original fica. Roda numa thread.
pub fn converter(src: &Path, png: bool) -> Result<PathBuf, String> {
    let nome = src.file_name().unwrap_or_default().to_string_lossy();
    let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let img = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "jfif" => do_disco(src),
        // sem depender do ffmpeg, que pode não estar instalado
        "bmp" => do_disco(src).or_else(|| ffmpeg(src, "0", None)),
        _ => ffmpeg(src, "0", None),
    }
    .ok_or_else(|| format!("Não deu para ler {nome}"))?;
    let img = if png {
        img
    } else {
        // o transparente sai branco no JPG
        let mut fundo = image::RgbaImage::from_pixel(img.width(), img.height(), image::Rgba([255; 4]));
        image::imageops::overlay(&mut fundo, &img.to_rgba8(), 0, 0);
        DynamicImage::ImageRgba8(fundo).to_rgb8().into()
    };
    let out = unique(src.with_extension(if png { "png" } else { "jpg" }));
    let mut b = std::io::Cursor::new(Vec::new());
    let r = if png { img.write_to(&mut b, image::ImageFormat::Png) } else { img.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut b, 92)) };
    r.map_err(|e| format!("Não deu para converter {nome}: {e}"))?;
    novo_arquivo(&out, b.get_ref()).map_err(|e| format!("Não deu para gravar {}: {}", out.display(), motivo(&e)))?;
    Ok(out)
}

/// Cria o arquivo com este conteúdo; nunca por cima de outro, e sem deixar pela metade.
pub fn novo_arquivo(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::File::options().write(true).create_new(true).open(p)?;
    std::io::Write::write_all(&mut f, b).inspect_err(|_| drop(std::fs::remove_file(p)))
}

// ---------- o arquivo da miniatura ----------

fn guardar(dir: &Path, nome: &str, img: &DynamicImage, uri: &str, mtime: &str) -> std::io::Result<()> {
    let mut b = std::io::Cursor::new(Vec::new());
    img.write_to(&mut b, image::ImageFormat::Png).map_err(std::io::Error::other)?;
    let b = com_texto(&b.into_inner(), &[("Thumb::URI", uri), ("Thumb::MTIME", mtime), ("Software", "Ilhota")]);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    let temp = dir.join(format!(".ilhota-{}-{nome}", std::process::id()));
    let r = std::fs::File::options().write(true).create(true).truncate(true).mode(0o600).open(&temp).and_then(|mut f| std::io::Write::write_all(&mut f, &b));
    r.and_then(|()| std::fs::rename(&temp, dir.join(nome))).inspect_err(|_| drop(std::fs::remove_file(&temp)))
}

/// Põe blocos tEXt logo depois do cabeçalho (33 bytes) do PNG.
fn com_texto(png: &[u8], textos: &[(&str, &str)]) -> Vec<u8> {
    let mut v = png[..33.min(png.len())].to_vec();
    for (k, t) in textos {
        let bloco = [b"tEXt", k.as_bytes(), &[0], t.as_bytes()].concat();
        v.extend((bloco.len() as u32 - 4).to_be_bytes());
        v.extend(&bloco);
        let crc = !bloco.iter().fold(!0u32, |c, b| (0..8).fold(c ^ *b as u32, |c, _| if c & 1 == 1 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }));
        v.extend(crc.to_be_bytes());
    }
    v.extend(&png[33.min(png.len())..]);
    v
}

fn texto_png<'a>(b: &'a [u8], chave: &str) -> Option<&'a str> {
    let mut i = 8;
    loop {
        let n = u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize;
        let dados = b.get(i + 8..(i + 8).checked_add(n)?)?;
        match b.get(i + 4..i + 8)? {
            b"IDAT" | b"IEND" => return None,
            b"tEXt" => {
                if let Some(t) = dados.strip_prefix(chave.as_bytes()).and_then(|d| d.strip_prefix(&[0])) {
                    return std::str::from_utf8(t).ok();
                }
            }
            _ => {}
        }
        i += 12 + n;
    }
}

/// O endereço como o GLib escreve: é dele que sai o nome da miniatura.
fn uri(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~!$&'()*+,:=@".contains(&b) {
            s.push(b as char);
        } else {
            s += &format!("%{b:02X}");
        }
    }
    s
}

/// MD5 em hexadecimal (o padrão das miniaturas pede este; não protege nada).
fn md5(dados: &[u8]) -> String {
    const R: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let mut h = [0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
    let mut m = dados.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend((dados.len() as u64 * 8).to_le_bytes());
    for bloco in m.chunks_exact(64) {
        let w: Vec<u32> = bloco.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let [mut a, mut b, mut c, mut d] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let k = ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32;
            let soma = a.wrapping_add(f).wrapping_add(k).wrapping_add(w[g]);
            (a, d, c, b) = (d, c, b, b.wrapping_add(soma.rotate_left(R[i / 16][i % 4])));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d]) {
            *x = x.wrapping_add(y);
        }
    }
    h.iter().flat_map(|v| v.to_le_bytes()).map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod testes {
    use super::super::operacoes::testes::Temp;
    use super::*;

    #[test]
    fn nome_da_miniatura() {
        assert_eq!(md5(b""), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5(b"abc"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(md5(&[b'a'; 55]), "ef1772b6dff9a122358552954ad0df65");
        assert_eq!(md5(&[b'a'; 56]), "3b0c8ac703f828b04c6c197006d17218");
        assert_eq!(md5(&[b'a'; 64]), "014842d480b571495a4a0363793f7367");
        // o exemplo da especificação
        assert_eq!(md5(uri(Path::new("/home/jens/photos/me.png")).as_bytes()), "c6ee772d9e49320e97ec29a7eb5b1697");
        assert_eq!(uri(Path::new("/a b/ç(1)#.png")), "file:///a%20b/%C3%A7(1)%23.png");
    }

    #[test]
    fn gera_guarda_e_reaproveita() {
        let t = Temp::nova("mini", false);
        let p = t.0.join("foto.png");
        image::RgbImage::from_pixel(600, 300, image::Rgb([200, 10, 10])).save(&p).unwrap();
        assert!(carregar(&p, 100, true).is_none());
        let m = carregar(&p, 100, false).unwrap();
        assert_eq!((m.width(), m.height()), (100, 50));
        let guardada = cache().join("normal").join(format!("{}.png", md5(uri(&p).as_bytes())));
        let b = std::fs::read(&guardada).unwrap();
        assert_eq!(texto_png(&b, "Thumb::URI"), Some(uri(&p).as_str()));
        assert_eq!(image::load_from_memory(&b).unwrap().width(), 128);
        assert!(carregar(&p, 100, true).is_some());
        // o arquivo mudou: a guardada não vale mais
        std::fs::File::options().write(true).open(&p).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1000)).unwrap();
        assert!(carregar(&p, 100, true).is_none());
        let j = converter(&p, false).unwrap();
        assert_eq!(&std::fs::read(&j).unwrap()[..2], &[0xFF, 0xD8]);
        let _ = std::fs::remove_dir_all(cache());
    }
}
