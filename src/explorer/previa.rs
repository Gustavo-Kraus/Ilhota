//! Painel de prévia: a do Windows (outra janela), texto, o que tem na pasta e a
//! visualização rápida (espaço).

use super::*;

/// Lê a pasta para a prévia: pastas primeiro, em ordem natural. Não abre os
/// arquivos (nada do OneDrive é baixado).
fn folder_peek(dir: &Path, onedrive: &[PathBuf], show_hidden: bool) -> FolderPeek {
    match fs::list(dir, onedrive) {
        Ok(mut items) => {
            items.retain(|e| show_hidden || !e.hidden());
            fs::sort(&mut items, fs::SortKey::Name, false, &|_| "");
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
        self.espiando = None;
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
            self.espiar(&e.path);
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

    /// Prévia de pasta. A leitura é noutra thread: pasta enorme ou de rede não trava a janela.
    fn espiar(&mut self, dir: &Path) {
        if fs::is_shell(dir) {
            self.preview_kind = PreviewKind::Folder(Box::new(folder_peek(dir, &self.onedrive_roots, self.show_hidden)));
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (d, roots, ocultos, avisa) = (dir.to_path_buf(), self.onedrive_roots.clone(), self.show_hidden, self.avisador());
        let _ = std::thread::Builder::new().name("explorer-previa".into()).spawn(move || {
            let _ = tx.send(folder_peek(&d, &roots, ocultos));
            avisa(WM_LISTA, 0);
        });
        self.preview_kind = PreviewKind::Lendo;
        #[cfg(windows)]
        let ms = if OFFSCREEN.with(|o| o.get()) { 60_000 } else { 40 };
        #[cfg(target_os = "linux")]
        let ms = 40;
        // quase toda pasta chega aqui dentro: sem piscar o "Carregando"
        match rx.recv_timeout(std::time::Duration::from_millis(ms)) {
            Ok(p) => self.preview_kind = PreviewKind::Folder(Box::new(p)),
            Err(_) => {
                self.espiando = Some(rx);
                self.timer(T_LISTA, 500);
            }
        }
    }

    pub(super) fn espiada_chegou(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.espiando else { return };
        self.preview_kind = match rx.try_recv() {
            Ok(p) => PreviewKind::Folder(Box::new(p)),
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => PreviewKind::None,
        };
        self.espiando = None;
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
        self.painel_filtros &= !on;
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

/// UTF-8, UTF-16 (com a marca no começo) ou o ANSI de programas antigos (Windows-1252).
fn decodifica(b: &[u8]) -> String {
    let u16s = |b: &[u8], f: fn([u8; 2]) -> u16| String::from_utf16_lossy(&b.chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>());
    match b {
        [0xFF, 0xFE, r @ ..] => return u16s(r, u16::from_le_bytes),
        [0xFE, 0xFF, r @ ..] => return u16s(r, u16::from_be_bytes),
        _ => {}
    }
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    match std::str::from_utf8(b) {
        Ok(t) => t.into(),
        // só a última letra foi cortada pelo limite de leitura
        Err(e) if e.error_len().is_none() => String::from_utf8_lossy(&b[..e.valid_up_to()]).into(),
        Err(_) => {
            const ALTOS: [char; 32] = ['€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ'];
            b.iter().map(|&c| if (0x80..0xA0).contains(&c) { ALTOS[c as usize - 0x80] } else { c as char }).collect()
        }
    }
}

#[cfg(test)]
mod testes {
    use super::decodifica;

    #[test]
    fn texto_em_varias_codificacoes() {
        let u = |f: fn(u16) -> [u8; 2], marca: [u8; 2]| marca.into_iter().chain("ação".encode_utf16().flat_map(f)).collect::<Vec<u8>>();
        assert_eq!(decodifica("ação".as_bytes()), "ação");
        assert_eq!(decodifica(b"\xEF\xBB\xBFa"), "a");
        assert_eq!(decodifica(&u(u16::to_le_bytes, [0xFF, 0xFE])), "ação");
        assert_eq!(decodifica(&u(u16::to_be_bytes, [0xFE, 0xFF])), "ação");
        assert_eq!(decodifica(b"a\xE7\xE3o \x80 \x96"), "ação € –");
        // cortado no meio do "ã": continua UTF-8
        assert_eq!(decodifica(&"açã".as_bytes()[..4]), "aç");
    }
}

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
    let text = decodifica(&buf);
    Some(text.lines().take(400).map(|l| l.replace('\t', "    ")).collect())
}
