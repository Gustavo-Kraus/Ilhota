//! Renderer do Windows: Direct2D (modo software) num DIB de 32 bits, enviado à janela em
//! camadas com `UpdateLayeredWindow`. Pixels com alfa 0 deixam o clique passar.

use windows::core::{Result, HSTRING};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{COLORREF, D2DERR_RECREATE_TARGET, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

use windows::core::Interface;

use super::{Align, Color, Fill, Rect, Shape, SPARK, SPARK_RAYS};

/// Grava pixels BGRA (alfa pré-multiplicado), linha a linha e sem folga, como PNG.
pub fn salvar_png(wic: &IWICImagingFactory, path: &str, w: u32, h: u32, data: &[u8]) -> Result<()> {
    unsafe {
        let bmp = wic.CreateBitmapFromMemory(w, h, &GUID_WICPixelFormat32bppPBGRA, w * 4, data)?;
        let stream = wic.CreateStream()?;
        stream.InitializeFromFilename(&HSTRING::from(path), 0x40000000 /* GENERIC_WRITE */)?;
        let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.unwrap();
        frame.Initialize(None)?;
        frame.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat32bppPBGRA;
        frame.SetPixelFormat(&mut fmt)?;
        frame.WriteSource(&bmp, std::ptr::null())?;
        frame.Commit()?;
        enc.Commit()
    }
}

pub fn c(col: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: col[0], g: col[1], b: col[2], a: col[3] }
}

trait D2dRect {
    fn d2d(&self) -> D2D_RECT_F;
}

impl D2dRect for Rect {
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

struct Art {
    id: u64,
    conv: IWICFormatConverter,
    bmp: Option<ID2D1Bitmap>,
    color: Option<Color>,
}

const TEXTO: u8 = 0;
const ICONE: u8 = 1;
const FIXA: u8 = 2;

pub struct Renderer {
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    wic: IWICImagingFactory,
    target: ID2D1DCRenderTarget,
    brush: ID2D1SolidColorBrush,
    mem_dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut std::ffi::c_void,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    font: String,
    icon_font: String,
    mono_font: String,
    formats: Vec<(u32, u8, u8, IDWriteTextFormat)>, // (tamanho*20+negrito, fonte: texto/ícone/fixa, alinhamento)
    art: Option<Art>,
    /// Ícones e miniaturas do Windows já convertidos (explorador).
    images: std::collections::HashMap<String, (IWICBitmap, Option<ID2D1Bitmap>)>,
    /// Chaves "já tentei, não tem imagem" (ex.: arquivo sem miniatura).
    markers: std::collections::HashSet<String>,
    /// Capa que já falhou ao decodificar: não tenta de novo a cada quadro.
    falhou: Option<u64>,
    /// Larguras de texto já medidas: (texto, tamanho*10, negrito) → largura.
    larguras: std::collections::HashMap<(String, u32, bool), f32>,
    /// Estilos de `stroke_poly` (contínuo, tracejado, pontilhado): são da fábrica, não do alvo.
    tracos: std::cell::OnceCell<[ID2D1StrokeStyle; 3]>,
}

/// Alvo de desenho em memória (software) e o pincel que vive nele.
fn novo_alvo(factory: &ID2D1Factory) -> Result<(ID2D1DCRenderTarget, ID2D1SolidColorBrush)> {
    unsafe {
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
            dpiX: 96.0,
            dpiY: 96.0,
            usage: D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE,
            minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
        };
        let target = factory.CreateDCRenderTarget(&props)?;
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let brush = target.CreateSolidColorBrush(&c([1.0; 4]), None)?;
        Ok((target, brush))
    }
}

