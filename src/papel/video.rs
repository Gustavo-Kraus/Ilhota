//! Vídeo em laço sem engasgo: duas cópias do `IMFMediaEngine`, a segunda parada no quadro 0.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use windows::core::{implement, Interface, BSTR};
use windows::Win32::Foundation::{E_FAIL, RECT, S_OK};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

use super::imagem::Pintor;
use super::motor::{textura, Fonte, Quadro};

const SEM_CODEC: &str = "Este vídeo precisa de um codec que o Windows não tem. Converta para MP4 (H.264).";
const SEM_IMAGEM: &str = "Só encontrei som neste arquivo. Se for um vídeo, converta para MP4 (H.264).";
const DEMOROU: &str = "O vídeo demorou demais para abrir.";
const PRAZO: Duration = Duration::from_secs(8);
/// Folga antes do fim em que a outra cópia assume, em segundos de vídeo.
const FOLGA: f64 = 0.012;
const DISSOLVER: f64 = 0.5;
/// Sem dissolver (vídeo curto), a outra cópia parte um pouco antes e escondida: o `Play` leva mais que um quadro.
const PARTIDA: f64 = 0.05;

/// O código do erro (`MF_MEDIA_ENGINE_ERR`), ou 0.
#[implement(IMFMediaEngineNotify)]
struct Aviso(Arc<AtomicU32>);

impl IMFMediaEngineNotify_Impl for Aviso_Impl {
    fn EventNotify(&self, evento: u32, a: usize, _: u32) -> windows::core::Result<()> {
        if evento == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
            self.0.store((a as u32).max(1), Ordering::SeqCst);
        }
        Ok(())
    }
}

fn mensagem(codigo: u32) -> &'static str {
    let codigo = codigo as i32;
    if codigo == MF_MEDIA_ENGINE_ERR_DECODE.0 || codigo == MF_MEDIA_ENGINE_ERR_SRC_NOT_SUPPORTED.0 {
        SEM_CODEC
    } else {
        "Não consegui ler este vídeo."
    }
}

struct Copia {
    motor: IMFMediaEngine,
    erro: Arc<AtomicU32>,
    tex: Option<(ID3D11Texture2D, ID3D11ShaderResourceView)>,
    /// A textura tem um quadro desta passada (e não o fim da anterior).
    fresca: bool,
}

impl Drop for Copia {
    fn drop(&mut self) {
        // sem isto o motor do Media Foundation continua vivo, decodificando e tocando
        unsafe {
            let _ = self.motor.Shutdown();
        }
    }
}

impl Copia {
    /// Copia o quadro novo, se houver (`forcar`: o que estiver parado nela).
    fn buscar(&mut self, forcar: bool, tam: (u32, u32)) -> windows::core::Result<bool> {
        let mut pts = 0i64;
        // `S_FALSE` (sem quadro novo) vira `Ok` no crate: olhar o HRESULT cru
        let novo = unsafe { (Interface::vtable(&self.motor).OnVideoStreamTick)(Interface::as_raw(&self.motor), &mut pts) } == S_OK;
        if !novo && !(forcar && unsafe { self.motor.GetReadyState() } >= MF_MEDIA_ENGINE_READY_HAVE_CURRENT_DATA.0 as u16) {
            return Ok(false);
        }
        let Some((tex, _)) = &self.tex else { return Ok(false) };
        let destino = RECT { left: 0, top: 0, right: tam.0 as i32, bottom: tam.1 as i32 };
        match unsafe { self.motor.TransferVideoFrame(tex, None, &destino, None) } {
            Ok(()) => self.fresca = true,
            // no quadro forçado o motor pode ainda não ter o que entregar
            Err(e) if novo => return Err(e),
            Err(_) => return Ok(false),
        }
        Ok(true)
    }
}

pub struct Video {
    copias: [Copia; 2],
    ativa: usize,
    pintor: Pintor,
    tam: (u32, u32),
    pausado: bool,
    volume: f32,
    ritmo: f32,
    misturando: bool,
    /// Nada desenhado ainda: vale o quadro parado.
    primeiro: bool,
    /// Falso só no teste, para exercitar a troca seca dos vídeos curtos num vídeo longo.
    dissolver: bool,
    #[cfg(test)]
    voltas: u32,
}

fn iniciar_mf() -> Result<(), String> {
    static MF: OnceLock<Result<(), String>> = OnceLock::new();
    MF.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(|e| format!("o Media Foundation não iniciou: {e}"))).clone()
}

