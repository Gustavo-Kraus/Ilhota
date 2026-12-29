//! Imagem e GIF pelo WIC, e o `Pintor`: o passo que leva a mídia (inclusive o vídeo) para o alvo do motor.

use std::path::Path;

use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, GENERIC_READ};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

use super::efeito::Sombreador;
use super::motor::{cancelado, textura, Fonte, Quadro, DEMOROU};

/// Os erros que a pessoa pode ler como estão.
pub const FRASES: [&str; 3] = [ESTRAGADA, GRANDE, "GIF com quadros demais (o limite é 10.000)."];
const ESTRAGADA: &str = "Não consegui ler esta imagem.";
const GRANDE: &str = "Imagem grande demais (o limite é 200 MB ou 200 megapixels).";
const MAX_BYTES: u64 = 200 << 20;
const MAX_PIXELS: u64 = 200_000_000;
/// Tela de um GIF: ela, a cópia do descarte 3, a textura e a intermediária têm este tamanho (64 MB cada).
const MAX_PIXELS_GIF: u64 = 16 << 20;
const MAX_QUADROS_GIF: u32 = 10_000;
const MEMORIA_GIF: u64 = 256 << 20;
const LADO_MAX_D3D: u32 = 16_384;

/// Leva uma ou duas texturas para o alvo do motor. Usado também pelo vídeo.
pub(super) struct Pintor {
    sombra: Sombreador,
    amostra: ID3D11SamplerState,
}

impl Pintor {
    pub(super) fn novo(dev: &ID3D11Device) -> Result<Pintor, String> {
        let d = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() };
        let mut amostra = None;
        unsafe { dev.CreateSamplerState(&d, Some(&mut amostra)) }.map_err(|e| e.to_string())?;
        Ok(Pintor { sombra: Sombreador::novo(dev, include_str!("efeitos/midia.hlsl"))?, amostra: amostra.unwrap() })
    }

    pub(super) fn pintar(&self, c: &Quadro, a: &ID3D11ShaderResourceView, b: &ID3D11ShaderResourceView, mistura: f32, movimento: bool) {
        let mut p = [[0.0; 4]; 16];
        p[0] = [mistura, movimento as u8 as f32, 0.0, 0.0];
        self.sombra.desenhar(c.ctx, c.alvo, c.tam, c.t, &p, || unsafe {
            c.ctx.PSSetShaderResources(0, Some(&[Some(a.clone()), Some(b.clone())]));
            c.ctx.PSSetSamplers(0, Some(&[Some(self.amostra.clone())]));
        });
        unsafe { c.ctx.PSSetShaderResources(0, Some(&[None, None])) };
    }
}

/// Um quadro de GIF: o retângulo dele na tela do GIF, em BGRA (`0` é transparente), e o que fazer depois.
pub struct QuadroGif {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u32>,
    /// 2 = limpar o retângulo, 3 = voltar ao que era antes; o resto deixa como está.
    pub descarte: u8,
}

/// Desenha `quadro` sobre `tela` (largura `w`), recortando o que passa dela.
pub fn compor(tela: &mut [u32], w: u32, quadro: &QuadroGif) {
    linhas(tela.len(), w, quadro, |destino, y, n| {
        let origem = y * quadro.w as usize;
        let Some(origem) = quadro.pixels.get(origem..origem + n) else { return };
        for (d, &o) in tela[destino..destino + n].iter_mut().zip(origem) {
            if o != 0 {
                *d = o;
            }
        }
    });
}

/// Para cada linha do retângulo que cai na tela: (onde começa na tela, linha do quadro, quantos pontos).
fn linhas(pontos: usize, w: u32, q: &QuadroGif, mut f: impl FnMut(usize, usize, usize)) {
    let (w, x, y) = (w as usize, q.x as usize, q.y as usize);
    if w == 0 || x >= w {
        return;
    }
    let n = (q.w as usize).min(w - x);
    for l in 0..(q.h as usize).min((pontos / w).saturating_sub(y)) {
        f((y + l) * w + x, l, n);
    }
}

