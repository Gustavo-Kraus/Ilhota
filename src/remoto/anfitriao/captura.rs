//! A tela principal → textura NV12 pronta para comprimir, sem sair da placa: copia, desenha o cursor
//! e converte (BT.709, faixa limitada).

use windows::core::{s, Interface, PCSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;

type R<T> = windows::core::Result<T>;

const NVIDIA: u32 = 0x10de;

const HLSL: &str = r"
Texture2D t : register(t0); SamplerState s : register(s0);
cbuffer C : register(b0) { float4 quad; };
struct V { float4 p : SV_Position; float2 u : TEXCOORD; };
V vs(uint i : SV_VertexID) {
  V o; o.u = float2(i & 1, i >> 1);
  float2 q = lerp(quad.xy, quad.zw, o.u);
  o.p = float4(q.x * 2 - 1, 1 - q.y * 2, 0, 1); return o;
}
float4 copia(V i) : SV_Target { return t.Sample(s, i.u); }
float luz(float3 c) { return dot(c, float3(0.2126, 0.7152, 0.0722)); }
float y(V i) : SV_Target { return (16 + 219 * luz(t.Sample(s, i.u).rgb)) / 255; }
float2 uv(V i) : SV_Target {
  float3 c = t.Sample(s, i.u).rgb; float l = luz(c);
  return (128 + 224 * float2((c.b - l) / 1.8556, (c.r - l) / 1.5748)) / 255;
}";

fn compila(nome: PCSTR, alvo: PCSTR) -> R<Vec<u8>> {
    unsafe {
        let mut b = None;
        D3DCompile(HLSL.as_ptr() as _, HLSL.len(), None, None, None, nome, alvo, 0, 0, &mut b, None)?;
        let b: ID3DBlob = b.ok_or_else(windows::core::Error::empty)?;
        Ok(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec())
    }
}

/// As chamadas do D3D devolvem por referência; com sucesso, sempre vem.
fn veio<T>(f: impl FnOnce(*mut Option<T>) -> R<()>) -> R<T> {
    let mut v = None;
    f(&mut v)?;
    v.ok_or_else(windows::core::Error::empty)
}

fn placa(ad: &IDXGIAdapter1) -> R<(ID3D11Device, ID3D11DeviceContext)> {
    let mut c = None;
    let d = veio(|d| unsafe { D3D11CreateDevice(&ad.cast::<IDXGIAdapter>()?, D3D_DRIVER_TYPE_UNKNOWN, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(d), None, Some(&mut c)) })?;
    Ok((d, c.ok_or_else(windows::core::Error::empty)?))
}

fn textura(dev: &ID3D11Device, w: u32, h: u32, formato: DXGI_FORMAT, uso: D3D11_BIND_FLAG, dados: Option<&[u8]>) -> R<ID3D11Texture2D> {
    let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: formato, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: uso.0 as u32, ..Default::default() };
    let ini = dados.map(|b| D3D11_SUBRESOURCE_DATA { pSysMem: b.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 });
    veio(|t| unsafe { dev.CreateTexture2D(&d, ini.as_ref().map(|i| i as *const _), Some(t)) })
}

fn vista(dev: &ID3D11Device, t: &ID3D11Texture2D) -> R<ID3D11ShaderResourceView> {
    veio(|v| unsafe { dev.CreateShaderResourceView(t, None, Some(v)) })
}

/// Desenha retângulos: a conversão para NV12 e o cursor.
struct Pintor {
    ctx: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    copia: ID3D11PixelShader,
    y: ID3D11PixelShader,
    uv: ID3D11PixelShader,
    amostra: ID3D11SamplerState,
    quad: ID3D11Buffer,
    /// Alfa já multiplicado.
    por_cima: ID3D11BlendState,
    /// Branco inverte o que está embaixo; preto não mexe.
    inverte: ID3D11BlendState,
}