impl Renderer {
    pub fn new(width: i32, height: i32, scale: f32, font: &str) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let (target, brush) = novo_alvo(&factory)?;
            let icon_font = if font_exists(&dwrite, "Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" };
            let font = if font_exists(&dwrite, font) { font.to_string() } else { "Segoe UI".to_string() };
            let mono_font = if font_exists(&dwrite, "Cascadia Mono") { "Cascadia Mono" } else { "Consolas" }.to_string();
            let mut r = Renderer {
                factory,
                dwrite,
                wic,
                target,
                brush,
                mem_dc: HDC::default(),
                bitmap: HBITMAP::default(),
                old: HGDIOBJ::default(),
                bits: std::ptr::null_mut(),
                width: 0,
                height: 0,
                scale,
                font,
                icon_font: icon_font.to_string(),
                mono_font,
                formats: Vec::new(),
                art: None,
                images: std::collections::HashMap::new(),
                markers: std::collections::HashSet::new(),
                falhou: None,
                larguras: std::collections::HashMap::new(),
                tracos: Default::default(),
            };
            r.resize(width, height)?;
            Ok(r)
        }
    }

    pub fn set_font(&mut self, font: &str) {
        let f = if font_exists(&self.dwrite, font) { font.to_string() } else { "Segoe UI".to_string() };
        if f != self.font {
            self.font = f;
            self.formats.clear();
            self.larguras.clear();
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        if (scale - self.scale).abs() > f32::EPSILON {
            self.scale = scale;
            self.formats.clear();
            self.larguras.clear();
        }
    }

    pub fn resize(&mut self, width: i32, height: i32) -> Result<()> {
        if width == self.width && height == self.height && !self.mem_dc.is_invalid() {
            return Ok(());
        }
        unsafe {
            self.free_dib();
            let screen = GetDC(None);
            self.mem_dc = CreateCompatibleDC(screen);
            ReleaseDC(None, screen);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height, // de cima para baixo
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            self.bitmap = CreateDIBSection(self.mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            self.old = SelectObject(self.mem_dc, self.bitmap);
            self.bits = bits;
            self.width = width;
            self.height = height;
            let rc = RECT { left: 0, top: 0, right: width, bottom: height };
            self.target.BindDC(self.mem_dc, &rc)?;
        }
        Ok(())
    }

    unsafe fn free_dib(&mut self) {
        if !self.mem_dc.is_invalid() {
            SelectObject(self.mem_dc, self.old);
            let _ = DeleteObject(self.bitmap);
            let _ = DeleteDC(self.mem_dc);
            self.mem_dc = HDC::default();
        }
        // os pixels sumiram com o bitmap: zera, senão um resize que falhou deixa ponteiro pendurado
        self.bits = std::ptr::null_mut();
        self.width = 0;
        self.height = 0;
    }

    /// D2D pediu um alvo novo: descarta os bitmaps (valiam só para o antigo) e
    /// recria alvo e pincel no mesmo DC, para o próximo quadro já sair.
    fn tira_bitmaps(&mut self) {
        if let Some(a) = self.art.as_mut() {
            a.bmp = None;
        }
        for (_, b) in self.images.values_mut() {
            *b = None;
        }
        if let Ok((target, brush)) = novo_alvo(&self.factory) {
            self.target = target;
            self.brush = brush;
            let rc = RECT { left: 0, top: 0, right: self.width, bottom: self.height };
            unsafe {
                let _ = self.target.BindDC(self.mem_dc, &rc);
            }
        }
    }

    pub fn begin(&self) {
        unsafe {
            self.target.BeginDraw();
            self.target.SetTransform(&Matrix3x2::identity());
            self.target.Clear(Some(&c([0.0; 4])));
        }
    }

    /// Termina o quadro e envia para a janela na posição de tela `(x, y)`.
    /// Mostra de novo o último quadro com outra transparência e posição (sem redesenhar).
    pub fn fade(&self, hwnd: HWND, x: i32, y: i32, alpha: u8) {
        unsafe {
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
            let pos = POINT { x, y };
            let size = SIZE { cx: self.width, cy: self.height };
            let src = POINT { x: 0, y: 0 };
            let _ = UpdateLayeredWindow(hwnd, None, Some(&pos), Some(&size), self.mem_dc, Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA);
        }
    }

    pub fn present(&mut self, hwnd: HWND, x: i32, y: i32) -> Result<()> {
        self.present_alpha(hwnd, x, y, 255)
    }

    /// Como `present`, com uma transparência para a janela inteira.
    pub fn present_alpha(&mut self, hwnd: HWND, x: i32, y: i32, alpha: u8) -> Result<()> {
        unsafe {
            if let Err(e) = self.target.EndDraw(None, None) {
                if e.code() == D2DERR_RECREATE_TARGET {
                    self.tira_bitmaps();
                }
                return Err(e);
            }
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
            let pos = POINT { x, y };
            let size = SIZE { cx: self.width, cy: self.height };
            let src = POINT { x: 0, y: 0 };
            UpdateLayeredWindow(hwnd, None, Some(&pos), Some(&size), self.mem_dc, Some(&src), COLORREF(0), Some(&blend), ULW_ALPHA)?;
        }
        Ok(())
    }

    /// Termina o quadro e devolve os pixels BGRA (alfa pré-multiplicado), linha a linha.
    pub fn end_pixels(&mut self) -> Option<Vec<u8>> {
        if self.bits.is_null() {
            return None;
        }
        unsafe {
            self.target.EndDraw(None, None).ok()?;
            let _ = GdiFlush();
            let n = (self.width * self.height * 4) as usize;
            Some(std::slice::from_raw_parts(self.bits as *const u8, n).to_vec())
        }
    }

    /// Termina o quadro e salva como PNG (usado pelo modo `--snapshot`).
    pub fn save_png(&mut self, path: &str) -> Result<()> {
        if self.bits.is_null() {
            return Err(windows::core::Error::from(windows::Win32::Foundation::E_FAIL));
        }
        unsafe {
            self.target.EndDraw(None, None)?;
            let _ = GdiFlush();
            let stride = self.width as u32 * 4;
            let data = std::slice::from_raw_parts(self.bits as *const u8, (stride * self.height as u32) as usize);
            salvar_png(&self.wic, path, self.width as u32, self.height as u32, data)
        }
    }

    fn color(&self, col: Color) -> &ID2D1Brush {
        unsafe { self.brush.SetColor(&c(col)) };
        &self.brush
    }

    fn shape_geometry(&self, sh: &Shape) -> Option<ID2D1PathGeometry> {
        unsafe {
            let g = self.factory.CreatePathGeometry().ok()?;
            let sink = g.Open().ok()?;
            let r = sh.rect;
            let (l, t, rt, b) = (r.x, r.y, r.x + r.w, r.y + r.h);
            let half = (r.w / 2.0).min(r.h / 2.0);
            let tr = sh.top_r.min(half);
            let br = sh.bottom_r.min(half);
            let er = sh.ear_r.min(r.h / 2.0);
            let p = |x: f32, y: f32| D2D_POINT_2F { x, y };
            let arc = |x: f32, y: f32, rad: f32, cw: bool| D2D1_ARC_SEGMENT {
                point: p(x, y),
                size: D2D_SIZE_F { width: rad, height: rad },
                rotationAngle: 0.0,
                sweepDirection: if cw { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                arcSize: D2D1_ARC_SIZE_SMALL,
            };
            if er > 0.0 {
                // topo mais largo, descendo em curva côncava até as laterais
                sink.BeginFigure(p(l - er, t), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(p(rt + er, t));
                sink.AddArc(&arc(rt, t + er, er, false));
            } else {
                sink.BeginFigure(p(l + tr, t), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLine(p(rt - tr, t));
                if tr > 0.0 {
                    sink.AddArc(&arc(rt, t + tr, tr, true));
                }
            }
            sink.AddLine(p(rt, b - br));
            if br > 0.0 {
                sink.AddArc(&arc(rt - br, b, br, true));
            }
            sink.AddLine(p(l + br, b));
            if br > 0.0 {
                sink.AddArc(&arc(l, b - br, br, true));
            }
            if er > 0.0 {
                sink.AddLine(p(l, t + er));
                sink.AddArc(&arc(l - er, t, er, false));
            } else {
                sink.AddLine(p(l, t + tr));
                if tr > 0.0 {
                    sink.AddArc(&arc(l + tr, t, tr, true));
                }
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close().ok()?;
            Some(g)
        }
    }

    pub fn fill_shape(&self, sh: &Shape, fill: &Fill) {
        let Some(g) = self.shape_geometry(sh) else { return };
        unsafe {
            match fill {
                Fill::Solid(col) => self.target.FillGeometry(&g, self.color(*col), None),
                Fill::Radial { cx, cy, rx, ry, inner, outer } => {
                    let stops = [
                        D2D1_GRADIENT_STOP { position: 0.0, color: c(*inner) },
                        D2D1_GRADIENT_STOP { position: 1.0, color: c(*outer) },
                    ];
                    let Ok(coll) = self.target.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) else { return };
                    let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                        center: D2D_POINT_2F { x: *cx, y: *cy },
                        gradientOriginOffset: D2D_POINT_2F { x: 0.0, y: 0.0 },
                        radiusX: *rx,
                        radiusY: *ry,
                    };
                    if let Ok(b) = self.target.CreateRadialGradientBrush(&props, None, &coll) {
                        self.target.FillGeometry(&g, &b, None);
                    }
                }
            }
        }
    }

    /// Polígono fechado, cor sólida.
    pub fn fill_poly(&self, pts: &[(f32, f32)], col: Color) {
        if pts.len() < 3 {
            return;
        }
        unsafe {
            let Ok(g) = self.factory.CreatePathGeometry() else { return };
            let Ok(sink) = g.Open() else { return };
            let p: Vec<D2D_POINT_2F> = pts.iter().map(|&(x, y)| D2D_POINT_2F { x, y }).collect();
            sink.BeginFigure(p[0], D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLines(&p[1..]);
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if sink.Close().is_err() {
                return;
            }
            self.target.FillGeometry(&g, self.color(col), None);
        }
    }

    /// Linha por vários pontos, com pontas e juntas redondas; `traco`: 0 contínuo,
    /// 1 tracejado, 2 pontilhado. Onde ela se cruza, o alfa não soma.
    #[allow(dead_code)]
    pub fn stroke_poly(&self, pts: &[(f32, f32)], fechado: bool, largura: f32, cor: Color, traco: u8) {
        if pts.len() < 2 {
            // um toque da caneta ainda marca um ponto
            if let Some(&(x, y)) = pts.first() {
                self.circle(x, y, largura / 2.0, cor);
            }
            return;
        }
        unsafe {
            let Ok(g) = self.factory.CreatePathGeometry() else { return };
            let Ok(sink) = g.Open() else { return };
            let p: Vec<D2D_POINT_2F> = pts.iter().map(|&(x, y)| D2D_POINT_2F { x, y }).collect();
            sink.BeginFigure(p[0], D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddLines(&p[1..]);
            sink.EndFigure(if fechado { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
            if sink.Close().is_err() {
                return;
            }
            self.target.DrawGeometry(&g, self.color(cor), largura, self.estilo_traco(traco));
        }
    }

    fn estilo_traco(&self, traco: u8) -> Option<&ID2D1StrokeStyle> {
        if self.tracos.get().is_none() {
            let novo = |estilo: D2D1_DASH_STYLE, vaos: Option<&[f32]>| {
                let props = D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: estilo,
                    dashOffset: 0.0,
                };
                unsafe { self.factory.CreateStrokeStyle(&props, vaos) }
            };
            // medidas em múltiplos da largura; a ponta redonda come uma largura de cada vão
            let _ = self.tracos.set([
                novo(D2D1_DASH_STYLE_SOLID, None).ok()?,
                novo(D2D1_DASH_STYLE_CUSTOM, Some(&[3.0, 3.0])).ok()?,
                novo(D2D1_DASH_STYLE_CUSTOM, Some(&[0.0, 2.0])).ok()?,
            ]);
        }
        self.tracos.get().map(|t| &t[traco.min(2) as usize])
    }

    /// Traço com pontas redondas ao longo da curva (a, controle c, b).
    pub fn stroke_curve(&self, a: (f32, f32), c: (f32, f32), b: (f32, f32), width: f32, col: Color) {
        let q = |t: f32| {
            let u = 1.0 - t;
            (u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1)
        };
        const N: usize = 12;
        let hw = width / 2.0;
        let mut left = Vec::with_capacity(N + 1);
        let mut right = Vec::with_capacity(N + 1);
        for i in 0..=N {
            let t = i as f32 / N as f32;
            let p = q(t);
            let (p0, p1) = (q((t - 0.02).max(0.0)), q((t + 0.02).min(1.0)));
            let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
            let l = (dx * dx + dy * dy).sqrt().max(1e-6);
            left.push((p.0 - dy / l * hw, p.1 + dx / l * hw));
            right.push((p.0 + dy / l * hw, p.1 - dx / l * hw));
        }
        right.reverse();
        left.extend(right);
        self.fill_poly(&left, col);
        self.circle(a.0, a.1, hw, col);
        self.circle(b.0, b.1, hw, col);
    }

    /// Sombra suave: camadas sobrepostas, cada uma um pouco maior e mais fraca.
    pub fn shadow(&self, sh: &Shape, size: f32, opacity: f32) {
        for (s, a) in super::sombra_camadas(sh, size, opacity) {
            self.fill_shape(&s, &Fill::Solid([0.0, 0.0, 0.0, a]));
        }
    }

    /// Retângulo arredondado simples.
    pub fn round_rect(&self, r: Rect, radius: f32, col: Color) {
        unsafe {
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            self.target.FillRoundedRectangle(&rr, self.color(col));
        }
    }

    pub fn circle(&self, cx: f32, cy: f32, rad: f32, col: Color) {
        unsafe {
            let e = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rad, radiusY: rad };
            self.target.FillEllipse(&e, self.color(col));
        }
    }

    pub fn push_clip(&self, r: Rect) {
        unsafe { self.target.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED) };
    }

    pub fn pop_clip(&self) {
        unsafe { self.target.PopAxisAlignedClip() };
    }

    /// Gira o que for pintado de `angulo` rad (horário) em torno de `centro`, até `pop_rotacao`.
    // shortcut: não empilha (o pop volta à identidade); nada aqui aninha rotações.
    pub fn push_rotacao(&self, centro: (f32, f32), angulo: f32) {
        if angulo == 0.0 {
            return;
        }
        let (sn, cs) = angulo.sin_cos();
        let m = Matrix3x2 { M11: cs, M12: sn, M21: -sn, M22: cs, M31: centro.0 - cs * centro.0 + sn * centro.1, M32: centro.1 - sn * centro.0 - cs * centro.1 };
        unsafe { self.target.SetTransform(&m) };
    }

    pub fn pop_rotacao(&self) {
        unsafe { self.target.SetTransform(&Matrix3x2::identity()) };
    }

    /// `fonte`: `TEXTO`, `ICONE` ou `FIXA`.
    fn format(&mut self, size: f32, fonte: u8, align: Align, bold: bool) -> Option<IDWriteTextFormat> {
        let key = (size * 10.0) as u32 * 2 + bold as u32;
        let al = align as u8;
        if let Some((_, _, _, f)) = self.formats.iter().find(|(k, i, a, _)| *k == key && *i == fonte && *a == al) {
            return Some(f.clone());
        }
        unsafe {
            let family = HSTRING::from(match fonte {
                ICONE => self.icon_font.as_str(),
                FIXA => self.mono_font.as_str(),
                _ => self.font.as_str(),
            });
            let weight = if bold { DWRITE_FONT_WEIGHT_SEMI_BOLD } else { DWRITE_FONT_WEIGHT_NORMAL };
            let f = self
                .dwrite
                .CreateTextFormat(&family, None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, &HSTRING::from("pt-br"))
                .ok()?;
            let _ = f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let _ = f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
            let _ = f.SetTextAlignment(match align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            if fonte != ICONE {
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&f) {
                    let _ = f.SetTrimming(&trimming, &sign);
                }
            }
            self.formats.push((key, fonte, al, f.clone()));
            Some(f)
        }
    }

    pub fn text(&mut self, s: &str, r: Rect, size: f32, col: Color, align: Align, bold: bool) {
        if s.is_empty() || col[3] <= 0.0 {
            return;
        }
        let Some(f) = self.format(size, TEXTO, align, bold) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.target.DrawText(&w, &f, &r.d2d(), self.color(col), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Texto em fonte de largura fixa (Cascadia Mono ou Consolas).
    pub fn text_mono(&mut self, s: &str, r: Rect, size: f32, col: Color, align: Align) {
        if s.is_empty() || col[3] <= 0.0 {
            return;
        }
        let Some(f) = self.format(size, FIXA, align, false) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.target.DrawText(&w, &f, &r.d2d(), self.color(col), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Texto sem corte por reticências (para o letreiro rolando, que usa clip).
    pub fn text_raw(&mut self, s: &str, x: f32, y: f32, h: f32, size: f32, col: Color, bold: bool) {
        let Some(f) = self.format(size, TEXTO, Align::Left, bold) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            if let Ok(layout) = self.dwrite.CreateTextLayout(&w, &f, 100_000.0, h) {
                let _ = layout.SetTrimming(&DWRITE_TRIMMING::default(), None);
                self.target.DrawTextLayout(D2D_POINT_2F { x, y }, &layout, self.color(col), D2D1_DRAW_TEXT_OPTIONS_NONE);
            }
        }
    }

    /// Texto com quebra de linha dentro de `r` (centralizado na horizontal, a partir
    /// do topo); o que não cabe termina em reticências.
    pub fn text_wrap(&mut self, s: &str, r: Rect, size: f32, col: Color, bold: bool) {
        self.text_wrap_at(s, r, size, col, bold, Align::Center);
    }

    /// Texto em várias linhas alinhado à esquerda (resposta do Claude).
    pub fn text_wrap_left(&mut self, s: &str, r: Rect, size: f32, col: Color, bold: bool) {
        self.text_wrap_at(s, r, size, col, bold, Align::Left);
    }

    fn text_wrap_at(&mut self, s: &str, r: Rect, size: f32, col: Color, bold: bool, align: Align) {
        if s.is_empty() {
            return;
        }
        let Some(f) = self.format(size, TEXTO, align, bold) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            if let Ok(layout) = self.dwrite.CreateTextLayout(&w, &f, r.w, r.h) {
                let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK);
                let _ = layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR);
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&f) {
                    let _ = layout.SetTrimming(&trimming, &sign);
                }
                self.target.PushAxisAlignedClip(&r.d2d(), D2D1_ANTIALIAS_MODE_ALIASED);
                self.target.DrawTextLayout(D2D_POINT_2F { x: r.x, y: r.y }, &layout, self.color(col), D2D1_DRAW_TEXT_OPTIONS_NONE);
                self.target.PopAxisAlignedClip();
            }
        }
    }

    pub fn text_width(&mut self, s: &str, size: f32, bold: bool) -> f32 {
        let chave = (s.to_string(), (size * 10.0) as u32, bold);
        if let Some(w) = self.larguras.get(&chave) {
            return *w;
        }
        let Some(f) = self.format(size, TEXTO, Align::Left, bold) else { return 0.0 };
        let w: Vec<u16> = s.encode_utf16().collect();
        let largura = unsafe {
            match self.dwrite.CreateTextLayout(&w, &f, 100_000.0, 100.0) {
                Ok(layout) => {
                    let mut m = DWRITE_TEXT_METRICS::default();
                    if layout.GetMetrics(&mut m).is_ok() {
                        m.widthIncludingTrailingWhitespace
                    } else {
                        0.0
                    }
                }
                Err(_) => 0.0,
            }
        };
        if self.larguras.len() > 400 {
            self.larguras.clear();
        }
        self.larguras.insert(chave, largura);
        largura
    }

    /// Faísca do Claude: raios afinando do centro, com comprimentos irregulares.
    pub fn spark(&self, cx: f32, cy: f32, rad: f32, rot: f32, col: Color) {
        let wb = rad * 0.13; // meia largura na base
        let wt = rad * 0.075; // meia largura na ponta
        unsafe {
            let Ok(g) = self.factory.CreatePathGeometry() else { return };
            let Ok(sink) = g.Open() else { return };
            sink.SetFillMode(D2D1_FILL_MODE_WINDING);
            let mut tips = Vec::with_capacity(SPARK_RAYS.len());
            for (deg, len) in SPARK_RAYS {
                let a = deg.to_radians() + rot;
                let (dx, dy) = (a.cos(), a.sin());
                let (nx, ny) = (-dy, dx);
                let l = rad * len - wt;
                let p = |d: f32, w: f32| D2D_POINT_2F { x: cx + dx * d + nx * w, y: cy + dy * d + ny * w };
                sink.BeginFigure(p(0.0, wb), D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&[p(l, wt), p(l, -wt), p(0.0, -wb)]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                tips.push((cx + dx * l, cy + dy * l));
            }
            if sink.Close().is_err() {
                return;
            }
            self.target.FillGeometry(&g, self.color(col), None);
            for (x, y) in tips {
                self.circle(x, y, wt, col);
            }
            self.circle(cx, cy, wb * 1.25, col);
        }
    }

    pub fn icon(&mut self, glyph: char, r: Rect, size: f32, col: Color) {
        if glyph == SPARK {
            self.spark(r.x + r.w / 2.0, r.y + r.h / 2.0, size * 0.62, 0.0, col);
            return;
        }
        let Some(f) = self.format(size, ICONE, Align::Center, false) else { return };
        let mut buf = [0u16; 2];
        let w = glyph.encode_utf16(&mut buf);
        unsafe {
            self.target.DrawText(w, &f, &r.d2d(), self.color(col), D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    fn ensure_art(&mut self, id: u64, bytes: &[u8]) {
        if self.art.as_ref().map(|a| a.id) == Some(id) {
            return;
        }
        if self.falhou == Some(id) {
            self.art = None;
            return;
        }
        self.art = decode(&self.wic, bytes).ok().map(|(conv, color)| Art { id, conv, bmp: None, color });
        if self.art.is_none() {
            self.falhou = Some(id);
        }
    }

    /// Cor predominante (viva) da capa.
    pub fn art_color(&mut self, id: u64, bytes: &[u8]) -> Option<Color> {
        self.ensure_art(id, bytes);
        self.art.as_ref().and_then(|a| a.color)
    }

    /// Desenha a capa com cantos arredondados (decodifica uma vez por música).
    pub fn image(&mut self, id: u64, bytes: &[u8], r: Rect, radius: f32, alpha: f32) {
        self.ensure_art(id, bytes);
        let Some(art) = self.art.as_mut() else { return };
        unsafe {
            if art.bmp.is_none() {
                art.bmp = self.target.CreateBitmapFromWicBitmap(&art.conv, None).ok();
            }
            let Some(b) = art.bmp.as_ref() else { return };
            let sz = b.GetSize();
            let Ok(brush) = self.target.CreateBitmapBrush(b, None, None) else { return };
            // cobre o retângulo mantendo a proporção (corte central)
            let s = (r.w / sz.width).max(r.h / sz.height);
            let ox = r.x + (r.w - sz.width * s) / 2.0;
            let oy = r.y + (r.h - sz.height * s) / 2.0;
            brush.SetTransform(&Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: ox, M32: oy });
            brush.SetOpacity(alpha);
            let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius };
            self.target.FillRoundedRectangle(&rr, &brush);
        }
    }

    /// Capa redonda girada `angle` rad em volta do centro (disco de vinil).
    pub fn image_spin(&mut self, id: u64, bytes: &[u8], cx: f32, cy: f32, rad: f32, angle: f32, alpha: f32) {
        self.ensure_art(id, bytes);
        let Some(art) = self.art.as_mut() else { return };
        unsafe {
            if art.bmp.is_none() {
                art.bmp = self.target.CreateBitmapFromWicBitmap(&art.conv, None).ok();
            }
            let Some(b) = art.bmp.as_ref() else { return };
            let sz = b.GetSize();
            let Ok(brush) = self.target.CreateBitmapBrush(b, None, None) else { return };
            let s = rad * 2.0 / sz.width.min(sz.height).max(1.0);
            let (sn, cs) = angle.sin_cos();
            let (hw, hh) = (sz.width / 2.0, sz.height / 2.0);
            brush.SetTransform(&Matrix3x2 { M11: s * cs, M12: s * sn, M21: -s * sn, M22: s * cs, M31: cx - s * (cs * hw - sn * hh), M32: cy - s * (sn * hw + cs * hh) });
            brush.SetOpacity(alpha);
            let e = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rad, radiusY: rad };
            self.target.FillEllipse(&e, &brush);
        }
    }

    pub fn clear_image(&mut self) {
        self.art = None;
    }

    // ---------- imagens com chave (ícones e miniaturas do explorador) ----------

    pub fn has_image(&self, key: &str) -> bool {
        self.images.contains_key(key) || self.markers.contains(key)
    }

    pub fn add_marker(&mut self, key: &str) {
        self.markers.insert(key.to_string());
    }

    /// Solta todas as imagens cuja chave começa com `prefix` (ex.: miniaturas).
    pub fn remove_prefix(&mut self, prefix: &str) {
        self.images.retain(|k, _| !k.starts_with(prefix));
        self.markers.retain(|k| !k.starts_with(prefix));
    }

    /// Guarda um ícone do Windows (o chamador continua dono do HICON).
    pub fn add_hicon(&mut self, key: &str, icon: windows::Win32::UI::WindowsAndMessaging::HICON) -> bool {
        unsafe {
            match self.wic.CreateBitmapFromHICON(icon) {
                Ok(b) => {
                    self.images.insert(key.to_string(), (b, None));
                    true
                }
                Err(_) => false,
            }
        }
    }

    /// Guarda uma miniatura (HBITMAP de 32 bits com alfa) e libera o HBITMAP.
    pub fn add_hbitmap(&mut self, key: &str, bmp: HBITMAP) -> bool {
        unsafe {
            let r = self.wic.CreateBitmapFromHBITMAP(bmp, None, hbitmap_alpha(bmp));
            let _ = DeleteObject(bmp);
            match r {
                Ok(b) => {
                    self.images.insert(key.to_string(), (b, None));
                    true
                }
                Err(_) => false,
            }
        }
    }

    pub fn remove_image(&mut self, key: &str) {
        self.images.remove(key);
    }

    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    pub fn clear_images(&mut self) {
        self.images.clear();
        self.markers.clear();
    }

    /// A chave tem bitmap (e não só o marcador de "não deu").
    pub fn tem_bitmap(&self, key: &str) -> bool {
        self.images.contains_key(key)
    }

    /// Lê um arquivo de imagem (no GIF, o primeiro quadro), reduz o que passar de `LADO_CACHE`
    /// e guarda em `key`. Devolve o tamanho original; `None`: grande demais, ilegível ou não é imagem.
    pub fn add_arquivo(&mut self, key: &str, path: &std::path::Path) -> Option<(u32, u32)> {
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() || meta.len() > BYTES_MAX_IMAGEM {
            return None;
        }
        let ler = || -> Result<Option<(IWICBitmap, (u32, u32))>> {
            unsafe {
                // GENERIC_READ
                let dec = self.wic.CreateDecoderFromFilename(&HSTRING::from(path.as_os_str()), None, windows::Win32::Foundation::GENERIC_ACCESS_RIGHTS(0x8000_0000), WICDecodeMetadataCacheOnDemand)?;
                let frame = dec.GetFrame(0)?;
                let (mut w, mut h) = (0u32, 0u32);
                frame.GetSize(&mut w, &mut h)?;
                // antes de decodificar: um cabeçalho absurdo não pode alocar gigabytes
                if w == 0 || h == 0 || w > 16_384 || h > 16_384 || u64::from(w) * u64::from(h) > PIXELS_MAX_IMAGEM {
                    return Ok(None);
                }
                // shortcut: a orientação EXIF é ignorada (foto de celular pode sair deitada)
                let k = (LADO_CACHE as f32 / w.max(h) as f32).min(1.0);
                let source: IWICBitmapSource = if k < 1.0 {
                    let sc = self.wic.CreateBitmapScaler()?;
                    sc.Initialize(&frame, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1), WICBitmapInterpolationModeFant)?;
                    sc.cast()?
                } else {
                    frame.cast()?
                };
                let conv = self.wic.CreateFormatConverter()?;
                conv.Initialize(&source, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
                // copia para a memória: o arquivo fica solto
                Ok(Some((self.wic.CreateBitmapFromSource(&conv, WICBitmapCacheOnLoad)?, (w, h))))
            }
        };
        let (bmp, tamanho) = ler().ok().flatten()?;
        self.images.insert(key.to_string(), (bmp, None));
        Some(tamanho)
    }

    /// A imagem de `key` cobrindo `r` (corte central), com cantos arredondados.
    pub fn draw_image_redonda(&mut self, key: &str, r: Rect, radius: f32) {
        let Some((wb, bmp)) = self.images.get_mut(key) else { return };
        unsafe {
            if bmp.is_none() {
                *bmp = self.target.CreateBitmapFromWicBitmap(&*wb, None).ok();
            }
            let Some(b) = bmp.as_ref() else { return };
            let sz = b.GetSize();
            if sz.width <= 0.0 || sz.height <= 0.0 {
                return;
            }
            let Ok(brush) = self.target.CreateBitmapBrush(b, None, None) else { return };
            let s = (r.w / sz.width).max(r.h / sz.height);
            let (ox, oy) = (r.x + (r.w - sz.width * s) / 2.0, r.y + (r.h - sz.height * s) / 2.0);
            brush.SetTransform(&Matrix3x2 { M11: s, M12: 0.0, M21: 0.0, M22: s, M31: ox, M32: oy });
            self.target.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: radius, radiusY: radius }, &brush);
        }
    }

    /// Desenha a imagem inteira dentro de `r`, mantendo a proporção.
    pub fn draw_image(&mut self, key: &str, r: Rect, alpha: f32) {
        let Some((wb, bmp)) = self.images.get_mut(key) else { return };
        unsafe {
            if bmp.is_none() {
                let Ok(conv) = self.wic.CreateFormatConverter() else { return };
                if conv.Initialize(&*wb, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).is_err() {
                    return;
                }
                *bmp = self.target.CreateBitmapFromWicBitmap(&conv, None).ok();
            }
            let Some(b) = bmp.as_ref() else { return };
            let sz = b.GetSize();
            if sz.width <= 0.0 || sz.height <= 0.0 {
                return;
            }
            let k = (r.w / sz.width).min(r.h / sz.height);
            let (w, h) = (sz.width * k, sz.height * k);
            let dst = D2D_RECT_F { left: r.x + (r.w - w) / 2.0, top: r.y + (r.h - h) / 2.0, right: r.x + (r.w + w) / 2.0, bottom: r.y + (r.h + h) / 2.0 };
            // reduzido (ícones grandes na dock em repouso): cúbica fica nítida sem serrilhar
            match self.target.cast::<ID2D1DeviceContext>() {
                Ok(dc) => dc.DrawBitmap(b, Some(&dst), alpha, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, None, None),
                Err(_) => self.target.DrawBitmap(b, Some(&dst), alpha, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None),
            }
        }
    }

    /// A imagem de cabeça para baixo (reflexo), espelhada na linha de baixo de `r`.
    pub fn draw_image_flip(&mut self, key: &str, r: Rect, alpha: f32) {
        let axis = r.y + r.h;
        unsafe {
            self.target.SetTransform(&Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: -1.0, M31: 0.0, M32: 2.0 * axis });
        }
        self.draw_image(key, r, alpha);
        unsafe {
            self.target.SetTransform(&Matrix3x2::identity());
        }
    }

    /// Janela comum (não em camadas): termina o quadro e copia para o HDC do WM_PAINT.
    pub fn present_dc(&mut self, hdc: HDC) -> Result<()> {
        unsafe {
            if let Err(e) = self.target.EndDraw(None, None) {
                if e.code() == D2DERR_RECREATE_TARGET {
                    self.tira_bitmaps();
                }
                return Err(e);
            }
            let _ = BitBlt(hdc, 0, 0, self.width, self.height, self.mem_dc, 0, 0, SRCCOPY);
        }
        Ok(())
    }

    /// Fundo opaco (janela comum).
    pub fn fill(&self, col: Color) {
        unsafe { self.target.Clear(Some(&c(col))) };
    }

    /// Linha de 1 px (separadores).
    pub fn hline(&self, x: f32, y: f32, w: f32, col: Color) {
        unsafe {
            self.target.FillRectangle(&D2D_RECT_F { left: x, top: y, right: x + w, bottom: y + 1.0 }, self.color(col));
        }
    }

    pub fn vline(&self, x: f32, y: f32, h: f32, col: Color) {
        unsafe {
            self.target.FillRectangle(&D2D_RECT_F { left: x, top: y, right: x + 1.0, bottom: y + h }, self.color(col));
        }
    }
}

// ---------- texto com cursor e seleção (editor de Páginas) ----------

/// Texto já quebrado em linhas. Coordenadas relativas à origem do desenho, nas
/// mesmas unidades de `text()`; índices em chars (o UTF-16 só existe aqui dentro).
pub struct TextoLayout {
    layout: IDWriteTextLayout,
    /// Posição UTF-16 de cada char, mais a do fim.
    u16s: Vec<u32>,
}

impl Renderer {
    pub fn layout_texto(&mut self, s: &str, largura: f32, tamanho: f32, negrito: bool) -> Option<TextoLayout> {
        let f = self.format(tamanho, TEXTO, Align::Left, negrito)?;
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut u16s = vec![0];
        let mut p = 0;
        for c in s.chars() {
            p += c.len_utf16() as u32;
            u16s.push(p);
        }
        unsafe {
            let layout = self.dwrite.CreateTextLayout(&w, &f, largura.max(1.0), 100_000.0).ok()?;
            // o formato em cache é de uma linha, centralizado e com reticências: troca só no layout
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK).ok()?;
            layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR).ok()?;
            layout.SetTrimming(&DWRITE_TRIMMING::default(), None).ok()?;
            Some(TextoLayout { layout, u16s })
        }
    }

    /// Como `layout_texto`, mas com outra família (ex.: "Ink Free") e, se pedido,
    /// cada linha centralizada em `largura`.
    // shortcut: cria o formato a cada chamada; guardar em cache se pesar no desenho.
    #[allow(dead_code)]
    pub fn layout_texto_fonte(&mut self, s: &str, largura: f32, tamanho: f32, fonte: &str, centralizado: bool) -> Option<TextoLayout> {
        let familia = HSTRING::from(if font_exists(&self.dwrite, fonte) { fonte } else { self.font.as_str() });
        let w: Vec<u16> = s.encode_utf16().collect();
        let fins = s.chars().scan(0, |p, c| {
            *p += c.len_utf16() as u32;
            Some(*p)
        });
        let u16s = std::iter::once(0).chain(fins).collect();
        unsafe {
            let f = self
                .dwrite
                .CreateTextFormat(&familia, None, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, tamanho, &HSTRING::from("pt-br"))
                .ok()?;
            let layout = self.dwrite.CreateTextLayout(&w, &f, largura.max(1.0), 100_000.0).ok()?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_EMERGENCY_BREAK).ok()?;
            if centralizado {
                layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()?;
            }
            Some(TextoLayout { layout, u16s })
        }
    }

    pub fn desenhar_layout(&self, t: &TextoLayout, x: f32, y: f32, cor: Color) {
        unsafe {
            self.target.DrawTextLayout(D2D_POINT_2F { x, y }, &t.layout, self.color(cor), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        }
    }
}