/// A tela do GIF, avançando um quadro de cada vez.
struct Tocador {
    w: u32,
    tela: Vec<u32>,
    salva: Vec<u32>,
    /// Retângulo e descarte do quadro que está na tela: aplicado antes do próximo.
    anterior: Option<QuadroGif>,
}

impl Tocador {
    fn novo(w: u32, h: u32) -> Tocador {
        Tocador { w, tela: vec![0; w as usize * h as usize], salva: Vec::new(), anterior: None }
    }

    fn limpar(&mut self) {
        self.tela.fill(0);
        self.anterior = None;
    }

    fn aplicar(&mut self, q: &QuadroGif) {
        if let Some(a) = self.anterior.take() {
            match a.descarte {
                2 => linhas(self.tela.len(), self.w, &a, |d, _, n| self.tela[d..d + n].fill(0)),
                3 if self.salva.len() == self.tela.len() => self.tela.copy_from_slice(&self.salva),
                _ => {}
            }
        }
        if q.descarte == 3 {
            self.salva.clone_from(&self.tela);
        }
        compor(&mut self.tela, self.w, q);
        self.anterior = Some(QuadroGif { x: q.x, y: q.y, w: q.w, h: q.h, pixels: Vec::new(), descarte: q.descarte });
    }
}

/// Atraso em centésimos de segundo; o que passa de 50 quadros por segundo vira 100 ms, como nos navegadores.
fn atraso_ms(centesimos: u32) -> u32 {
    match centesimos.saturating_mul(10) {
        0..20 => 100,
        ms => ms,
    }
}

/// Endireita conforme a orientação do EXIF (1 a 8).
fn girar(p: &[u32], w: u32, h: u32, orientacao: u16) -> (Vec<u32>, u32, u32) {
    if !(2..=8).contains(&orientacao) {
        return (p.to_vec(), w, h);
    }
    let (nw, nh) = if orientacao >= 5 { (h, w) } else { (w, h) };
    let mut v = Vec::with_capacity(p.len());
    for y in 0..nh {
        for x in 0..nw {
            let (ox, oy) = match orientacao {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (y, h - 1 - x),
                7 => (w - 1 - y, h - 1 - x),
                _ => (w - 1 - y, x),
            };
            v.push(p[(oy * w + ox) as usize]);
        }
    }
    (v, nw, nh)
}

/// Que quadros compor, de um ao outro, para sair de `atual` rumo a `alvo`. `na_hora` (nada decodificado
/// de antemão): um só por vez, e a animação atrasa em vez de travar o desenho.
fn passos(atual: Option<usize>, alvo: usize, n: usize, na_hora: bool) -> Option<(usize, usize)> {
    if atual == Some(alvo) {
        return None;
    }
    Some(match atual {
        _ if na_hora => {
            let de = atual.map_or(0, |a| (a + 1) % n);
            (de, de)
        }
        Some(a) if a < alvo => (a + 1, alvo),
        _ => (0, alvo),
    })
}

struct Info {
    x: u32,
    y: u32,
    descarte: u8,
    ms: u32,
}

struct Gif {
    dec: IWICBitmapDecoder,
    wic: IWICImagingFactory,
    quadros: Vec<Info>,
    total_ms: u64,
    /// Todos decodificados; vazio acima de 256 MB (aí se decodifica na hora).
    prontos: Vec<QuadroGif>,
    tocador: Tocador,
    atual: Option<usize>,
}

pub struct Imagem {
    pintor: Pintor,
    tex: ID3D11Texture2D,
    lida: ID3D11ShaderResourceView,
    tam: (u32, u32),
    gif: Option<Gif>,
    /// Como foi o último desenho (com ou sem movimento); `None` antes do primeiro.
    desenhado: Option<bool>,
}

fn falha<E>(_: E) -> String {
    ESTRAGADA.into()
}

fn tamanho_de(fonte: &IWICBitmapSource) -> Result<(u32, u32), String> {
    let (mut w, mut h) = (0, 0);
    unsafe { fonte.GetSize(&mut w, &mut h) }.map_err(falha)?;
    if w == 0 || h == 0 {
        return Err(ESTRAGADA.into());
    }
    Ok((w, h))
}

