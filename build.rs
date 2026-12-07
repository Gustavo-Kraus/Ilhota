//! Recursos do exe no Windows: ícone, dados de versão e manifesto.
//!
//! Sem isso o ilhota.exe sai "anônimo" (ícone genérico, sem nome nem versão),
//! e o Defender/SmartScreen desconfia mais. Não depende de rc.exe nem de
//! windres: monta direto um objeto COFF com a seção `.rsrc`, que tanto o
//! ld do MinGW (toolchain gnu) quanto o link.exe do MSVC aceitam.
//!
//! O ícone vem de `packaging/ilhota.ico`, gerado pelo próprio desenho do app:
//! `ilhota.exe --icon-ico packaging/ilhota.ico`.

use std::env;
use std::fs;
use std::path::PathBuf;

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const RT_VERSION: u32 = 16;
const RT_MANIFEST: u32 = 24;
/// Português (Brasil).
const LANG: u32 = 0x0416;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/ilhota.ico");
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if os != "windows" || arch != "x86_64" {
        return;
    }
    let ico = fs::read("packaging/ilhota.ico").expect("packaging/ilhota.ico (gere com: ilhota.exe --icon-ico packaging/ilhota.ico)");
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let mut res: Vec<(u32, u32, Vec<u8>)> = Vec::new();
    let (icons, group) = split_ico(&ico);
    for (i, data) in icons.into_iter().enumerate() {
        res.push((RT_ICON, i as u32 + 1, data));
    }
    res.push((RT_GROUP_ICON, 1, group));
    res.push((RT_VERSION, 1, version_info(&version)));
    res.push((RT_MANIFEST, 1, manifest(&version).into_bytes()));
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("ilhota-recursos.o");
    fs::write(&out, coff(&res)).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // o manifesto já vai nos recursos; o link.exe não gera outro
        println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
    }
}