/// Uma cópia parada no começo, muda.
fn copia(fabrica: &IMFMediaEngineClassFactory, gerente: &IMFDXGIDeviceManager, caminho: &BSTR) -> windows::core::Result<Copia> {
    let erro = Arc::new(AtomicU32::new(0));
    unsafe {
        let mut atributos = None;
        MFCreateAttributes(&mut atributos, 3)?;
        let atributos = atributos.unwrap();
        let aviso: IMFMediaEngineNotify = Aviso(erro.clone()).into();
        atributos.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &aviso)?;
        atributos.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, gerente)?;
        atributos.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32)?;
        let motor = fabrica.CreateInstance(0, &atributos)?;
        let c = Copia { motor, erro, tex: None, fresca: false };
        // shortcut: mudo ainda abre a sessão de som (o volume muda com o vídeo aberto); se atrapalhar o sono do PC, desligar a faixa com `IMFMediaEngineEx::SetStreamSelection`
        c.motor.SetMuted(true)?;
        c.motor.SetSource(caminho)?;
        Ok(c)
    }
}

impl Video {
    #[cfg_attr(not(test), allow(dead_code))] // o motor chama `abrir_ate`
    /// Espera até 8 s as duas cópias carregarem: chamar fora da thread que desenha. A thread já iniciou o COM.
    pub fn abrir(dev: &ID3D11Device, caminho: &Path) -> Result<Video, String> {
        Video::abrir_ate(dev, caminho, u32::MAX)
    }