/// Decodifica em BGRA já multiplicado pelo alfa (o transparente vira `0`), no tamanho pedido.
fn pontos(wic: &IWICImagingFactory, fonte: &IWICBitmapSource, (w, h): (u32, u32)) -> Result<Vec<u32>, String> {
    let mut v = vec![0u32; w as usize * h as usize];
    unsafe {
        let conversor = wic.CreateFormatConverter().map_err(falha)?;
        let fonte = if tamanho_de(fonte)? == (w, h) {
            fonte.clone()
        } else {
            let escala = wic.CreateBitmapScaler().map_err(falha)?;
            escala.Initialize(fonte, w, h, WICBitmapInterpolationModeFant).map_err(falha)?;
            escala.cast().map_err(falha)?
        };
        conversor.Initialize(&fonte, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).map_err(falha)?;
        let bytes = std::slice::from_raw_parts_mut(v.as_mut_ptr().cast::<u8>(), v.len() * 4);
        conversor.CopyPixels(std::ptr::null(), w * 4, bytes).map_err(falha)?;
    }
    Ok(v)
}

fn numero(leitor: &IWICMetadataQueryReader, nome: &str) -> Option<u32> {
    let mut v = windows::core::PROPVARIANT::default();
    let nome = HSTRING::from(nome);
    unsafe { leitor.GetMetadataByName(PCWSTR(nome.as_ptr()), &mut v) }.ok()?;
    u32::try_from(&v).ok()
}

impl Gif {
    fn abrir(wic: IWICImagingFactory, dec: IWICBitmapDecoder) -> Result<(Gif, (u32, u32)), String> {
        let n = unsafe { dec.GetFrameCount() }.map_err(falha)?;
        if n > MAX_QUADROS_GIF {
            return Err("GIF com quadros demais (o limite é 10.000).".into());
        }
        let tela = unsafe { dec.GetMetadataQueryReader() }.ok();
        let lado = |nome| tela.as_ref().and_then(|l| numero(l, nome)).filter(|&v| v > 0);
        let primeiro: IWICBitmapSource = unsafe { dec.GetFrame(0) }.and_then(|f| f.cast()).map_err(falha)?;
        let (pw, ph) = tamanho_de(&primeiro)?;
        let (w, h) = (lado("/logscrdesc/Width").unwrap_or(pw), lado("/logscrdesc/Height").unwrap_or(ph));
        if w > LADO_MAX_D3D || h > LADO_MAX_D3D || w as u64 * h as u64 > MAX_PIXELS_GIF {
            return Err(GRANDE.into());
        }
        let (mut quadros, mut bytes) = (Vec::new(), 0u64);
        for i in 0..n {
            if cancelado() {
                return Err(DEMOROU.into());
            }
            let f = unsafe { dec.GetFrame(i) }.map_err(falha)?;
            let l = unsafe { f.GetMetadataQueryReader() }.ok();
            let de = |nome| l.as_ref().and_then(|l| numero(l, nome)).unwrap_or(0);
            quadros.push(Info { x: de("/imgdesc/Left"), y: de("/imgdesc/Top"), descarte: de("/grctlext/Disposal") as u8, ms: atraso_ms(de("/grctlext/Delay")) });
            let (fw, fh) = tamanho_de(&f.cast().map_err(falha)?)?;
            if fw as u64 * fh as u64 > MAX_PIXELS_GIF {
                return Err(GRANDE.into());
            }
            bytes = bytes.saturating_add(fw as u64 * fh as u64 * 4);
        }
        if quadros.is_empty() {
            return Err(ESTRAGADA.into());
        }
        let total_ms = quadros.iter().map(|q| q.ms as u64).sum();
        let mut g = Gif { dec, wic, quadros, total_ms, prontos: Vec::new(), tocador: Tocador::novo(w, h), atual: None };
        if bytes <= MEMORIA_GIF {
            g.prontos = (0..g.quadros.len()).map(|i| if cancelado() { Err(DEMOROU.into()) } else { g.decodificar(i) }).collect::<Result<_, _>>()?;
        }
        Ok((g, (w, h)))
    }

