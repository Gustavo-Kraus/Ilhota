//! Desenho com Direct2D (modo software) num DIB de 32 bits, enviado à janela em
//! camadas com `UpdateLayeredWindow`. Pixels com alfa 0 deixam o clique passar.

use windows::core::{Interface, Result, HSTRING, PCWSTR};
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HWND, POINT, RECT, SIZE};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA};

pub type Color = [f32; 4];

pub fn c(col: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: col[0], g: col[1], b: col[2], a: col[3] }
}

pub fn with_alpha(mut col: Color, a: f32) -> Color {
    col[3] *= a;
    col
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && py >= self.y && px < self.x + self.w && py < self.y + self.h
    }
    fn d2d(&self) -> D2D_RECT_F {
        D2D_RECT_F { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }
}

#[derive(Clone, Copy)]
pub enum Align {
    Left,
    Center,
    Right,
}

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
    formats: Vec<(u32, bool, Align, IDWriteTextFormat)>, // (tamanho*10, ícone?, alinhamento)
    art: Option<(u64, IWICFormatConverter, Option<ID2D1Bitmap>)>,
}

impl Renderer {
    pub fn new(width: i32, height: i32, scale: f32, font: &str) -> Result<Self> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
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
            let icon_font = if font_exists(&dwrite, "Segoe Fluent Icons") { "Segoe Fluent Icons" } else { "Segoe MDL2 Assets" };
            let font = if font_exists(&dwrite, font) { font.to_string() } else { "Segoe UI".to_string() };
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
                formats: Vec::new(),
                art: None,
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
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        if (scale - self.scale).abs() > f32::EPSILON {
            self.scale = scale;
            self.formats.clear();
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
    }

    pub fn begin(&self) {
        unsafe {
            self.target.BeginDraw();
            self.target.SetTransform(&Matrix3x2::identity());
            self.target.Clear(Some(&c([0.0; 4])));
        }
    }

    /// Termina o quadro e envia para a janela na posição de tela `(x, y)`.
    pub fn present(&mut self, hwnd: HWND, x: i32, y: i32) -> Result<()> {
        unsafe {
            if let Err(e) = self.target.EndDraw(None, None) {
                if e.code() == D2DERR_RECREATE_TARGET {
                    self.art = self.art.take().map(|(id, conv, _)| (id, conv, None));
                }
                return Err(e);
            }
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let pos = POINT { x, y };
            let size = SIZE { cx: self.width, cy: self.height };
            let src = POINT { x: 0, y: 0 };
            UpdateLayeredWindow(hwnd, None, Some(&pos), Some(&size), self.mem_dc, Some(&src), windows::Win32::Foundation::COLORREF(0), Some(&blend), ULW_ALPHA)?;
        }
        Ok(())
    }

    /// Termina o quadro e salva como PNG (usado pelo modo `--snapshot`).
    pub fn save_png(&mut self, path: &str) -> Result<()> {
        unsafe {
            self.target.EndDraw(None, None)?;
            let _ = GdiFlush();
            let stride = self.width as u32 * 4;
            let data = std::slice::from_raw_parts(self.bits as *const u8, (stride * self.height as u32) as usize);
            let bmp = self.wic.CreateBitmapFromMemory(self.width as u32, self.height as u32, &GUID_WICPixelFormat32bppPBGRA, stride, data)?;
            let stream = self.wic.CreateStream()?;
            stream.InitializeFromFilename(&HSTRING::from(path), 0x40000000 /* GENERIC_WRITE */)?;
            let enc = self.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.unwrap();
            frame.Initialize(None)?;
            frame.SetSize(self.width as u32, self.height as u32)?;
            let mut fmt = GUID_WICPixelFormat32bppPBGRA;
            frame.SetPixelFormat(&mut fmt)?;
            frame.WriteSource(&bmp, std::ptr::null())?;
            frame.Commit()?;
            enc.Commit()?;
        }
        Ok(())
    }

    fn color(&self, col: Color) -> &ID2D1Brush {
        unsafe { self.brush.SetColor(&c(col)) };
        &self.brush
    }