impl TextoLayout {
    /// Largura da linha mais comprida.
    pub fn largura(&self) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = unsafe { self.layout.GetMetrics(&mut m) };
        m.widthIncludingTrailingWhitespace
    }

    /// Texto vazio mede uma linha.
    pub fn altura(&self) -> f32 {
        let mut m = DWRITE_TEXT_METRICS::default();
        let _ = unsafe { self.layout.GetMetrics(&mut m) };
        m.height
    }

    /// Posição do cursor mais próxima do ponto; `true` = pegou a borda de trás do
    /// char anterior (passe a `cursor`: na quebra, as duas bordas têm o mesmo índice).
    pub fn indice_em(&self, x: f32, y: f32) -> (usize, bool) {
        let (mut depois, mut dentro) = Default::default();
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        if unsafe { self.layout.HitTestPoint(x, y, &mut depois, &mut dentro, &mut m) }.is_err() {
            return (0, false);
        }
        let p = m.textPosition + if depois.as_bool() { m.length } else { 0 };
        (self.u16s.partition_point(|&o| o < p).min(self.u16s.len() - 1), depois.as_bool())
    }

    /// Onde desenhar o cursor na posição `i` (largura zero). `depois` o prende ao
    /// char anterior (fim da linha quebrada) em vez do começo do seguinte.
    pub fn cursor(&self, i: usize, depois: bool) -> Rect {
        let i = i.min(self.u16s.len() - 1);
        let depois = depois && i > 0;
        let p = self.u16s[i - depois as usize];
        let (mut x, mut y) = (0.0, 0.0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        let _ = unsafe { self.layout.HitTestTextPosition(p, depois, &mut x, &mut y, &mut m) };
        Rect::new(x, m.top, 0.0, m.height)
    }

    /// Um retângulo por trecho visual de `de..ate`.
    pub fn selecao(&self, de: usize, ate: usize) -> Vec<Rect> {
        let fim = self.u16s.len() - 1;
        let (a, b) = (self.u16s[de.min(fim)], self.u16s[ate.min(fim)]);
        if a >= b {
            return Vec::new();
        }
        let mut n = 0;
        // a primeira chamada só conta (devolve "buffer pequeno")
        let _ = unsafe { self.layout.HitTestTextRange(a, b - a, 0.0, 0.0, None, &mut n) };
        let mut v = vec![DWRITE_HIT_TEST_METRICS::default(); n as usize];
        if unsafe { self.layout.HitTestTextRange(a, b - a, 0.0, 0.0, Some(&mut v), &mut n) }.is_err() {
            return Vec::new();
        }
        v.iter().take(n as usize).map(|m| Rect::new(m.left, m.top, m.width, m.height)).collect()
    }
}

