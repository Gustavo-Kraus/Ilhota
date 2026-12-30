//! Propriedades de um arquivo ou pasta, com as permissões clicáveis.

use super::*;
use crate::linux::janelas::{vk, Botao, Evento};
use crate::render::{Align, Shape};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct Propriedades {
    path: PathBuf,
    linhas: Vec<(&'static str, String)>,
    dir: bool,
    modo: u32,
    /// Só o dono muda, e o link não tem permissão própria.
    muda: bool,
    erro: Option<String>,
    tamanho: Arc<Mutex<Option<sizes::Size>>>,
    parar: Arc<AtomicBool>,
    hits: Vec<Rect>,
    quadro: Rect,
}

impl Drop for Propriedades {
    fn drop(&mut self) {
        self.parar.store(true, Ordering::Relaxed);
    }
}

/// Nome do usuário ou grupo `id`.
fn nome_de(arq: &str, id: u32) -> String {
    let t = std::fs::read_to_string(arq).unwrap_or_default();
    let n = t.lines().find(|l| l.split(':').nth(2).is_some_and(|v| v.parse() == Ok(id))).and_then(|l| l.split(':').next()).map(str::to_string);
    n.unwrap_or_else(|| id.to_string())
}

impl Propriedades {
    pub fn novo(p: &Path, avisa: impl Fn() + Send + 'static) -> Result<Propriedades, String> {
        let l = p.symlink_metadata().map_err(|e| fs::motivo(&e))?;
        let m = if l.is_symlink() { p.metadata().unwrap_or_else(|_| l.clone()) } else { l.clone() };
        let ft = |s: i64| fs::date_text((s * 10_000_000 + 116_444_736_000_000_000).max(0) as u64);
        let dir = m.is_dir();
        let tipo = if l.is_symlink() { "Atalho (link simbólico)".into() } else if dir { "Pasta".into() } else { shell::nome_do_tipo(p) };
        let mut linhas = vec![("Tipo", tipo), ("Local", p.parent().map(|d| d.display().to_string()).unwrap_or_default())];
        if let Ok(o) = lixeira::origem(p) {
            linhas.push(("Estava em", o.display().to_string()));
        }
        if let Ok(a) = std::fs::read_link(p) {
            linhas.push(("Aponta para", a.display().to_string()));
        }
        linhas.push(("Tamanho", if dir { "calculando…".into() } else { format!("{} ({} bytes)", fs::size_text(m.len()), m.len()) }));
        linhas.push(("Modificado", ft(m.mtime())));
        linhas.push(("Dono", format!("{} · grupo {}", nome_de("/etc/passwd", m.uid()), nome_de("/etc/group", m.gid()))));
        let eu = unsafe { libc::geteuid() };
        let (tamanho, parar) = (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
        if dir {
            let (t, c, p) = (tamanho.clone(), parar.clone(), p.to_path_buf());
            let _ = std::thread::Builder::new().name("tamanho".into()).spawn(move || {
                let r = sizes::measure(&p, &c);
                *t.lock().unwrap() = Some(r);
                avisa();
            });
        }
        Ok(Propriedades { path: p.to_path_buf(), linhas, dir, modo: m.mode() & 0o7777, muda: !l.is_symlink() && (m.uid() == eu || eu == 0), erro: None, tamanho, parar, hits: Vec::new(), quadro: Rect::default() })
    }

    pub fn desenhar(&mut self, r: &mut Renderer, accent: Color) {
        if let Some(t) = self.tamanho.lock().unwrap().take() {
            if let Some(l) = self.linhas.iter_mut().find(|l| l.0 == "Tamanho") {
                l.1 = format!("{}{} ({} bytes)", if t.complete { "" } else { "mais de " }, fs::size_text(t.bytes), t.bytes);
            }
        }
        let s = r.scale;
        let (tw, th) = (r.width as f32, r.height as f32);
        let (fg, dim) = ([0.94, 0.94, 0.96, 1.0], [0.6, 0.61, 0.66, 1.0]);
        r.round_rect(Rect::new(0.0, 0.0, tw, th), 0.0, [0.0, 0.0, 0.0, 0.45]);
        let w = (460.0 * s).min(tw - 24.0 * s);
        let h = (66.0 + self.linhas.len() as f32 * 26.0 + 186.0) * s;
        let q = Rect::new((tw - w) / 2.0, ((th - h) / 2.0).max(8.0 * s), w, h);
        self.quadro = q;
        r.shadow(&Shape { rect: q, top_r: 14.0 * s, bottom_r: 14.0 * s, ear_r: 0.0 }, 22.0 * s, 0.5);
        r.round_rect(q.inflate(s), 15.0 * s, [1.0, 1.0, 1.0, 0.1]);
        r.round_rect(q, 14.0 * s, [0.15, 0.155, 0.175, 1.0]);
        let (x, iw) = (q.x + 24.0 * s, w - 48.0 * s);
        r.text(&shell::display_name(&self.path), Rect::new(x, q.y + 18.0 * s, iw, 24.0 * s), 15.5 * s, fg, Align::Left, true);
        let mut y = q.y + 54.0 * s;
        for (k, v) in &self.linhas {
            r.text(k, Rect::new(x, y, 92.0 * s, 24.0 * s), 12.5 * s, dim, Align::Left, false);
            r.text(v, Rect::new(x + 96.0 * s, y, iw - 96.0 * s, 24.0 * s), 12.5 * s, fg, Align::Left, false);
            y += 26.0 * s;
        }
        y += 6.0 * s;
        r.hline(x, y, iw, [1.0, 1.0, 1.0, 0.08]);
        y += 8.0 * s;
        self.hits.clear();
        let colunas = ["Ler", "Escrever", if self.dir { "Entrar" } else { "Executar" }];
        let cw = (iw - 96.0 * s) / 3.0;
        for (j, c) in colunas.iter().enumerate() {
            r.text(c, Rect::new(x + 96.0 * s + j as f32 * cw, y, cw, 20.0 * s), 11.5 * s, dim, Align::Left, true);
        }
        y += 22.0 * s;
        for (i, quem) in ["Dono", "Grupo", "Outros"].iter().enumerate() {
            r.text(quem, Rect::new(x, y, 92.0 * s, 26.0 * s), 12.5 * s, dim, Align::Left, false);
            for j in 0..3 {
                let on = self.modo & (0o400 >> (i * 3 + j)) != 0;
                let c = Rect::new(x + 96.0 * s + j as f32 * cw, y + 4.0 * s, 18.0 * s, 18.0 * s);
                let k = if self.muda { 1.0 } else { 0.45 };
                r.round_rect(c, 5.0 * s, if on { [accent[0], accent[1], accent[2], k] } else { [1.0, 1.0, 1.0, 0.16 * k] });
                if on {
                    r.icon(G_CHECK, c, 10.0 * s, [1.0; 4]);
                }
                self.hits.push(Rect::new(c.x - 4.0 * s, y, 60.0 * s, 26.0 * s));
            }
            y += 26.0 * s;
        }
        if let Some(e) = &self.erro {
            r.text(e, Rect::new(x, q.y + h - 48.0 * s, iw - 104.0 * s, 32.0 * s), 12.0 * s, [1.0, 0.55, 0.53, 1.0], Align::Left, false);
        }
        let b = Rect::new(q.x + w - 116.0 * s, q.y + h - 48.0 * s, 96.0 * s, 32.0 * s);
        r.round_rect(b, 8.0 * s, [1.0, 1.0, 1.0, 0.1]);
        r.text("Fechar", b, 13.0 * s, fg, Align::Center, false);
        self.hits.push(b);
    }

    /// `true` = fechar.
    pub fn evento(&mut self, e: &Evento) -> bool {
        match *e {
            Evento::Tecla { vk: vk::ESCAPE | vk::RETURN, .. } => true,
            Evento::Apertar { x, y, botao: Botao::Esq, .. } => match self.hits.iter().position(|r| r.contains(x, y)) {
                Some(9) => true,
                Some(i) if self.muda => {
                    let novo = self.modo ^ (0o400 >> i);
                    match std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(novo)) {
                        Ok(()) => (self.modo, self.erro) = (novo, None),
                        Err(e) => self.erro = Some(format!("Não mudou: {}", fs::motivo(&e))),
                    }
                    false
                }
                _ => !self.quadro.contains(x, y),
            },
            _ => false,
        }
    }
}
