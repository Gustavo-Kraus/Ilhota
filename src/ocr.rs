//! Texto da tela: o recorte do Windows coloca a imagem na área de transferência
//! e o reconhecimento de texto que já vem no Windows (Windows.Media.Ocr) lê.
//! Tudo no PC, nada sai para a internet.

use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

pub const WM_OCR: u32 = crate::platform::WM_APP + 73;

/// Lê o texto de uma imagem (PNG ou BMP). Bloqueia: rode numa thread.
pub fn recognize(bytes: &[u8]) -> Result<String, String> {
    unsafe {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    // sem pacote de idioma com OCR o Windows recusa: mensagem clara em vez do erro cru
    let eng = OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| "Instale um pacote de idioma com OCR nas configurações do Windows.".to_string())?;
    let run = || -> windows::core::Result<String> {
        let stream = InMemoryRandomAccessStream::new()?;
        let w = DataWriter::CreateDataWriter(&stream)?;
        w.WriteBytes(bytes)?;
        w.StoreAsync()?.get()?;
        w.FlushAsync()?.get()?;
        w.DetachStream()?;
        stream.Seek(0)?;
        let dec = BitmapDecoder::CreateAsync(&stream)?.get()?;
        let bmp = dec.GetSoftwareBitmapConvertedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied)?.get()?;
        let res = eng.RecognizeAsync(&bmp)?.get()?;
        let mut lines = Vec::new();
        for l in res.Lines()? {
            lines.push(l.Text()?.to_string());
        }
        Ok(lines.join("\r\n"))
    };
    run().map_err(|e| {
        let m = e.message().to_string();
        if m.is_empty() { format!("{:?}", e.code()) } else { m }
    })
}

#[cfg(test)]
mod live {
    /// `cargo test ocr -- --ignored --nocapture`: lê um PNG de teste se existir.
    #[test]
    #[ignore]
    fn read_png() {
        let p = std::env::var("ILHOTA_OCR_PNG").unwrap_or_default();
        if let Ok(b) = std::fs::read(&p) {
            println!("{:?}", super::recognize(&b));
        }
    }
}