    /// Retângulo arredondado com raios separados para cima e para baixo.
    pub fn round_rect(&self, r: Rect, top_radius: f32, bottom_radius: f32, col: Color) {
        unsafe {
            if (top_radius - bottom_radius).abs() < 0.01 {
                let rr = D2D1_ROUNDED_RECT { rect: r.d2d(), radiusX: top_radius, radiusY: top_radius };
                self.target.FillRoundedRectangle(&rr, self.color(col));
                return;
            }
            if let Ok(g) = self.factory.CreatePathGeometry() {
                if let Ok(sink) = g.Open() {
                    let (l, t, rt, b) = (r.x, r.y, r.x + r.w, r.y + r.h);
                    let tr = top_radius.min(r.w / 2.0).min(r.h / 2.0);
                    let br = bottom_radius.min(r.w / 2.0).min(r.h / 2.0);
                    let p = |x: f32, y: f32| D2D_POINT_2F { x, y };
                    let arc = |x: f32, y: f32, rad: f32| D2D1_ARC_SEGMENT {
                        point: p(x, y),
                        size: D2D_SIZE_F { width: rad, height: rad },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_SMALL,
                    };
                    sink.BeginFigure(p(l + tr, t), D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(p(rt - tr, t));
                    if tr > 0.0 {
                        sink.AddArc(&arc(rt, t + tr, tr));
                    }
                    sink.AddLine(p(rt, b - br));
                    if br > 0.0 {
                        sink.AddArc(&arc(rt - br, b, br));
                    }
                    sink.AddLine(p(l + br, b));
                    if br > 0.0 {
                        sink.AddArc(&arc(l, b - br, br));
                    }
                    sink.AddLine(p(l, t + tr));
                    if tr > 0.0 {
                        sink.AddArc(&arc(l + tr, t, tr));
                    }
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    let _ = sink.Close();
                    self.target.FillGeometry(&g, self.color(col), None);
                }
            }
        }
    }

    pub fn circle(&self, cx: f32, cy: f32, rad: f32, col: Color) {
        unsafe {
            let e = D2D1_ELLIPSE { point: D2D_POINT_2F { x: cx, y: cy }, radiusX: rad, radiusY: rad };
            self.target.FillEllipse(&e, self.color(col));
        }
    }

    fn format(&mut self, size: f32, icon: bool, align: Align, bold: bool) -> Option<IDWriteTextFormat> {
        let key = (size * 10.0) as u32 * 2 + bold as u32;
        let al = align as u8;
        if let Some((_, _, _, f)) = self.formats.iter().find(|(k, i, a, _)| *k == key && *i == icon && *a as u8 == al) {
            return Some(f.clone());
        }
        unsafe {
            let family = HSTRING::from(if icon { self.icon_font.as_str() } else { self.font.as_str() });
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
            let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
            if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&f) {
                let _ = f.SetTrimming(&trimming, &sign);
            }
            self.formats.push((key, icon, align, f.clone()));
            Some(f)
        }
    }

    pub fn text(&mut self, s: &str, r: Rect, size: f32, col: Color, align: Align, bold: bool) {
        if s.is_empty() || col[3] <= 0.0 {
            return;
        }
        let Some(f) = self.format(size, false, align, bold) else { return };
        let w: Vec<u16> = s.encode_utf16().collect();
        unsafe {
            self.target.DrawText(&w, &f, &r.d2d(), self.color(col), D2D1_DRAW_TEXT_OPTIONS_CLIP, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    pub fn icon(&mut self, glyph: char, r: Rect, size: f32, col: Color) {
        let Some(f) = self.format(size, true, Align::Center, false) else { return };
        let mut buf = [0u16; 2];
        let w = glyph.encode_utf16(&mut buf);
        unsafe {
            self.target.DrawText(w, &f, &r.d2d(), self.color(col), D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        }
    }

    /// Decodifica a capa (uma vez por música) e desenha com cantos arredondados.
    pub fn image(&mut self, id: u64, bytes: &[u8], r: Rect, radius: f32, alpha: f32) {
        if self.art.as_ref().map(|a| a.0) != Some(id) {
            self.art = decode(&self.wic, bytes).ok().map(|conv| (id, conv, None));
        }
        let Some((_, conv, bmp)) = self.art.as_mut() else { return };
        unsafe {
            if bmp.is_none() {
                *bmp = self.target.CreateBitmapFromWicBitmap(&*conv, None).ok();
            }
            let Some(b) = bmp.as_ref() else { return };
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

    pub fn clear_image(&mut self) {
        self.art = None;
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

fn decode(wic: &IWICImagingFactory, bytes: &[u8]) -> Result<IWICFormatConverter> {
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
        let conv2 = wic.CreateFormatConverter()?;
        conv2.Initialize(&bmp, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut)?;
        Ok(conv2)
    }
}

#[allow(dead_code)]
fn _unused(_: PCWSTR) {}