    fn decodificar(&self, i: usize) -> Result<QuadroGif, String> {
        let f: IWICBitmapSource = unsafe { self.dec.GetFrame(i as u32) }.and_then(|f| f.cast()).map_err(falha)?;
        let (w, h) = tamanho_de(&f)?;
        if w as u64 * h as u64 > MAX_PIXELS_GIF {
            return Err(GRANDE.into());
        }
        let q = &self.quadros[i];
        Ok(QuadroGif { x: q.x, y: q.y, w, h, pixels: pontos(&self.wic, &f, (w, h))?, descarte: q.descarte })
    }

    /// Leva a tela ao quadro do instante `t`; `false` se ela não mudou.
    fn ir(&mut self, t: f32) -> Result<bool, String> {
        let mut resto = (t.max(0.0) as f64 * 1000.0) as u64 % self.total_ms.max(1);
        let alvo = self.quadros.iter().position(|q| {
            let dentro = resto < q.ms as u64;
            resto = resto.saturating_sub(q.ms as u64);
            dentro
        });
        let alvo = alvo.unwrap_or(0);
        let Some((de, ate)) = passos(self.atual, alvo, self.quadros.len(), self.prontos.is_empty()) else { return Ok(false) };
        if de == 0 {
            self.tocador.limpar();
        }
        for i in de..=ate {
            match self.prontos.get(i) {
                Some(q) => self.tocador.aplicar(q),
                None => {
                    let q = self.decodificar(i)?;
                    self.tocador.aplicar(&q);
                }
            }
        }
        self.atual = Some(ate);
        Ok(true)
    }
}