    /// Como `abrir`, com os quadros limitados a `lado_max` no maior lado.
    pub fn abrir_ate(dev: &ID3D11Device, caminho: &Path, lado_max: u32) -> Result<Video, String> {
        if !caminho.is_file() {
            return Err("arquivo não encontrado".into());
        }
        iniciar_mf()?;
        let erro = |e: windows::core::Error| format!("não abri o vídeo: {e}");
        let caminho = BSTR::from(caminho.to_string_lossy().as_ref());
        let copias = unsafe {
            let (mut ficha, mut gerente) = (0, None);
            MFCreateDXGIDeviceManager(&mut ficha, &mut gerente).map_err(erro)?;
            let gerente = gerente.unwrap();
            gerente.ResetDevice(dev, ficha).map_err(erro)?;
            let fabrica: IMFMediaEngineClassFactory = CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_ALL).map_err(erro)?;
            // um caminho que o motor nem aceita é o mesmo caso de um arquivo que ele não entende
            let nova = || copia(&fabrica, &gerente, &caminho).map_err(|_| SEM_CODEC.to_string());
            [nova()?, nova()?]
        };
        let inicio = Instant::now();
        loop {
            if let Some(codigo) = copias.iter().map(|c| c.erro.load(Ordering::SeqCst)).find(|&c| c != 0) {
                return Err(mensagem(codigo).into());
            }
            let estado = |c: &Copia| unsafe { c.motor.GetReadyState() };
            if copias.iter().any(|c| estado(c) >= MF_MEDIA_ENGINE_READY_HAVE_METADATA.0 as u16 && !unsafe { c.motor.HasVideo() }.as_bool()) {
                return Err(SEM_IMAGEM.into());
            }
            if copias.iter().all(|c| estado(c) >= MF_MEDIA_ENGINE_READY_HAVE_CURRENT_DATA.0 as u16) {
                break;
            }
            if inicio.elapsed() > PRAZO {
                return Err(DEMOROU.into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let (mut w, mut h) = (0u32, 0u32);
        unsafe { copias[0].motor.GetNativeVideoSize(Some(&mut w), Some(&mut h)) }.map_err(erro)?;
        if w == 0 || h == 0 {
            return Err(SEM_IMAGEM.into());
        }
        // vídeo de pixel não quadrado: a largura segue a proporção de exibição
        let (mut ax, mut ay) = (0u32, 0u32);
        let _ = unsafe { copias[0].motor.GetVideoAspectRatio(Some(&mut ax), Some(&mut ay)) };
        let w = if ax > 0 && ay > 0 { (h as u64 * ax as u64 / ay as u64).clamp(1, u32::MAX as u64) as u32 } else { w };
        let escala = (lado_max.clamp(1, 16_384) as f64 / w.max(h) as f64).min(1.0);
        let lado = |v: u32| ((v as f64 * escala).round() as u32).max(1);
        let tam = (lado(w), lado(h));
        let mut copias = copias;
        for c in &mut copias {
            let tex = textura(dev, tam, D3D11_USAGE_DEFAULT, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, 0, None).map_err(erro)?;
            let mut lida = None;
            unsafe { dev.CreateShaderResourceView(&tex, None, Some(&mut lida)) }.map_err(erro)?;
            c.tex = Some((tex, lida.unwrap()));
        }
        Ok(Video { copias, ativa: 0, pintor: Pintor::novo(dev)?, tam, pausado: true, volume: 0.0, ritmo: 1.0, misturando: false, primeiro: true, dissolver: true, #[cfg(test)] voltas: 0 })
    }

    fn aplicar_volume(&self) {
        for (i, c) in self.copias.iter().enumerate() {
            let calada = i != self.ativa || self.volume <= 0.0;
            unsafe {
                let _ = c.motor.SetVolume(self.volume as f64);
                let _ = c.motor.SetMuted(calada);
            }
        }
    }

    /// A ativa sai e volta ao quadro 0; a outra assume.
    fn trocar(&mut self) -> windows::core::Result<()> {
        let velha = &mut self.copias[self.ativa];
        velha.fresca = false;
        unsafe {
            velha.motor.Pause()?;
            velha.motor.SetCurrentTime(0.0)?;
        }
        self.ativa = 1 - self.ativa;
        unsafe { self.copias[self.ativa].motor.Play()? };
        self.misturando = false;
        self.aplicar_volume();
        #[cfg(test)]
        {
            self.voltas += 1;
        }
        Ok(())
    }

    /// Troca no fim; devolve quanto da outra cópia aparece sobre a ativa (a dissolução).
    fn passar(&mut self) -> windows::core::Result<f32> {
        let ativa = &self.copias[self.ativa].motor;
        let (duracao, posicao, acabou) = unsafe { (ativa.GetDuration(), ativa.GetCurrentTime(), ativa.IsEnded().as_bool()) };
        // duração infinita ou desconhecida: só `IsEnded`
        let resto = (duracao.is_finite() && duracao > 0.0).then_some(duracao - posicao);
        if acabou || resto.is_some_and(|r| r <= FOLGA * self.ritmo as f64) {
            self.trocar()?;
            return Ok(0.0);
        }
        let Some(resto) = resto else { return Ok(0.0) };
        let dissolve = self.dissolver && duracao > 3.0;
        let janela = if dissolve { DISSOLVER } else { PARTIDA } * self.ritmo as f64;
        let outra = &self.copias[1 - self.ativa].motor;
        if !self.misturando && resto <= janela && unsafe { !outra.IsSeeking().as_bool() && outra.GetReadyState() >= MF_MEDIA_ENGINE_READY_HAVE_CURRENT_DATA.0 as u16 } {
            unsafe { outra.Play()? };
            self.misturando = true;
        }
        Ok(if dissolve && self.misturando { (1.0 - resto / janela).clamp(0.0, 1.0) as f32 } else { 0.0 })
    }

    fn avancar(&mut self, c: &Quadro) -> windows::core::Result<bool> {
        if let Some(codigo) = self.copias.iter().map(|c| c.erro.load(Ordering::SeqCst)).find(|&c| c != 0) {
            return Err(windows::core::Error::new(E_FAIL, mensagem(codigo)));
        }
        if c.ajuste.velocidade != self.ritmo {
            self.ritmo = c.ajuste.velocidade;
            for copia in &self.copias {
                // fora do que o motor aceita, fica como está: não é motivo para falhar o papel
                unsafe {
                    let _ = copia.motor.SetDefaultPlaybackRate(self.ritmo as f64);
                    let _ = copia.motor.SetPlaybackRate(self.ritmo as f64);
                }
            }
        }
        let antes = self.ativa;
        let mistura = if self.pausado { 0.0 } else { self.passar()? };
        let (tam, ativa) = (self.tam, self.ativa);
        // a cópia que assumiu agora já tem o quadro 0 na textura: mostrar sem esperar o motor dela
        let trocou = ativa != antes && self.copias[ativa].fresca;
        let mut novo = self.copias[ativa].buscar(self.primeiro, tam)? | trocou;
        // a parada só termina de voltar ao começo se alguém pedir o quadro dela
        let outra = &mut self.copias[1 - ativa];
        let voltando = unsafe { outra.motor.IsSeeking() }.as_bool();
        if self.misturando || !outra.fresca {
            let chegou = outra.buscar(!self.misturando && !voltando, tam)?;
            novo |= chegou && self.misturando;
            // durante a volta, o que chegar ainda é o fim da passada anterior
            outra.fresca &= self.misturando || !voltando;
        }
        // logo depois da troca a textura ainda tem o fim da passada anterior
        if !novo || !self.copias[ativa].fresca {
            return Ok(false);
        }
        let outra = if self.misturando && self.copias[1 - ativa].fresca { 1 - ativa } else { ativa };
        if let (Some((_, a)), Some((_, b))) = (&self.copias[ativa].tex, &self.copias[outra].tex) {
            self.pintor.pintar(c, a, b, if outra == ativa { 0.0 } else { mistura }, false);
            self.primeiro = false;
        }
        Ok(true)
    }
}

impl Fonte for Video {
    fn quadro(&mut self, c: &Quadro) -> windows::core::Result<bool> {
        self.avancar(c)
    }

    fn pausar(&mut self, p: bool) {
        if p == self.pausado {
            return;
        }
        self.pausado = p;
        for (i, c) in self.copias.iter().enumerate() {
            unsafe {
                if p {
                    let _ = c.motor.Pause();
                } else if i == self.ativa || self.misturando {
                    let _ = c.motor.Play();
                }
            }
        }
    }

    fn volume(&mut self, v: f32) {
        if v != self.volume {
            self.volume = v;
            self.aplicar_volume();
        }
    }

    fn tamanho(&self) -> Option<(u32, u32)> {
        Some(self.tam)
    }

    /// A foto é de cerca de 1 s (ou do meio, num vídeo mais curto).
    fn pronta_para_foto(&self) -> bool {
        let m = &self.copias[self.ativa].motor;
        let (duracao, posicao) = unsafe { (m.GetDuration(), m.GetCurrentTime()) };
        !self.primeiro && posicao >= if duracao.is_finite() { (duracao / 2.0).min(1.0) } else { 1.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::papel::motor::teste;
    use std::time::{Duration, Instant};

    #[test]
    fn video_sem_imagem_da_aviso() {
        let c = teste::pasta("sem-imagem");
        std::fs::write(c.join("a.mp4"), "isto é só texto").unwrap();
        let g = teste::Palco::novo(8, 8);
        assert_eq!(Video::abrir(&g.dev, &c.join("a.mp4")).err().as_deref(), Some(SEM_CODEC));
        assert_eq!(Video::abrir(&g.dev, &c.join("nao.mp4")).err().as_deref(), Some("arquivo não encontrado"));
    }

    #[test]
    fn video_so_com_som_da_aviso() {
        let c = teste::pasta("so-som");
        // WAV PCM mono de 8 bits, 1 s de silêncio
        let mut w = b"RIFF".to_vec();
        w.extend(8036u32.to_le_bytes());
        w.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0data");
        w.extend(8000u32.to_le_bytes());
        w.resize(w.len() + 8000, 128);
        std::fs::write(c.join("a.wav"), w).unwrap();
        let g = teste::Palco::novo(8, 8);
        assert_eq!(Video::abrir(&g.dev, &c.join("a.wav")).err().as_deref(), Some(SEM_IMAGEM));
    }

    #[test]
    #[ignore = "precisa de ILHOTA_VIDEO_TESTE e da placa de vídeo"]
    fn video_repete_sem_engasgo() {
        let caminho = std::env::var("ILHOTA_VIDEO_TESTE").expect("ILHOTA_VIDEO_TESTE com o caminho de um MP4");
        // com a dissolução e sem ela (a troca seca dos vídeos curtos)
        for dissolver in [true, false] {
            let mut g = teste::Palco::novo(1920, 1080);
            let mut v = Video::abrir(&g.dev, std::path::Path::new(&caminho)).unwrap();
            v.dissolver = dissolver;
            v.pausar(false);
            let periodo = Duration::from_secs_f64(1.0 / 30.0);
            let (inicio, mut proximo, mut ultimo, mut maior, mut quadros) = (Instant::now(), Instant::now(), None::<Instant>, Duration::ZERO, 0);
            while v.voltas < 3 {
                assert!(inicio.elapsed() < Duration::from_secs(120), "não deu 3 voltas");
                // o primeiro segundo é a partida, não o laço
                if g.quadro(&mut v, 0.0, false) && inicio.elapsed() > Duration::from_secs(1) {
                    maior = maior.max(ultimo.map_or(Duration::ZERO, |u| u.elapsed()));
                    ultimo = Some(Instant::now());
                    quadros += 1;
                }
                proximo += periodo;
                std::thread::sleep(proximo.saturating_duration_since(Instant::now()));
            }
            println!("dissolver={dissolver}: {quadros} quadros em {:?}, maior intervalo {maior:?}", inicio.elapsed());
            assert!(maior < Duration::from_millis(60), "{maior:?}");
        }
    }
}
