//! Captura de um pedaço da tela (Spectacle) e leitura do texto dela (Tesseract).

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// Onde ficam as capturas: `Imagens/Ilhota`.
pub fn dir() -> PathBuf {
    super::pastas::de("PICTURES").unwrap_or_else(super::pastas::casa).join("Ilhota")
}

static IMAGEM: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// Abre o recorte do KDE; o resultado chega na ilha como se tivesse sido copiado.
pub fn recortar() {
    let _ = std::thread::Builder::new().name("captura".into()).spawn(move || {
        *IMAGEM.lock().unwrap() = None;
        // XDG_RUNTIME_DIR é memória e só do usuário: a captura não passa pelo disco
        let d = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let arq = d.join(format!("ilhota-captura-{}.png", std::process::id()));
        let r = Command::new("spectacle").args(["-r", "-b", "-n", "-o"]).arg(&arq).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        if let Err(e) = r {
            crate::log(&format!("captura: o Spectacle não abriu: {e}"));
        }
        let png = std::fs::read(&arq).ok().filter(|b| b.starts_with(b"\x89PNG"));
        let _ = std::fs::remove_file(&arq);
        let ok = png.is_some();
        *IMAGEM.lock().unwrap() = png;
        crate::platform::post(0, if ok { crate::WM_CLIPBOARDUPDATE } else { super::ilha::WM_SEM_CAPTURA }, 0, 0);
    });
}

/// A lupa do KWin: a pessoa clica num ponto e a cor volta para a ilha.
pub fn cor() {
    let _ = std::thread::Builder::new().name("conta-gotas".into()).spawn(|| {
        let r = zbus::blocking::Connection::session().and_then(|c| c.call_method(Some("org.kde.KWin"), "/ColorPicker", Some("org.kde.kwin.ColorPicker"), "pick", &()));
        let cor = r.and_then(|m| Ok(m.body().deserialize::<(u32,)>()?.0));
        let (wp, lp) = cor.map_or((0, 0), |c| (1, (c & 0xff_ffff) as isize));
        crate::platform::post(0, super::ilha::WM_COR, wp, lp);
    });
}

/// A imagem do último recorte (uma vez só).
pub fn clipboard_image() -> Option<Vec<u8>> {
    IMAGEM.lock().unwrap().take()
}

pub fn save_clipboard_image(stamp: &str) -> Option<PathBuf> {
    let png = clipboard_image()?;
    std::fs::create_dir_all(dir()).ok()?;
    let p = dir().join(format!("Captura {stamp}.png"));
    std::fs::write(&p, png).ok()?;
    Some(p)
}
