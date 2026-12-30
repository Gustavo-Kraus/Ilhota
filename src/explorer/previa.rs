//! Painel de prévia: a do Windows (outra janela), texto, o que tem na pasta e a
//! visualização rápida (espaço).

use super::*;

/// Lê a pasta para a prévia: pastas primeiro, em ordem natural. Não abre os
/// arquivos (nada do OneDrive é baixado).
fn folder_peek(dir: &Path, onedrive: &[PathBuf], show_hidden: bool) -> FolderPeek {
    match fs::list(dir, onedrive) {
        Ok(mut items) => {
            items.retain(|e| show_hidden || !e.hidden());
            fs::sort(&mut items, fs::SortKey::Name, false, &|_| String::new());
            let dirs = items.iter().filter(|e| e.is_dir).count();
            let bytes = items.iter().filter(|e| !e.is_dir).map(|e| e.size).sum();
            FolderPeek { dirs, files: items.len() - dirs, bytes, items, err: None }
        }
        Err(e) => FolderPeek { items: Vec::new(), dirs: 0, files: 0, bytes: 0, err: Some(e) },
    }
}

impl Explorer {
    // ---------- prévia ----------

    pub(super) fn close_preview(&mut self) {
        self.preview = None;
        if let PreviewKind::Thumb(k) = &self.preview_kind {
            let k = k.clone();
            self.r.remove_image(&k);
        }
        self.preview_kind = PreviewKind::Nothing;
        self.preview_path = None;
    }

    pub(super) fn update_preview(&mut self, allow_download: bool) {
        if (!self.show_preview && !self.look) || self.layout().preview.w <= 0.0 {
            self.close_preview();
            return;
        }
        if self.multi.len() > 1 {
            self.close_preview();
            self.preview_kind = PreviewKind::Many;
            self.invalidate();
            return;
        }
        let Some(e) = self.focused().cloned() else {
            self.close_preview();
            self.invalidate();
            return;
        };
        if self.preview_path.as_ref() == Some(&e.path) && !allow_download {
            return;
        }
        self.close_preview();
        self.preview_path = Some(e.path.clone());
        if e.is_dir {
            self.preview_kind = PreviewKind::Folder(Box::new(folder_peek(&e.path, &self.onedrive_roots, self.show_hidden)));
        } else if e.cloud == Cloud::Online && !allow_download {
            self.preview_kind = PreviewKind::Cloud;
        } else if let Some(p) = self.previa_do_sistema(&e) {
            self.preview = Some(p);
            self.preview_kind = PreviewKind::Handler;
        } else if let Some(lines) = text_preview(&e) {
            self.preview_kind = PreviewKind::Text(lines);
        } else {
            // miniatura na thread de ícones (o shell pode levar segundos): chega por icone_chegou
            let key = format!("t:{}", e.path.display());
            let tam = if self.look { self.layout().preview.w as i32 } else { (PREV_W * self.s) as i32 };
            self.icones.pedir(&key, super::icones::Pedido::Miniatura { path: e.path.clone(), tam, so_cache: false });
            self.preview_kind = PreviewKind::Thumb(key);
        }
        self.invalidate();
    }

    /// Área (em px do cliente) onde o manipulador de prévia do Windows desenha.
    pub(super) fn preview_host_rect(&self) -> RECT {
        let p = self.layout().preview;
        let pad = 12.0 * self.s;
        RECT {
            left: (p.x + pad) as i32,
            top: (p.y + PREV_HEAD * self.s) as i32,
            right: (p.x + p.w - pad) as i32,
            bottom: (p.y + p.h - 120.0 * self.s).max(p.y + PREV_HEAD * self.s + 10.0) as i32,
        }
    }

    /// Liga/desliga a visualização rápida (reabre a prévia no tamanho novo).
    pub(super) fn set_look(&mut self, on: bool) {
        if self.look == on {
            return;
        }
        if on && self.focused().is_none() {
            return;
        }
        self.look = on;
        self.close_preview();
        self.preview_path = None;
        self.update_preview(false);
        self.invalidate();
    }

    pub(super) fn set_preview_visible(&mut self, on: bool) {
        self.show_preview = on;
        if on {
            self.preview_path = None;
            self.update_preview(false);
        } else {
            self.close_preview();
        }
        self.invalidate();
    }
}

#[cfg(windows)]
const TEXT_EXT: &[&str] = &[
    "txt", "md", "log", "csv", "json", "toml", "yaml", "yml", "xml", "ini", "cfg", "conf", "rs", "py", "js", "ts", "tsx", "jsx", "css", "scss", "html", "htm", "c", "h", "cpp", "hpp", "cs", "java", "go", "kt", "sh", "ps1", "bat", "cmd", "sql", "lua", "env", "gitignore",
];

/// Primeiras linhas, se for um arquivo de texto.
pub(crate) fn text_preview(e: &Entry) -> Option<Vec<String>> {
    // aqui vale o conteúdo, não a extensão; e só arquivo comum (abrir um cano travaria)
    #[cfg(target_os = "linux")]
    if !std::fs::metadata(&e.path).is_ok_and(|m| m.is_file()) || matches!(e.ext.as_str(), "svg" | "pdf") {
        return None;
    }
    #[cfg(windows)]
    let ext = if e.ext.is_empty() { e.name.trim_start_matches('.').to_lowercase() } else { e.ext.clone() };
    #[cfg(windows)]
    if !TEXT_EXT.contains(&ext.as_str()) || e.size > 4 * 1024 * 1024 {
        return None;
    }
    use std::io::Read;
    let mut f = std::fs::File::open(&e.path).ok()?;
    let mut buf = vec![0u8; 64 * 1024];
    let n = f.read(&mut buf).ok()?;
    buf.truncate(n);
    #[cfg(target_os = "linux")]
    if !shell::parece_texto(&buf) {
        return None;
    }
    let text = String::from_utf8_lossy(&buf);
    Some(text.lines().take(400).map(|l| l.replace('\t', "    ")).collect())
}
