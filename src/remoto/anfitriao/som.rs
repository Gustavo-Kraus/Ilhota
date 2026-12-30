//! O que sai na caixa de som, em blocos de 5 ms (WASAPI loopback). O som continua tocando aqui também.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;

/// 240 amostras estéreo de 16 bits.
const BLOCO: usize = 960;

/// Junta os pedaços do Windows em blocos inteiros.
#[derive(Default)]
struct Blocos(Vec<u8>);

impl Blocos {
    fn por(&mut self, p: &[u8], mut f: impl FnMut(&[u8])) {
        self.0.extend_from_slice(p);
        let n = self.0.len() / BLOCO * BLOCO;
        self.0[..n].chunks(BLOCO).for_each(&mut f);
        self.0.drain(..n);
    }
}

/// Ocupa a thread até `parar`. Trocar a saída padrão ou tirar o fone recomeça na nova.
pub fn rodar(parar: &AtomicBool, mut f: impl FnMut(&[u8])) {
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let mut avisei = false;
    while !parar.load(Ordering::Relaxed) {
        if let Err(e) = capturar(parar, &mut f) {
            if !std::mem::replace(&mut avisei, true) {
                crate::log(&format!("remoto: som: {}", e.message()));
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

fn capturar(parar: &AtomicBool, f: &mut impl FnMut(&[u8])) -> windows::core::Result<()> {
    unsafe {
        let lista: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let id = || -> windows::core::Result<String> {
            let p = lista.GetDefaultAudioEndpoint(eRender, eConsole)?.GetId()?;
            let s = p.to_string().unwrap_or_default();
            CoTaskMemFree(Some(p.0 as _));
            Ok(s)
        };
        let atual = id()?;
        let c: IAudioClient = lista.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
        let formato = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_PCM as u16, nChannels: 2, nSamplesPerSec: 48_000, nAvgBytesPerSec: 192_000, nBlockAlign: 4, wBitsPerSample: 16, cbSize: 0 };
        c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 200_000, 0, &formato, None)?;
        let cap: IAudioCaptureClient = c.GetService()?;
        c.Start()?;
        let (mut blocos, mut conferi) = (Blocos::default(), Instant::now());
        while !parar.load(Ordering::Relaxed) {
            while cap.GetNextPacketSize()? > 0 {
                let (mut p, mut n, mut marcas) = (std::ptr::null_mut(), 0, 0);
                cap.GetBuffer(&mut p, &mut n, &mut marcas, None, None)?;
                // silêncio não precisa viajar
                if marcas & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 == 0 && !p.is_null() {
                    blocos.por(std::slice::from_raw_parts(p, n as usize * 4), &mut *f);
                }
                cap.ReleaseBuffer(n)?;
            }
            if conferi.elapsed() > Duration::from_secs(1) {
                conferi = Instant::now();
                if id()? != atual {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        c.Stop()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn blocos_inteiros_e_em_ordem() {
        let dados: Vec<u8> = (0..BLOCO * 3 + 7).map(|i| (i % 251) as u8).collect();
        let (mut b, mut saiu, mut n) = (Blocos::default(), Vec::new(), 0);
        for p in dados.chunks(401) {
            b.por(p, |x| {
                assert_eq!(x.len(), BLOCO);
                saiu.extend_from_slice(x);
                n += 1;
            });
        }
        assert_eq!((n, &saiu[..]), (3, &dados[..BLOCO * 3]));
        assert_eq!(b.0.len(), 7);
    }
}