fn u16le(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn u32le(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

fn pad(v: &mut Vec<u8>, to: usize) {
    while v.len() % to != 0 {
        v.push(0);
    }
}

/// .ico → imagens (RT_ICON) + diretório (RT_GROUP_ICON) apontando para os ids 1..n.
fn split_ico(ico: &[u8]) -> (Vec<Vec<u8>>, Vec<u8>) {
    let rd16 = |o: usize| u16::from_le_bytes([ico[o], ico[o + 1]]);
    let rd32 = |o: usize| u32::from_le_bytes([ico[o], ico[o + 1], ico[o + 2], ico[o + 3]]);
    assert!(ico.len() >= 6 && rd16(0) == 0 && rd16(2) == 1, "ilhota.ico inválido");
    let n = rd16(4) as usize;
    let mut images = Vec::new();
    let mut group = Vec::new();
    u16le(&mut group, 0);
    u16le(&mut group, 1);
    u16le(&mut group, n as u16);
    for i in 0..n {
        let e = 6 + 16 * i;
        let size = rd32(e + 8) as usize;
        let off = rd32(e + 12) as usize;
        images.push(ico[off..off + size].to_vec());
        group.extend_from_slice(&ico[e..e + 8]); // largura, altura, cores, reservado, planos, bits
        u32le(&mut group, size as u32);
        u16le(&mut group, i as u16 + 1);
    }
    (images, group)
}

fn utf16z(s: &str) -> Vec<u8> {
    let mut v = Vec::new();
    for c in s.encode_utf16() {
        u16le(&mut v, c);
    }
    u16le(&mut v, 0);
    v
}

/// Um bloco do VS_VERSIONINFO: wLength, wValueLength, wType, chave, valor, filhos.
fn block(key: &str, value: &[u8], value_len: u16, text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut v = vec![0, 0];
    u16le(&mut v, value_len);
    u16le(&mut v, text as u16);
    v.extend(utf16z(key));
    pad(&mut v, 4);
    v.extend_from_slice(value);
    for c in children {
        pad(&mut v, 4);
        v.extend_from_slice(c);
    }
    let len = v.len() as u16;
    v[0..2].copy_from_slice(&len.to_le_bytes());
    v
}

fn version_info(version: &str) -> Vec<u8> {
    let mut nums = version.split(['.', '-']).map(|p| p.parse::<u16>().unwrap_or(0));
    let (a, b, c) = (nums.next().unwrap_or(0), nums.next().unwrap_or(0), nums.next().unwrap_or(0));
    let mut fixed = Vec::new();
    u32le(&mut fixed, 0xFEEF_04BD); // assinatura
    u32le(&mut fixed, 0x0001_0000); // versão da estrutura
    for _ in 0..2 {
        // arquivo e produto
        u32le(&mut fixed, (a as u32) << 16 | b as u32);
        u32le(&mut fixed, (c as u32) << 16);
    }
    u32le(&mut fixed, 0x3F); // máscara de flags
    u32le(&mut fixed, 0); // flags
    u32le(&mut fixed, 0x0004_0004); // VOS_NT_WINDOWS32
    u32le(&mut fixed, 1); // VFT_APP
    u32le(&mut fixed, 0); // subtipo
    u32le(&mut fixed, 0); // data
    u32le(&mut fixed, 0);
    let full = format!("{a}.{b}.{c}.0");
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", "Ilhota"),
        ("FileDescription", "Ilhota"),
        ("FileVersion", full.as_str()),
        ("InternalName", "ilhota"),
        ("LegalCopyright", "Ilhota"),
        ("OriginalFilename", "ilhota.exe"),
        ("ProductName", "Ilhota"),
        ("ProductVersion", version),
        ("Comments", "Ilha dinâmica, dock e explorador de arquivos"),
    ]
    .iter()
    .map(|(k, val)| {
        let z = utf16z(val);
        block(k, &z, (z.len() / 2) as u16, true, &[])
    })
    .collect();
    let table = block(&format!("{LANG:04X}04B0"), &[], 0, true, &strings);
    let sfi = block("StringFileInfo", &[], 0, true, &[table]);
    let mut tr = Vec::new();
    u16le(&mut tr, LANG as u16);
    u16le(&mut tr, 1200); // Unicode
    let var = block("Translation", &tr, 4, false, &[]);
    let vfi = block("VarFileInfo", &[], 0, true, &[var]);
    block("VS_VERSION_INFO", &fixed, fixed.len() as u16, false, &[sfi, vfi])
}

fn manifest(version: &str) -> String {
    let mut nums = version.split(['.', '-']).map(|p| p.parse::<u16>().unwrap_or(0));
    let v = format!("{}.{}.{}.0", nums.next().unwrap_or(0), nums.next().unwrap_or(0), nums.next().unwrap_or(0));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="Ilhota" version="{v}" processorArchitecture="amd64"/>
  <description>Ilhota</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <!-- Windows 10 e 11 -->
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
</assembly>
"#
    )
}