#[cfg(test)]
mod testes_layout {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};

    fn renderer() -> Renderer {
        // a fábrica WIC precisa de COM na thread do teste
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Renderer::new(64, 64, 1.0, "Segoe UI").unwrap()
    }

    #[test]
    fn cursor_e_clique_contam_chars() {
        let t = renderer().layout_texto("a😀b", 500.0, 20.0, false).unwrap();
        let x = |i| t.cursor(i, false).x;
        assert!(x(1) < x(2) && x(2) < x(3));
        for i in 0..=3 {
            let c = t.cursor(i, false);
            assert_eq!(t.indice_em(c.x, c.y + c.h / 2.0).0, i);
            assert!((t.cursor(i, true).x - c.x).abs() < 0.5);
        }
        assert_eq!(t.indice_em(499.0, 5.0), (3, true));
        let s = t.selecao(1, 2);
        assert_eq!(s.len(), 1);
        assert!((s[0].x - x(1)).abs() < 0.5 && (s[0].x + s[0].w - x(2)).abs() < 0.5, "{s:?}");
        assert!(t.selecao(2, 2).is_empty());
    }

    #[test]
    fn quebra_linha_e_vazio() {
        let mut r = renderer();
        let uma = r.layout_texto("a", 100.0, 14.0, false).unwrap().altura();
        let longo = "palavra ".repeat(20);
        let t = r.layout_texto(&longo, 100.0, 14.0, false).unwrap();
        assert!(t.altura() > uma * 3.0, "{} {uma}", t.altura());
        assert!(t.selecao(0, longo.chars().count()).len() > 3);
        assert!(t.cursor(longo.chars().count(), false).y > uma);
        let vazio = r.layout_texto("", 100.0, 14.0, true).unwrap();
        assert!(vazio.altura() > 0.0 && vazio.cursor(0, true).h > 0.0 && vazio.cursor(0, false).y < 1.0);
        assert_eq!(vazio.indice_em(50.0, 5.0).0, 0);
        assert!(vazio.selecao(0, 0).is_empty());
    }

    #[test]
    fn fim_da_linha_quebrada_fica_na_propria_linha() {
        let t = renderer().layout_texto(&"palavra ".repeat(20), 100.0, 14.0, false).unwrap();
        let h = t.cursor(0, false).h;
        let (i, depois) = t.indice_em(99.0, h / 2.0);
        assert!(depois && i > 0);
        assert!(t.cursor(i, true).y < 1.0 && t.cursor(i, true).x > 0.0);
        assert!((t.cursor(i, false).y - h).abs() < 1.0);
    }

    fn alfa(px: &[u8], x: usize, y: usize) -> u8 {
        px[(y * 64 + x) * 4 + 3]
    }

    fn pixels(r: &mut Renderer, desenho: impl FnOnce(&Renderer)) -> Vec<u8> {
        r.begin();
        desenho(r);
        r.end_pixels().unwrap()
    }

    #[test]
    fn polilinha_translucida_nao_soma_no_cruzamento() {
        let pts = [(10.0, 10.0), (54.0, 54.0), (54.0, 10.0), (10.0, 54.0)];
        let px = pixels(&mut renderer(), |r| r.stroke_poly(&pts, false, 8.0, [1.0, 0.0, 0.0, 0.5], 0));
        let (cruz, fora) = (alfa(&px, 32, 32), alfa(&px, 20, 20));
        assert!(fora > 110 && fora < 145 && cruz.abs_diff(fora) <= 2, "{cruz} {fora}");
    }

    #[test]
    fn quadrado_fechado_sem_falha_no_ultimo_canto() {
        let pts = [(16.0, 16.0), (48.0, 16.0), (48.0, 48.0), (16.0, 48.0)];
        let mut r = renderer();
        let px = pixels(&mut r, |r| r.stroke_poly(&pts, true, 6.0, [1.0; 4], 0));
        // lado que fecha e o último canto (junta redonda)
        assert!(alfa(&px, 16, 32) > 250 && alfa(&px, 16, 16) > 250 && alfa(&px, 14, 14) > 150);
        let aberto = pixels(&mut r, |r| r.stroke_poly(&pts, false, 6.0, [1.0; 4], 0));
        assert_eq!(alfa(&aberto, 16, 32), 0);
    }

    #[test]
    fn tracejado_e_pontilhado_deixam_vaos() {
        let mut r = renderer();
        for traco in 1..=2 {
            let px = pixels(&mut r, |r| r.stroke_poly(&[(4.0, 32.0), (60.0, 32.0)], false, 4.0, [1.0; 4], traco));
            let linha: Vec<u8> = (8..56).map(|x| alfa(&px, x, 32)).collect();
            assert!(linha.iter().any(|&a| a > 200) && linha.iter().any(|&a| a < 20), "{traco} {linha:?}");
        }
        let ponto = pixels(&mut r, |r| r.stroke_poly(&[(32.0, 32.0)], false, 6.0, [1.0; 4], 0));
        assert!(alfa(&ponto, 32, 32) > 250);
    }

    #[test]
    fn outra_fonte_e_centro() {
        let mut r = renderer();
        // o runner do release pode não ter a fonte
        if !font_exists(&r.dwrite, "Ink Free") {
            return;
        }
        let s = "texto manuscrito";
        let n = s.chars().count();
        let mut fim = |fonte| r.layout_texto_fonte(s, 500.0, 20.0, fonte, false).unwrap().cursor(n, false).x;
        let (mao, segoe) = (fim("Ink Free"), fim("Segoe UI"));
        assert!((mao - segoe).abs() > 1.0, "{mao} {segoe}");
        let t = r.layout_texto_fonte("a😀", 200.0, 20.0, "Ink Free", true).unwrap();
        let (a, b) = (t.cursor(0, false), t.cursor(2, false));
        assert!(a.x > 50.0 && (a.x + b.x - 200.0).abs() < 1.0, "{a:?} {b:?}");
        assert_eq!(t.indice_em(b.x, b.y + b.h / 2.0).0, 2);
        let s = t.selecao(0, 2);
        assert!((s[0].x - a.x).abs() < 0.5, "{s:?}");
        let vazio = r.layout_texto_fonte("", 200.0, 20.0, "Ink Free", true).unwrap();
        assert!((vazio.cursor(0, false).x - 100.0).abs() < 1.0);
    }

    #[test]
    fn emoji_sai_colorido() {
        let mut r = renderer();
        let t = r.layout_texto("😀", 64.0, 40.0, false).unwrap();
        r.begin();
        r.desenhar_layout(&t, 0.0, 0.0, [1.0; 4]);
        let px = r.end_pixels().unwrap();
        // BGRA: pincel branco; cor só aparece se a fonte colorida foi usada
        assert!(px.chunks_exact(4).any(|p| p[3] > 128 && p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap() > 60));
    }
}

