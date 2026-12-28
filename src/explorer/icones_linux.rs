//! Ícones (do tema) e miniaturas do Linux, carregados na thread do `Carregador`.

use super::icones::{proximo, Carregador, Fila, Pedido};
use super::{fs, miniaturas, shell};
use crate::linux::programas;
use crate::render::carregar_icone;
use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use tiny_skia::Pixmap;

pub struct Resposta {
    pub chave: String,
    pub ger: u64,
    pub img: Option<Pixmap>,
    /// (extensão, nome do tipo), quando veio junto com o ícone.
    pub tipo: Option<(String, String)>,
}

/// O que chegou e a janela ainda não pegou.
pub type Entrega = Arc<Mutex<Vec<Resposta>>>;

pub fn carregador(entrega: Entrega, avisa: impl Fn() + Send + Clone + 'static) -> Carregador {
    Carregador::com(move |filas, ger| {
        // a miniatura de um vídeo leva segundos: os ícones têm uma thread só deles
        let (f, g, e, a) = (filas.clone(), ger.clone(), entrega.clone(), avisa.clone());
        let _ = std::thread::Builder::new().name("explorer-icones-2".into()).spawn(move || atender(f, g, true, e, a));
        atender(filas, ger, false, entrega, avisa);
    })
}

fn atender(filas: Fila, ger: Arc<AtomicU64>, so_icones: bool, entrega: Entrega, avisa: impl Fn()) {
    while let Some((g, chave, p)) = proximo(&filas, &ger, so_icones) {
        // um arquivo estranho que derrube o leitor não pode deixar a janela esperando
        let r = std::panic::catch_unwind(|| carregar(&chave, p)).unwrap_or_default();
        entrega.lock().unwrap().push(Resposta { chave, ger: g, img: r.0, tipo: r.1 });
        avisa();
    }
}

fn carregar(chave: &str, p: Pedido) -> (Option<Pixmap>, Option<(String, String)>) {
    match p {
        Pedido::Icone { path, is_dir, ext, px } => {
            let arq = if chave.starts_with("d:") { do_disco(&path, px) } else { do_item(&path, is_dir, px) };
            (arq.and_then(|a| carregar_icone(&a, px)), ext.map(|e| (e, shell::nome_do_tipo(&path))))
        }
        Pedido::Miniatura { path, tam, so_cache } => (miniaturas::carregar(&path, tam.max(16) as u32, so_cache), None),
    }
}

fn do_disco(p: &Path, px: u32) -> Option<std::path::PathBuf> {
    let nome = if super::unidades::removivel(p) { "drive-removable-media" } else { "drive-harddisk" };
    programas::icone(nome, px).or_else(|| programas::icone("folder", px))
}

fn do_item(p: &Path, dir: bool, px: u32) -> Option<std::path::PathBuf> {
    if dir {
        return programas::icone(fs::icone_de_pasta(p), px).or_else(|| programas::icone_de_arquivo(p, true, px));
    }
    if p.extension().is_some_and(|e| e == "desktop") {
        // o ícone do próprio programa
        let txt = std::fs::read_to_string(p).unwrap_or_default();
        if let Some(i) = crate::linux::terminal::valor_ini(&txt, "Desktop Entry", "Icon").and_then(|n| programas::icone(&n, px)) {
            return Some(i);
        }
    }
    let m = shell::mime_de(p);
    programas::icone(&m.replace('/', "-"), px).or_else(|| if m == "text/plain" { programas::icone("text-x-generic", px) } else { None }).or_else(|| programas::icone_de_arquivo(p, false, px))
}
