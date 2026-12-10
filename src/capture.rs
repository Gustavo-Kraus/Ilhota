//! Captura rápida: abre o recorte do Windows (`ms-screenclip:`) e, quando a
//! imagem chega na área de transferência, salva em PNG em `Imagens\Ilhota` para
//! a Prateleira.

use std::path::PathBuf;
use windows::core::HSTRING;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// Pasta das capturas: `Imagens\Ilhota` (a pasta Imagens do usuário, mesmo se redirecionada, ex. OneDrive).
pub fn dir() -> PathBuf {
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    crate::explorer::fs::known_folder(&windows::Win32::UI::Shell::FOLDERID_Pictures).unwrap_or_else(|| home.join("Pictures")).join("Ilhota")
}

/// Bytes de um formato da área de transferência.
fn clipboard_bytes(format: u32) -> Option<Vec<u8>> {
    use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard};
    use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    unsafe {
        IsClipboardFormatAvailable(format).ok()?;
        OpenClipboard(None).ok()?;
        let out = (|| {
            let h = GetClipboardData(format).ok()?;
            let g = windows::Win32::Foundation::HGLOBAL(h.0);
            // tamanho antes do lock: se sair por aqui, não fica memória travada
            let size = GlobalSize(g);
            if size < 40 {
                return None;
            }
            let p = GlobalLock(g) as *const u8;
            if p.is_null() {
                return None;
            }
            let bytes = std::slice::from_raw_parts(p, size).to_vec();
            let _ = GlobalUnlock(g);
            Some(bytes)
        })();
        let _ = CloseClipboard();
        out
    }
}

/// PNG pronto (o recorte do Windows 11 também coloca nesse formato).
fn clipboard_png() -> Option<Vec<u8>> {
    use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
    let f = unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) };
    let b = clipboard_bytes(f)?;
    b.starts_with(b"\x89PNG").then_some(b)
}

/// Imagem da área de transferência (CF_DIB ou CF_DIBV5) como um arquivo .bmp completo.
fn clipboard_bmp() -> Option<Vec<u8>> {
    let dib = clipboard_bytes(8 /* CF_DIB */).or_else(|| clipboard_bytes(17 /* CF_DIBV5 */))?;
    {
        // cabeçalho do arquivo: onde começam os pixels = 14 + cabeçalho + máscaras + paleta
        let hdr = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
        let bits = u16::from_le_bytes(dib[14..16].try_into().ok()?) as usize;
        let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
        let used = u32::from_le_bytes(dib[32..36].try_into().ok()?) as usize;
        let masks = if hdr == 40 && compression == 3 { 12 } else { 0 };
        let palette = if bits <= 8 { (if used > 0 { used } else { 1 << bits }) * 4 } else { used * 4 };
        let off = 14 + hdr + masks + palette;
        let mut file = Vec::with_capacity(14 + dib.len());
        file.extend_from_slice(b"BM");
        file.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
        file.extend_from_slice(&[0, 0, 0, 0]);
        file.extend_from_slice(&(off as u32).to_le_bytes());
        file.extend_from_slice(&dib);
        Some(file)
    }
}

fn bmp_to_png(bmp: &[u8], path: &std::path::Path) -> windows::core::Result<()> {
    unsafe {
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let input = wic.CreateStream()?;
        input.InitializeFromMemory(bmp)?;
        let dec = wic.CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        // sem alfa: o recorte vem com alfa zerado em algumas versões
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&frame, &GUID_WICPixelFormat24bppBGR, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        let (mut w, mut h) = (0, 0);
        conv.GetSize(&mut w, &mut h)?;
        let out = wic.CreateStream()?;
        out.InitializeFromFilename(&HSTRING::from(path.as_os_str()), 0x40000000 /* GENERIC_WRITE */)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        enc.Initialize(&out, WICBitmapEncoderNoCache)?;
        let mut fr = None;
        enc.CreateNewFrame(&mut fr, std::ptr::null_mut())?;
        let fr = fr.ok_or_else(windows::core::Error::empty)?;
        fr.Initialize(None)?;
        fr.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat24bppBGR;
        fr.SetPixelFormat(&mut fmt)?;
        fr.WriteSource(&conv, std::ptr::null())?;
        fr.Commit()?;
        enc.Commit()?;
    }
    Ok(())
}

/// A imagem da área de transferência como arquivo (PNG ou BMP), sem salvar.
pub fn clipboard_image() -> Option<Vec<u8>> {
    clipboard_png().or_else(clipboard_bmp)
}

/// Salva a imagem da área de transferência. `None` = não tem imagem lá.
pub fn save_clipboard_image(stamp: &str) -> Option<PathBuf> {
    let d = dir();
    std::fs::create_dir_all(&d).ok()?;
    let png = d.join(format!("Captura {stamp}.png"));
    if let Some(bytes) = clipboard_png() {
        std::fs::write(&png, bytes).ok()?;
        return Some(png);
    }
    let bmp = clipboard_bmp()?;
    if bmp_to_png(&bmp, &png).is_ok() {
        return Some(png);
    }
    let _ = std::fs::remove_file(&png);
    // WIC falhou: guarda o bitmap como veio
    let alt = d.join(format!("Captura {stamp}.bmp"));
    std::fs::write(&alt, bmp).ok()?;
    Some(alt)
}

#[cfg(test)]
mod live {
    /// Precisa de uma imagem na área de transferência antes.
    #[test]
    #[ignore]
    fn clipboard_to_file() {
        let p = super::save_clipboard_image("teste-automatico");
        println!("captura = {p:?}");
        if let Some(p) = p {
            let b = std::fs::read(&p).unwrap();
            println!("bytes = {} · png = {}", b.len(), b.starts_with(b"\x89PNG"));
            let _ = std::fs::remove_file(p);
        }
    }
}