impl Pintor {
    fn novo(dev: &ID3D11Device, ctx: &ID3D11DeviceContext) -> R<Pintor> {
        let ps = |n| -> R<ID3D11PixelShader> {
            let b = compila(n, s!("ps_5_0"))?;
            veio(|v| unsafe { dev.CreatePixelShader(&b, None, Some(v)) })
        };
        let mistura = |de, para| {
            let mut d = D3D11_BLEND_DESC::default();
            d.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC { BlendEnable: true.into(), SrcBlend: de, DestBlend: para, BlendOp: D3D11_BLEND_OP_ADD, SrcBlendAlpha: D3D11_BLEND_ZERO, DestBlendAlpha: D3D11_BLEND_ONE, BlendOpAlpha: D3D11_BLEND_OP_ADD, RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8 };
            veio(|v| unsafe { dev.CreateBlendState(&d, Some(v)) })
        };
        let b = compila(s!("vs"), s!("vs_5_0"))?;
        let am = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, ..Default::default() };
        let q = D3D11_BUFFER_DESC { ByteWidth: 16, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
        Ok(Pintor {
            ctx: ctx.clone(),
            vs: veio(|v| unsafe { dev.CreateVertexShader(&b, None, Some(v)) })?,
            copia: ps(s!("copia"))?,
            y: ps(s!("y"))?,
            uv: ps(s!("uv"))?,
            amostra: veio(|v| unsafe { dev.CreateSamplerState(&am, Some(v)) })?,
            quad: veio(|v| unsafe { dev.CreateBuffer(&q, None, Some(v)) })?,
            por_cima: mistura(D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_ALPHA)?,
            inverte: mistura(D3D11_BLEND_INV_DEST_COLOR, D3D11_BLEND_INV_SRC_COLOR)?,
        })
    }

    /// `quad`: esquerda, topo, direita e base, de 0 a 1.
    fn pintar(&self, de: &ID3D11ShaderResourceView, em: &ID3D11RenderTargetView, (w, h): (u32, u32), ps: &ID3D11PixelShader, mistura: Option<&ID3D11BlendState>, quad: [f32; 4]) {
        let c = &self.ctx;
        unsafe {
            c.UpdateSubresource(&self.quad, 0, None, quad.as_ptr() as _, 0, 0);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(&self.vs, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.quad.clone())]));
            c.PSSetShader(ps, None);
            c.PSSetSamplers(0, Some(&[Some(self.amostra.clone())]));
            c.OMSetBlendState(mistura, None, u32::MAX);
            c.OMSetRenderTargets(Some(&[Some(em.clone())]), None);
            c.PSSetShaderResources(0, Some(&[Some(de.clone())]));
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
            c.Draw(4, 0);
            // a mesma textura pode ser o próximo alvo
            c.OMSetRenderTargets(None, None);
            c.PSSetShaderResources(0, Some(&[None]));
        }
    }
}

const TUDO: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// Textura BGRA que serve de origem e de destino.
struct Folha {
    tex: ID3D11Texture2D,
    de: ID3D11ShaderResourceView,
    em: ID3D11RenderTargetView,
}

impl Folha {
    fn nova(dev: &ID3D11Device, w: u32, h: u32) -> R<Folha> {
        let tex = textura(dev, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE, None)?;
        Ok(Folha { de: vista(dev, &tex)?, em: veio(|v| unsafe { dev.CreateRenderTargetView(&tex, None, Some(v)) })?, tex })
    }
}

/// O alvo da compressão.
struct Nv12 {
    tex: ID3D11Texture2D,
    y: ID3D11RenderTargetView,
    uv: ID3D11RenderTargetView,
    tam: (u32, u32),
}

impl Nv12 {
    fn novo(dev: &ID3D11Device, tam: (u32, u32)) -> R<Nv12> {
        let tex = textura(dev, tam.0, tam.1, DXGI_FORMAT_NV12, D3D11_BIND_RENDER_TARGET, None)?;
        let plano = |f| {
            let d = D3D11_RENDER_TARGET_VIEW_DESC { Format: f, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, ..Default::default() };
            veio(|v| unsafe { dev.CreateRenderTargetView(&tex, Some(&d), Some(v)) })
        };
        Ok(Nv12 { y: plano(DXGI_FORMAT_R8_UNORM)?, uv: plano(DXGI_FORMAT_R8G8_UNORM)?, tex, tam })
    }