/// Como o WIC deve ler o alfa de um HBITMAP de 32 bits. Os ícones do shell vêm
/// com alfa "puro" (cor maior que o alfa): lidos como pré-multiplicados, a borda
/// semitransparente clareia e vira um halo branco. Miniaturas de foto às vezes
/// vêm com alfa todo zero (sem transparência nenhuma): aí ignora o alfa.
/// Limites das imagens inseridas nas páginas.
pub const BYTES_MAX_IMAGEM: u64 = 20 * 1024 * 1024;
const PIXELS_MAX_IMAGEM: u64 = 40_000_000;
const LADO_CACHE: u32 = 2048;

unsafe fn hbitmap_alpha(bmp: HBITMAP) -> WICBitmapAlphaChannelOption {
    let mut bm = BITMAP::default();
    if GetObjectW(bmp, std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as *mut _)) == 0 || bm.bmBitsPixel != 32 || bm.bmBits.is_null() {
        return WICBitmapUsePremultipliedAlpha;
    }
    let px = std::slice::from_raw_parts(bm.bmBits as *const u8, (bm.bmWidthBytes * bm.bmHeight.abs()) as usize);
    match alpha_kind(px) {
        AlphaKind::None => WICBitmapIgnoreAlpha,
        AlphaKind::Straight => WICBitmapUseAlpha,
        AlphaKind::Premultiplied => WICBitmapUsePremultipliedAlpha,
    }
}

