//! Ícone da Ilhota, desenhado em código (sem arquivo de recurso): um quadrado
//! arredondado em degradê com a "ilha" preta no topo. Serve para a bandeja, a
//! janela do explorador e o .ico do atalho do menu Iniciar.

#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{CreateBitmap, CreateDIBSection, DeleteObject, GetDC, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{CreateIconIndirect, HICON, ICONINFO};

use crate::render::{Fill, Rect, Renderer, Shape};

fn paint(r: &mut Renderer, size: i32) {
    let s = size as f32;
    r.begin();
    let bg = Shape { rect: Rect::new(0.0, 0.0, s, s), top_r: s * 0.24, bottom_r: s * 0.24, ear_r: 0.0 };
    r.fill_shape(&bg, &Fill::Radial { cx: s * 0.25, cy: s * 0.15, rx: s * 1.25, ry: s * 1.25, inner: [0.55, 0.88, 1.0, 1.0], outer: [0.22, 0.38, 0.95, 1.0] });
    // a ilha
    let pw = s * 0.62;
    let ph = s * 0.2;
    let pill = Shape { rect: Rect::new((s - pw) / 2.0, s * 0.17, pw, ph), top_r: ph / 2.0, bottom_r: ph / 2.0, ear_r: 0.0 };
    r.fill_shape(&pill, &Fill::Solid([0.03, 0.03, 0.05, 1.0]));
    // pontinho de "ao vivo" na ilha
    r.circle(pill.rect.x + pw - ph * 0.62, pill.rect.y + ph / 2.0, ph * 0.22, [0.35, 0.95, 0.55, 1.0]);
    // barrinhas de "tocando", só onde há espaço
    if size >= 24 {
        let bw = s * 0.075;
        let heights = [0.16, 0.28, 0.2, 0.32, 0.14];
        let total = bw * 5.0 + bw * 0.9 * 4.0;
        let x0 = (s - total) / 2.0;
        let base = s * 0.8;
        for (i, h) in heights.iter().enumerate() {
            let hh = s * h;
            r.round_rect(Rect::new(x0 + i as f32 * bw * 1.9, base - hh, bw, hh), bw / 2.0, [1.0, 1.0, 1.0, 0.9]);
        }
    }
}

/// Pixels ARGB em ordem de rede, com alfa reto (bandeja do Plasma).
#[cfg(target_os = "linux")]
pub fn argb(size: i32) -> Option<Vec<u8>> {
    let mut r = Renderer::new(size, size, 1.0, "Noto Sans").ok()?;
    paint(&mut r, size);
    let mut px = vec![0u8; (size * size * 4) as usize];
    r.copy_bgra(&mut px);
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        let f = |v: u8| if a == 0 { 0 } else { (v as u32 * 255 / a).min(255) as u8 };
        let (b, g, r) = (f(p[0]), f(p[1]), f(p[2]));
        p.copy_from_slice(&[a as u8, r, g, b]);
    }
    Some(px)
}

/// HICON para a bandeja/janela.
#[cfg(windows)]
pub fn hicon(size: i32) -> Option<HICON> {
    let mut r = Renderer::new(size, size, 1.0, "Segoe UI").ok()?;
    paint(&mut r, size);
    let mut px = r.end_pixels()?;
    // ícones querem alfa "reto": desfaz o pré-multiplicado
    for p in px.chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a > 0 && a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: size, biHeight: -size, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() },
            ..Default::default()
        };
        let dc = GetDC(None);
        let mut bits = std::ptr::null_mut();
        let color = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        ReleaseDC(None, dc);
        let color = color?;
        std::ptr::copy_nonoverlapping(px.as_ptr(), bits as *mut u8, px.len());
        let mask = CreateBitmap(size, size, 1, 1, None);
        let info = ICONINFO { fIcon: true.into(), xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&info).ok();
        let _ = DeleteObject(color);
        let _ = DeleteObject(mask);
        icon
    }
}

/// Arquivo .ico com várias resoluções (entradas PNG, aceitas desde o Vista).
pub fn ico_bytes(tmp_dir: &std::path::Path) -> Option<Vec<u8>> {
    let mut pngs = Vec::new();
    for sz in [16, 24, 32, 48, 64, 256] {
        let path = tmp_dir.join(format!("ilhota-icon-{sz}.png"));
        let mut r = Renderer::new(sz, sz, 1.0, "Segoe UI").ok()?;
        paint(&mut r, sz);
        r.save_png(&path.to_string_lossy()).ok()?;
        let bytes = std::fs::read(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        pngs.push((sz, bytes));
    }
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(pngs.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * pngs.len() as u32;
    for (sz, png) in &pngs {
        let d = if *sz >= 256 { 0u8 } else { *sz as u8 };
        out.extend_from_slice(&[d, d, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes()); // planos
        out.extend_from_slice(&32u16.to_le_bytes()); // bits por pixel
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in pngs {
        out.extend_from_slice(&png);
    }
    Some(out)
}

/// PNG grande do ícone (para conferir o desenho).
pub fn save_png(size: i32, path: &std::path::Path) -> Option<()> {
    let mut r = Renderer::new(size, size, 1.0, "Segoe UI").ok()?;
    paint(&mut r, size);
    r.save_png(&path.to_string_lossy()).ok()
}