    fn converter(&self, p: &Pintor, de: &ID3D11ShaderResourceView) {
        let (w, h) = self.tam;
        p.pintar(de, &self.y, (w, h), &p.y, None, TUDO);
        p.pintar(de, &self.uv, (w / 2, h / 2), &p.uv, None, TUDO);
    }
}

/// Desenho do cursor em BGRA: o que vai por cima e o que inverte a tela.
#[derive(Debug, PartialEq)]
struct Forma {
    w: u32,
    h: u32,
    cima: Vec<u8>,
    inverte: Vec<u8>,
}

fn ler_forma(tipo: u32, w: u32, h: u32, passo: u32, b: &[u8]) -> Option<Forma> {
    let mono = tipo == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32;
    // no monocromático vêm duas máscaras empilhadas
    let h = if mono { h / 2 } else { h };
    let (w_, h_, passo) = (w as usize, h as usize, passo as usize);
    if w == 0 || h == 0 || w > 512 || h > 512 || passo < if mono { w_.div_ceil(8) } else { w_ * 4 } || b.len() < passo * h_ * if mono { 2 } else { 1 } {
        return None;
    }
    let (mut cima, mut inverte) = (vec![0; w_ * h_ * 4], vec![0; w_ * h_ * 4]);
    for y in 0..h_ {
        for x in 0..w_ {
            let i = (y * w_ + x) * 4;
            if mono {
                let bit = |l: usize| b[l * passo + x / 8] >> (7 - x % 8) & 1 == 1;
                match (bit(y), bit(y + h_)) {
                    (false, false) => cima[i + 3] = 255,
                    (false, true) => cima[i..i + 4].fill(255),
                    (true, false) => {}
                    (true, true) => inverte[i..i + 4].fill(255),
                }
                continue;
            }
            let p = &b[y * passo + x * 4..][..4];
            if tipo == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32 {
                // alfa 0 = cor cheia; 255 = XOR com a tela
                let (em, a) = if p[3] == 0 { (&mut cima, 255) } else { (&mut inverte, 255) };
                em[i..i + 3].copy_from_slice(&p[..3]);
                em[i + 3] = a;
            } else {
                for c in 0..3 {
                    cima[i + c] = (p[c] as u16 * p[3] as u16 / 255) as u8;
                }
                cima[i + 3] = p[3];
            }
        }
    }
    Some(Forma { w, h, cima, inverte })
}

#[derive(Default)]
struct Cursor {
    visivel: bool,
    x: i32,
    y: i32,
    tam: (u32, u32),
    vistas: Option<(ID3D11ShaderResourceView, ID3D11ShaderResourceView)>,
}

/// Maior tamanho que cabe em `max` sem deformar nem ampliar; par, como o NV12 pede.
pub fn encaixar((w, h): (u32, u32), max: (u32, u32)) -> (u32, u32) {
    let k = (max.0 as f64 / w as f64).min(max.1 as f64 / h as f64).min(1.0);
    let par = |v: u32| ((v as f64 * k).round() as u32).max(2) & !1;
    (par(w), par(h))
}

pub struct Captura {
    pub dev: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    pintor: Pintor,
    /// A tela sem cursor, e a que vai (com ele).
    limpa: Folha,
    pronta: Folha,
    nv12: Nv12,
    cursor: Cursor,
    tela: (u32, u32),
    /// Já veio uma imagem da tela (pode chegar só o cursor antes).
    cheia: bool,
}

pub enum Falha {
    /// Tela bloqueada, troca de resolução, jogo em tela cheia: vale tentar de novo.
    Passa(String),
    /// Este PC não serve.
    Fim(String),
}

impl From<windows::core::Error> for Falha {
    fn from(e: windows::core::Error) -> Falha {
        Falha::Passa(format!("{} ({:#010x})", e.message(), e.code().0))
    }
}