#[derive(Debug, PartialEq)]
enum AlphaKind {
    None,
    Straight,
    Premultiplied,
}

/// BGRA: alfa todo zero = sem alfa; alguma cor acima do alfa = puro; senão pré-multiplicado.
fn alpha_kind(px: &[u8]) -> AlphaKind {
    let mut any_alpha = false;
    for c in px.chunks_exact(4) {
        let a = c[3];
        if a != 0 {
            any_alpha = true;
        }
        if c[0] > a || c[1] > a || c[2] > a {
            if a != 0 {
                return AlphaKind::Straight;
            }
        }
    }
    if any_alpha {
        AlphaKind::Premultiplied
    } else {
        AlphaKind::None
    }
}

#[cfg(test)]
mod testes_alfa {
    use super::*;

    #[test]
    fn tipo_de_alfa() {
        // borda de ícone: azul cheio com alfa 128 (puro)
        assert_eq!(alpha_kind(&[255, 120, 0, 128, 0, 0, 0, 0]), AlphaKind::Straight);
        // a mesma borda pré-multiplicada
        assert_eq!(alpha_kind(&[128, 60, 0, 128, 0, 0, 0, 0]), AlphaKind::Premultiplied);
        // foto sem alfa (tudo zero, mas com cor)
        assert_eq!(alpha_kind(&[10, 200, 30, 0, 90, 90, 90, 0]), AlphaKind::None);
        // opaco
        assert_eq!(alpha_kind(&[10, 200, 30, 255]), AlphaKind::Premultiplied);
        // pixel transparente com lixo de cor não decide sozinho
        assert_eq!(alpha_kind(&[9, 9, 9, 0, 100, 50, 0, 200]), AlphaKind::Premultiplied);
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        unsafe { self.free_dib() };
    }
}