impl Imagem {
    /// `lado_max`: a imagem encolhe até caber (o GIF fica no tamanho dele). A thread que chama já iniciou o COM.
    pub fn abrir(dev: &ID3D11Device, caminho: &Path, lado_max: u32) -> Result<Imagem, String> {
        let dados = std::fs::metadata(caminho).map_err(|_| "arquivo não encontrado")?;
        if dados.len() > MAX_BYTES {
            return Err(GRANDE.into());
        }
        let wic: IWICImagingFactory = unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.map_err(|e| e.to_string())?;
        let nome = HSTRING::from(caminho.as_os_str());
        let dec = unsafe { wic.CreateDecoderFromFilename(PCWSTR(nome.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand) }.map_err(falha)?;
        let pintor = Pintor::novo(dev)?;
        let (gif, tam, pixels) = if unsafe { dec.GetContainerFormat() }.map_err(falha)? == GUID_ContainerFormatGif {
            let (mut g, tam) = Gif::abrir(wic, dec)?;
            g.ir(0.0)?;
            (Some(g), tam, Vec::new())
        } else {
            let f = unsafe { dec.GetFrame(0) }.map_err(falha)?;
            let orientacao = unsafe { f.GetMetadataQueryReader() }.ok().and_then(|l| numero(&l, "/app1/ifd/{ushort=274}")).unwrap_or(1) as u16;
            let f: IWICBitmapSource = f.cast().map_err(falha)?;
            let (w, h) = tamanho_de(&f)?;
            if w as u64 * h as u64 > MAX_PIXELS {
                return Err(GRANDE.into());
            }
            let escala = (lado_max.clamp(1, LADO_MAX_D3D) as f64 / w.max(h) as f64).min(1.0);
            let lado = |v: u32| ((v as f64 * escala).round() as u32).max(1);
            let (w, h) = (lado(w), lado(h));
            let (pixels, w, h) = girar(&pontos(&wic, &f, (w, h))?, w, h, orientacao);
            (None, (w, h), pixels)
        };
        let inicial: &[u32] = gif.as_ref().map_or(&pixels, |g| &g.tocador.tela);
        let dados = Some((inicial.as_ptr().cast(), tam.0 * 4));
        let tex = textura(dev, tam, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, dados).map_err(|e| e.to_string())?;
        let mut lida = None;
        unsafe { dev.CreateShaderResourceView(&tex, None, Some(&mut lida)) }.map_err(|e| e.to_string())?;
        Ok(Imagem { pintor, tex, lida: lida.unwrap(), tam, gif, desenhado: None })
    }
}

impl Fonte for Imagem {
    fn quadro(&mut self, c: &Quadro) -> windows::core::Result<bool> {
        let mut mudou = false;
        if let Some(g) = &mut self.gif {
            mudou = g.ir(c.t).map_err(|e| windows::core::Error::new(E_FAIL, e))?;
            if mudou {
                unsafe { c.ctx.UpdateSubresource(&self.tex, 0, None, g.tocador.tela.as_ptr().cast(), self.tam.0 * 4, 0) };
            }
        }
        let movimento = c.ajuste.movimento;
        if !mudou && !movimento && self.desenhado == Some(false) {
            return Ok(false);
        }
        self.pintor.pintar(c, &self.lida, &self.lida, 0.0, movimento);
        self.desenhado = Some(movimento);
        Ok(true)
    }
    // não tem relógio próprio (o GIF anda com o tempo do motor) nem som
    fn pausar(&mut self, _: bool) {}
    fn volume(&mut self, _: f32) {}
    fn tamanho(&self) -> Option<(u32, u32)> {
        Some(self.tam)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::papel::motor::{teste, Fonte};

    #[test]
    fn gif_descarte_fundo() {
        let mut t = Tocador::novo(3, 1);
        t.aplicar(&de(0, 3, &[1, 2, 3], 1));
        t.aplicar(&de(1, 1, &[9], 2));
        assert_eq!(t.tela, [1, 9, 3]);
        t.aplicar(&de(0, 1, &[7], 1));
        assert_eq!(t.tela, [7, 0, 3]);
    }

    #[test]
    fn gif_descarte_anterior() {
        let mut t = Tocador::novo(3, 1);
        t.aplicar(&de(0, 3, &[1, 2, 3], 1));
        t.aplicar(&de(1, 2, &[9, 9], 3));
        assert_eq!(t.tela, [1, 9, 9]);
        t.aplicar(&de(0, 1, &[7], 1));
        assert_eq!(t.tela, [7, 2, 3]);
    }

    #[test]
    fn gif_atraso_zero() {
        assert_eq!([atraso_ms(0), atraso_ms(1), atraso_ms(2), atraso_ms(10)], [100, 100, 20, 100]);
    }

    #[test]
    fn compor_recorta_e_pula_o_transparente() {
        let mut tela = [5u32; 4]; // 2x2
        compor(&mut tela, 2, &QuadroGif { x: 1, y: 1, w: 3, h: 3, pixels: vec![8; 9], descarte: 1 });
        assert_eq!(tela, [5, 5, 5, 8]);
        compor(&mut tela, 2, &QuadroGif { x: 7, y: u32::MAX, w: 1, h: 1, pixels: vec![8], descarte: 1 });
        compor(&mut tela, 2, &de(0, 2, &[0, 6], 1));
        assert_eq!(tela, [5, 6, 5, 8]);
    }

    fn de(x: u32, w: u32, pixels: &[u32], descarte: u8) -> QuadroGif {
        QuadroGif { x, y: 0, w, h: 1, pixels: pixels.to_vec(), descarte }
    }

    #[test]
    fn gif_sem_cache_avanca_um_quadro_por_vez() {
        assert_eq!(passos(None, 0, 4, false), Some((0, 0)));
        assert_eq!(passos(Some(0), 3, 4, false), Some((1, 3)));
        assert_eq!(passos(Some(3), 1, 4, false), Some((0, 1)));
        assert_eq!(passos(Some(0), 3, 4, true), Some((1, 1)));
        assert_eq!(passos(Some(3), 1, 4, true), Some((0, 0)));
        assert_eq!(passos(Some(2), 2, 4, true), None);
    }

    #[test]
    fn gif_com_quadros_demais_e_erro() {
        let c = teste::pasta("demais");
        std::fs::write(c.join("a.gif"), teste::gif(1, 1, &vec![(0, 0, 1, 1, 1, 1, 10); 10_001])).unwrap();
        assert!(Imagem::abrir(&teste::warp(), &c.join("a.gif"), 1920).err().unwrap().contains("quadros demais"));
    }

    #[test]
    fn girar_conforme_o_exif() {
        let p = [1u32, 2, 3, 4, 5, 6]; // 3x2
        assert_eq!(girar(&p, 3, 2, 6), (vec![4, 1, 5, 2, 6, 3], 2, 3));
        assert_eq!(girar(&p, 3, 2, 3), (vec![6, 5, 4, 3, 2, 1], 3, 2));
        assert_eq!(girar(&p, 3, 2, 8), (vec![3, 6, 2, 5, 1, 4], 2, 3));
        assert_eq!(girar(&p, 3, 2, 99), (p.to_vec(), 3, 2));
    }

    #[test]
    fn imagem_grande_encolhe() {
        let c = teste::pasta("grande");
        teste::png(&c.join("a.png"), 4000, 100);
        let i = Imagem::abrir(&teste::warp(), &c.join("a.png"), 1920).unwrap();
        assert_eq!(i.tamanho(), Some((1920, 48)));
    }

    #[test]
    fn imagem_estragada_e_erro() {
        let c = teste::pasta("estragada");
        teste::png(&c.join("a.png"), 64, 64);
        let inteiro = std::fs::read(c.join("a.png")).unwrap();
        std::fs::write(c.join("cortado.png"), &inteiro[..40]).unwrap();
        let g = teste::gif(4, 4, &[(0, 0, 4, 4, 1, 1, 10)]);
        std::fs::write(c.join("cortado.gif"), &g[..36]).unwrap();
        std::fs::write(c.join("lixo.gif"), "não sou imagem").unwrap();
        std::fs::write(c.join("enorme.gif"), teste::gif(65535, 65535, &[(0, 0, 1, 1, 1, 1, 10)])).unwrap();
        let dev = teste::warp();
        for n in ["cortado.png", "cortado.gif", "lixo.gif", "enorme.gif"] {
            assert!(Imagem::abrir(&dev, &c.join(n), 1920).is_err(), "{n}");
        }
        assert_eq!(Imagem::abrir(&dev, &c.join("nao-existe.png"), 1920).err().as_deref(), Some("arquivo não encontrado"));
    }

    #[test]
    fn gif_toca_e_recomeca() {
        let c = teste::pasta("toca");
        // fundo vermelho 100 ms, depois um retângulo verde que passa da tela, 200 ms
        std::fs::write(c.join("a.gif"), teste::gif(4, 4, &[(0, 0, 4, 4, 1, 1, 10), (2, 2, 4, 4, 2, 1, 20)])).unwrap();
        let mut g = teste::Palco::novo(4, 4);
        let mut i = Imagem::abrir(&g.dev, &c.join("a.gif"), 1920).unwrap();
        assert_eq!(i.tamanho(), Some((4, 4)));
        let (vermelho, verde) = ([0, 0, 255, 255], [0, 255, 0, 255]);
        assert!(g.quadro(&mut i, 0.0, false));
        assert_eq!((g.ponto(0, 0), g.ponto(3, 3)), (vermelho, vermelho));
        assert!(!g.quadro(&mut i, 0.05, false));
        assert!(g.quadro(&mut i, 0.15, false));
        assert_eq!((g.ponto(0, 0), g.ponto(3, 3)), (vermelho, verde));
        assert!(g.quadro(&mut i, 0.31, false), "voltou ao começo");
        assert_eq!(g.ponto(3, 3), vermelho);
    }

    #[test]
    fn imagem_parada_so_desenha_uma_vez_e_movimento_sempre() {
        let c = teste::pasta("parada");
        teste::png(&c.join("a.png"), 64, 36);
        let mut g = teste::Palco::novo(64, 36);
        let mut i = Imagem::abrir(&g.dev, &c.join("a.png"), 1920).unwrap();
        assert!(g.quadro(&mut i, 0.0, false) && !g.quadro(&mut i, 1.0, false));
        assert!(g.quadro(&mut i, 2.0, true) && g.quadro(&mut i, 3.0, true));
        assert!(g.quadro(&mut i, 4.0, false) && !g.quadro(&mut i, 5.0, false));
    }
}
