//! Compactar e extrair no Linux, pelos programas do sistema (`shell_linux.rs`). Mesma interface de `arquivos.rs`.

use std::path::{Path, PathBuf};

use super::{batch::unique, shell};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Formato {
    Zip,
}

impl Formato {
    pub const TODOS: &'static [Formato] = &[Formato::Zip];

    pub fn ext(self) -> &'static str {
        "zip"
    }

    /// Qualquer compactado que dê para extrair, não só o .zip.
    pub fn de(p: &Path) -> Option<Formato> {
        shell::compactado(p).then_some(Formato::Zip)
    }
}

#[derive(Clone, Copy)]
pub enum Pedido {
    Compactar(Formato),
    Extrair,
    /// Imagens para PNG (`true`) ou JPG.
    Converter(bool),
}

pub fn compactar(f: Formato, folder: &Path, items: &[PathBuf]) -> Result<PathBuf, String> {
    let nome = match items {
        [um] if um.is_dir() => um.file_name(),
        [um] => um.file_stem(),
        _ => folder.file_name(),
    };
    let nome = nome.map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Arquivos".into());
    let out = unique(folder.join(format!("{nome}.{}", f.ext())));
    shell::compactar(folder, items, &out).map(|()| out)
}

pub fn extrair(file: &Path) -> Result<PathBuf, String> {
    let folder = file.parent().ok_or("sem pasta")?;
    let stem = file.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Extraído".into());
    let stem = stem.strip_suffix(".tar").map(str::to_string).unwrap_or(stem);
    let dest = unique(folder.join(stem));
    std::fs::create_dir(&dest).map_err(|e| e.to_string())?;
    shell::extrair(file, &dest).map(|()| dest)
}