fn font_exists(dw: &IDWriteFactory, name: &str) -> bool {
    unsafe {
        let mut coll = None;
        if dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else { return false };
        let mut idx = 0u32;
        let mut exists = windows::Win32::Foundation::BOOL(0);
        coll.FindFamilyName(&HSTRING::from(name), &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

fn decode(wic: &IWICImagingFactory, bytes: &[u8]) -> Result<(IWICFormatConverter, Option<Color>)> {
    unsafe {
        let stream = wic.CreateStream()?;
        stream.InitializeFromMemory(bytes)?;
        let dec = wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let frame = dec.GetFrame(0)?;
        // Reduz para no máximo 256 px: economiza memória e o desenho fica mais barato.
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h)?;
        let source: IWICBitmapSource = if w > 256 || h > 256 {
            let k = 256.0 / w.max(h) as f32;
            let sc = wic.CreateBitmapScaler()?;
            sc.Initialize(&frame, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1), WICBitmapInterpolationModeFant)?;
            sc.cast()?
        } else {
            frame.cast()?
        };
        let conv = wic.CreateFormatConverter()?;
        conv.Initialize(&source, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        // Copia para um bitmap em memória para soltar o stream/decodificador.
        let bmp = wic.CreateBitmapFromSource(&conv, WICBitmapCacheOnLoad)?;
        let color = dominant(&bmp);
        let conv2 = wic.CreateFormatConverter()?;
        conv2.Initialize(&bmp, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        Ok((conv2, color))
    }
}

/// Cor predominante da capa (BGRA: o WIC entrega nessa ordem).
fn dominant(bmp: &IWICBitmap) -> Option<Color> {
    unsafe {
        let (mut w, mut h) = (0u32, 0u32);
        bmp.GetSize(&mut w, &mut h).ok()?;
        let stride = w * 4;
        let mut px = vec![0u8; (stride * h) as usize];
        bmp.CopyPixels(std::ptr::null(), stride, &mut px).ok()?;
        // todos os pixels (antes era 1 de cada 3)
        super::dominante(px.chunks_exact(4).map(|p| [p[2] as f32 / 255.0, p[1] as f32 / 255.0, p[0] as f32 / 255.0]))
    }
}