/// Objeto COFF x86-64 com uma seção `.rsrc`: árvore tipo → id → idioma,
/// entradas de dados (com relocação ADDR32NB) e os dados.
fn coff(res: &[(u32, u32, Vec<u8>)]) -> Vec<u8> {
    let mut types: Vec<u32> = res.iter().map(|r| r.0).collect();
    types.sort();
    types.dedup();
    let dir = |entries: usize| 16 + 8 * entries;
    // posições: raiz, diretórios de id (um por tipo), diretórios de idioma (um por recurso), entradas de dados, dados
    let root = 0usize;
    let mut off = dir(types.len());
    let mut id_dirs = Vec::new();
    for t in &types {
        id_dirs.push(off);
        off += dir(res.iter().filter(|r| r.0 == *t).count());
    }
    // ordem dos recursos dentro da árvore: por tipo, depois id
    let mut order: Vec<usize> = (0..res.len()).collect();
    order.sort_by_key(|&i| (res[i].0, res[i].1));
    let mut lang_dirs = vec![0usize; res.len()];
    for &i in &order {
        lang_dirs[i] = off;
        off += dir(1);
    }
    let mut data_entries = vec![0usize; res.len()];
    for &i in &order {
        data_entries[i] = off;
        off += 16;
    }
    let mut data_offs = vec![0usize; res.len()];
    for &i in &order {
        off = (off + 7) & !7;
        data_offs[i] = off;
        off += res[i].2.len();
    }
    let mut sec = vec![0u8; off];
    let put32 = |s: &mut Vec<u8>, at: usize, x: u32| s[at..at + 4].copy_from_slice(&x.to_le_bytes());
    let put_dir = |s: &mut Vec<u8>, at: usize, n: usize| {
        s[at + 14..at + 16].copy_from_slice(&(n as u16).to_le_bytes()); // só entradas por id
    };
    put_dir(&mut sec, root, types.len());
    for (ti, t) in types.iter().enumerate() {
        put32(&mut sec, root + 16 + 8 * ti, *t);
        put32(&mut sec, root + 16 + 8 * ti + 4, 0x8000_0000 | id_dirs[ti] as u32);
        let mine: Vec<usize> = order.iter().copied().filter(|&i| res[i].0 == *t).collect();
        put_dir(&mut sec, id_dirs[ti], mine.len());
        for (k, &i) in mine.iter().enumerate() {
            let e = id_dirs[ti] + 16 + 8 * k;
            put32(&mut sec, e, res[i].1);
            put32(&mut sec, e + 4, 0x8000_0000 | lang_dirs[i] as u32);
            put_dir(&mut sec, lang_dirs[i], 1);
            put32(&mut sec, lang_dirs[i] + 16, LANG);
            put32(&mut sec, lang_dirs[i] + 20, data_entries[i] as u32);
            // OffsetToData é RVA: o valor aqui é somado ao endereço da seção (relocação)
            put32(&mut sec, data_entries[i], data_offs[i] as u32);
            put32(&mut sec, data_entries[i] + 4, res[i].2.len() as u32);
            sec[data_offs[i]..data_offs[i] + res[i].2.len()].copy_from_slice(&res[i].2);
        }
    }
    let nrel = res.len();
    let raw_ptr = 20 + 40;
    let rel_ptr = raw_ptr + sec.len();
    let sym_ptr = rel_ptr + 10 * nrel;
    let mut o = Vec::new();
    // cabeçalho do arquivo
    u16le(&mut o, 0x8664);
    u16le(&mut o, 1);
    u32le(&mut o, 0);
    u32le(&mut o, sym_ptr as u32);
    u32le(&mut o, 2); // símbolo da seção + registro auxiliar
    u16le(&mut o, 0);
    u16le(&mut o, 0);
    // cabeçalho da seção
    o.extend_from_slice(b".rsrc\0\0\0");
    u32le(&mut o, 0);
    u32le(&mut o, 0);
    u32le(&mut o, sec.len() as u32);
    u32le(&mut o, raw_ptr as u32);
    u32le(&mut o, rel_ptr as u32);
    u32le(&mut o, 0);
    u16le(&mut o, nrel as u16);
    u16le(&mut o, 0);
    u32le(&mut o, 0x4000_0040); // dados inicializados, leitura
    o.extend_from_slice(&sec);
    for &i in &order {
        u32le(&mut o, data_entries[i] as u32);
        u32le(&mut o, 0); // símbolo .rsrc
        u16le(&mut o, 3); // IMAGE_REL_AMD64_ADDR32NB
    }
    // tabela de símbolos: .rsrc (estático, seção 1) + definição da seção
    o.extend_from_slice(b".rsrc\0\0\0");
    u32le(&mut o, 0);
    u16le(&mut o, 1);
    u16le(&mut o, 0);
    o.push(3); // IMAGE_SYM_CLASS_STATIC
    o.push(1);
    u32le(&mut o, sec.len() as u32);
    u16le(&mut o, nrel as u16);
    u16le(&mut o, 0);
    u32le(&mut o, 0);
    u16le(&mut o, 0);
    o.push(0);
    o.extend_from_slice(&[0, 0, 0]);
    // tabela de strings vazia
    u32le(&mut o, 4);
    o
}