impl Captura {
    pub fn nova(max: (u32, u32)) -> Result<Captura, Falha> {
        unsafe {
            let fab: IDXGIFactory1 = CreateDXGIFactory1()?;
            let (mut achou, mut outra) = (None, false);
            'placas: for ad in (0..).map_while(|i| fab.EnumAdapters1(i).ok()) {
                for o in (0..).map_while(|i| ad.EnumOutputs(i).ok()) {
                    let d = o.GetDesc()?;
                    // a tela principal começa em 0,0
                    if d.AttachedToDesktop.as_bool() && (d.DesktopCoordinates.left, d.DesktopCoordinates.top) == (0, 0) {
                        if ad.GetDesc1()?.VendorId == NVIDIA {
                            achou = Some((ad, o));
                            break 'placas;
                        }
                        outra = true;
                    }
                }
            }
            let Some((ad, o)) = achou else {
                return Err(if outra { Falha::Fim("A tela principal deste PC não está ligada numa placa NVIDIA.".into()) } else { Falha::Passa("nenhuma tela ligada".into()) });
            };
            let (dev, ctx) = placa(&ad)?;
            let dup = o.cast::<IDXGIOutput1>()?.DuplicateOutput(&dev)?;
            let m = dup.GetDesc().ModeDesc;
            // shortcut: tela girada sai deitada; ler dup.GetDesc().Rotation quando alguém usar uma
            let tela = (m.Width, m.Height);
            Ok(Captura {
                pintor: Pintor::novo(&dev, &ctx)?,
                limpa: Folha::nova(&dev, tela.0, tela.1)?,
                pronta: Folha::nova(&dev, tela.0, tela.1)?,
                nv12: Nv12::novo(&dev, encaixar(tela, max))?,
                cursor: Cursor::default(),
                dev,
                ctx,
                dup,
                tela,
                cheia: false,
            })
        }
    }

    pub fn tamanho(&self) -> (u32, u32) {
        self.nv12.tam
    }

    pub fn textura(&self) -> &ID3D11Texture2D {
        &self.nv12.tex
    }

    /// Espera a tela ou o cursor mudar e deixa o quadro em `textura`. `false` = nada mudou.
    pub fn proximo(&mut self, espera_ms: u32) -> Result<bool, Falha> {
        unsafe {
            let (mut i, mut r) = (DXGI_OUTDUPL_FRAME_INFO::default(), None);
            match self.dup.AcquireNextFrame(espera_ms, &mut i, &mut r) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                r => r?,
            }
            let feito = self.pegar(&i, r);
            self.dup.ReleaseFrame()?;
            feito?;
        }
        if self.cheia {
            self.montar();
        }
        Ok(self.cheia)
    }

    fn pegar(&mut self, i: &DXGI_OUTDUPL_FRAME_INFO, r: Option<IDXGIResource>) -> R<()> {
        unsafe {
            if let (true, Some(r)) = (i.LastPresentTime != 0, r) {
                self.ctx.CopyResource(&self.limpa.tex, &r.cast::<ID3D11Texture2D>()?);
                self.cheia = true;
            }
            if i.LastMouseUpdateTime != 0 {
                self.cursor.visivel = i.PointerPosition.Visible.as_bool();
                (self.cursor.x, self.cursor.y) = (i.PointerPosition.Position.x, i.PointerPosition.Position.y);
            }
            if i.PointerShapeBufferSize > 0 {
                let mut b = vec![0u8; i.PointerShapeBufferSize as usize];
                let (mut n, mut d) = (0, DXGI_OUTDUPL_POINTER_SHAPE_INFO::default());
                self.dup.GetFramePointerShape(b.len() as u32, b.as_mut_ptr() as _, &mut n, &mut d)?;
                if let Some(f) = ler_forma(d.Type, d.Width, d.Height, d.Pitch, &b) {
                    let v = |p: &[u8]| vista(&self.dev, &textura(&self.dev, f.w, f.h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_SHADER_RESOURCE, Some(p))?);
                    self.cursor.vistas = Some((v(&f.cima)?, v(&f.inverte)?));
                    self.cursor.tam = (f.w, f.h);
                }
            }
            Ok(())
        }
    }

    /// Tela + cursor → NV12.
    fn montar(&self) {
        let (c, p) = (&self.cursor, &self.pintor);
        let Some((cima, inverte)) = c.vistas.as_ref().filter(|_| c.visivel) else { return self.nv12.converter(p, &self.limpa.de) };
        unsafe { self.ctx.CopyResource(&self.pronta.tex, &self.limpa.tex) };
        let (w, h) = (self.tela.0 as f32, self.tela.1 as f32);
        let q = [c.x as f32 / w, c.y as f32 / h, (c.x + c.tam.0 as i32) as f32 / w, (c.y + c.tam.1 as i32) as f32 / h];
        p.pintar(cima, &self.pronta.em, self.tela, &p.copia, Some(&p.por_cima), q);
        p.pintar(inverte, &self.pronta.em, self.tela, &p.copia, Some(&p.inverte), q);
        self.nv12.converter(p, &self.pronta.de);
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn encaixa_sem_deformar() {
        assert_eq!(encaixar((1920, 1080), (1920, 1080)), (1920, 1080));
        assert_eq!(encaixar((2560, 1440), (1920, 1080)), (1920, 1080));
        assert_eq!(encaixar((1280, 720), (3840, 2160)), (1280, 720));
        assert_eq!(encaixar((3440, 1440), (1920, 1080)), (1920, 804));
        assert_eq!(encaixar((1366, 767), (4000, 4000)), (1366, 766));
    }

    #[test]
    fn formas_do_cursor() {
        // 2x1: preto, e o que inverte
        let f = ler_forma(1, 2, 2, 1, &[0b0100_0000, 0b0100_0000]).unwrap();
        assert_eq!((f.h, &f.cima[..], &f.inverte[..]), (1, &[0, 0, 0, 255, 0, 0, 0, 0][..], &[0, 0, 0, 0, 255, 255, 255, 255][..]));
        // colorido: alfa multiplicado
        assert_eq!(ler_forma(2, 1, 1, 4, &[200, 100, 0, 128]).unwrap().cima, [100, 50, 0, 128]);
        // tamanho mentiroso não lê fora
        assert_eq!(ler_forma(2, 32, 32, 128, &[0; 64]), None);
        assert_eq!(ler_forma(1, 32, 64, 1, &[0; 64]), None);
    }

    /// As cores que o visitante espera, na placa (ou no WARP, sem placa).
    #[test]
    fn cores_bt709() {
        unsafe {
            let mut c = None;
            let dev = veio(|d| D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(d), None, Some(&mut c))).unwrap();
            let ctx: ID3D11DeviceContext = c.unwrap();
            let (p, f) = (Pintor::novo(&dev, &ctx).unwrap(), Folha::nova(&dev, 16, 16).unwrap());
            let Ok(n) = Nv12::novo(&dev, (16, 16)) else { return };
            let mut d = D3D11_TEXTURE2D_DESC::default();
            n.tex.GetDesc(&mut d);
            (d.Usage, d.BindFlags, d.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            let l = veio(|t| dev.CreateTexture2D(&d, None, Some(t))).unwrap();
            for (bgra, yuv) in [([0u8, 0, 255, 255], [63, 102, 240]), ([0, 255, 0, 255], [173, 42, 26]), ([255; 4], [235, 128, 128]), ([0, 0, 0, 255], [16, 128, 128])] {
                ctx.UpdateSubresource(&f.tex, 0, None, bgra.repeat(256).as_ptr() as _, 64, 0);
                n.converter(&p, &f.de);
                ctx.CopyResource(&l, &n.tex);
                let mut m = D3D11_MAPPED_SUBRESOURCE::default();
                ctx.Map(&l, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
                let b = m.pData as *const u8;
                let uv = b.add(m.RowPitch as usize * 16);
                let saiu = [*b.add(5), *uv, *uv.add(1)];
                ctx.Unmap(&l, 0);
                assert!(saiu.iter().zip(yuv).all(|(a, b)| a.abs_diff(b) <= 1), "{saiu:?} {yuv:?}");
            }
        }
    }
}
