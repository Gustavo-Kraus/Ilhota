//! Texto de uma imagem, pelo Tesseract (no lugar do OCR do Windows).

use std::io::Write;
use std::process::{Command, Stdio};

pub const WM_OCR: u32 = crate::platform::WM_APP + 73;

pub fn recognize(bytes: &[u8]) -> Result<String, String> {
    let falta = "Instale o Tesseract e o português: pacotes tesseract e tesseract-data-por";
    let tem = Command::new("tesseract").arg("--list-langs").output().map_err(|_| falta.to_string())?;
    let tem = String::from_utf8_lossy(&tem.stdout).to_string() + &String::from_utf8_lossy(&tem.stderr);
    let langs = linguas(&tem).ok_or(falta)?;
    let mut f = Command::new("tesseract").args(["stdin", "stdout", "-l", &langs, "--dpi", "144"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let mut cano = f.stdin.take().ok_or("sem entrada")?;
    let b = bytes.to_vec();
    let t = std::thread::spawn(move || cano.write_all(&b));
    let o = f.wait_with_output().map_err(|e| e.to_string())?;
    let _ = t.join();
    if !o.status.success() {
        return Err("o Tesseract não leu a imagem".into());
    }
    Ok(String::from_utf8_lossy(&o.stdout).lines().map(str::trim_end).collect::<Vec<_>>().join("\n").trim().to_string())
}

/// Português e inglês, os que houver; senão o primeiro instalado.
fn linguas(lista: &str) -> Option<String> {
    let l: Vec<&str> = lista.lines().skip(1).map(str::trim).filter(|l| !l.is_empty() && !["osd", "equ"].contains(l)).collect();
    let boas: Vec<&str> = ["por", "eng"].into_iter().filter(|k| l.contains(k)).collect();
    if boas.is_empty() { l.first().map(|s| s.to_string()) } else { Some(boas.join("+")) }
}

#[cfg(test)]
#[test]
fn escolhe_as_linguas() {
    assert_eq!(linguas("List of (3):\neng\nosd\npor\n").as_deref(), Some("por+eng"));
    assert_eq!(linguas("List of (2):\nafr\nosd\n").as_deref(), Some("afr"));
    assert_eq!(linguas("List of (1):\nosd\n"), None);
}
