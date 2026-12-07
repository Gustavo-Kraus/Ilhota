//! Desfoque acrílico atrás da dock: o vidro pelo Windows.UI.Composition (cantos
//! redondos de verdade) ou o desfoque antigo, e a janela dele seguindo o fundo da dock.

use super::*;

// ---------- desfoque acrílico atrás da dock ----------

#[repr(C)]
struct AccentPolicy {
    state: u32,
    flags: u32,
    color: u32,
    anim: u32,
}

#[repr(C)]
struct CompositionData {
    attrib: u32,
    data: *mut core::ffi::c_void,
    size: usize,
}

/// Liga o acrílico (desfoque + ruído) na janela, com a cor `abgr` por cima.
fn set_accent(h: HWND, abgr: u32) -> bool {
    unsafe {
        let Ok(user) = GetModuleHandleW(w!("user32.dll")) else { return false };
        let Some(f) = GetProcAddress(user, s!("SetWindowCompositionAttribute")) else { return false };
        let f: unsafe extern "system" fn(HWND, *mut CompositionData) -> BOOL = std::mem::transmute(f);
        // 3 = desfoque atrás (respeita o recorte arredondado; o acrílico, 4, pinta o retângulo todo)
        let mut acc = AccentPolicy { state: 3, flags: 0, color: abgr, anim: 0 };
        let mut data = CompositionData { attrib: 19, data: &mut acc as *mut _ as *mut _, size: std::mem::size_of::<AccentPolicy>() };
        f(h, &mut data).as_bool()
    }
}

/// Vidro da dock: o fundo desfocado do Windows (HostBackdropBrush) num visual
/// recortado por um retângulo de cantos redondos.
pub(super) struct Glass {
    _queue: windows::System::DispatcherQueueController,
    _target: windows::UI::Composition::Desktop::DesktopWindowTarget,
    _visual: windows::UI::Composition::SpriteVisual,
    geom: windows::UI::Composition::CompositionRoundedRectangleGeometry,
}

impl Glass {
    pub(super) fn new(h: HWND) -> Option<Glass> {
        use windows::core::Interface;
        use windows::Foundation::Numerics::Vector2;
        use windows::UI::Composition::Compositor;
        use windows::Win32::System::WinRT::Composition::ICompositorDesktopInterop;
        use windows::Win32::System::WinRT::{CreateDispatcherQueueController, DispatcherQueueOptions, DQTAT_COM_NONE, DQTYPE_THREAD_CURRENT};
        let r = (|| -> windows::core::Result<Glass> {
            unsafe {
                let on: BOOL = true.into();
                // 17 = DWMWA_USE_HOSTBACKDROPBRUSH
                DwmSetWindowAttribute(h, DWMWINDOWATTRIBUTE(17), &on as *const _ as _, 4)?;
                let opts = DispatcherQueueOptions { dwSize: std::mem::size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_NONE };
                let queue = CreateDispatcherQueueController(opts)?;
                let comp = Compositor::new()?;
                let target = comp.cast::<ICompositorDesktopInterop>()?.CreateDesktopWindowTarget(h, true)?;
                let visual = comp.CreateSpriteVisual()?;
                visual.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
                visual.SetBrush(&comp.CreateHostBackdropBrush()?)?;
                let geom = comp.CreateRoundedRectangleGeometry()?;
                visual.SetClip(&comp.CreateGeometricClipWithGeometry(&geom)?)?;
                target.SetRoot(&visual)?;
                Ok(Glass { _queue: queue, _target: target, _visual: visual, geom })
            }
        })();
        match r {
            Ok(g) => Some(g),
            Err(e) => {
                crate::log(&format!("dock: vidro sem Composition ({e})"));
                None
            }
        }
    }

    fn shape(&self, w: f32, h: f32, radius: f32) {
        use windows::Foundation::Numerics::Vector2;
        let r = radius.min(h / 2.0).min(w / 2.0);
        let _ = self.geom.SetSize(Vector2 { X: w, Y: h });
        let _ = self.geom.SetCornerRadius(Vector2 { X: r, Y: r });
    }
}

pub(super) fn make_blur(hinst: HINSTANCE) -> Option<HWND> {
    unsafe {
        // sem bitmap de redirecionamento: só o visual do Composition aparece
        let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_NOREDIRECTIONBITMAP;
        let h = CreateWindowExW(ex, w!("IlhotaDockBlur"), w!("Ilhota Dock Blur"), WS_POPUP, 0, 0, 10, 10, None, None, hinst, None).ok()?;
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &corner as *const _ as _, 4);
        let none: u32 = 0xFFFF_FFFE;
        let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &none as *const _ as _, 4);
        Some(h)
    }
}

/// Cor (0..1) → AABBGGRR do acrílico.
pub(super) fn abgr(c: Color, a: f32) -> u32 {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
    (b(a) << 24) | (b(c[2]) << 16) | (b(c[1]) << 8) | b(c[0])
}

impl Dock {
    pub(super) fn blur_on(&self) -> bool {
        self.cfg.dock_blur && !self.blur.is_invalid() && self.theme_name() != "claro"
    }

    /// O vidro desfocado segue o fundo da dock (embaixo dela).
    pub(super) fn update_blur(&mut self, tint: Color) {
        if self.blur.is_invalid() {
            return;
        }
        let on = self.blur_on() && !self.fullscreen;
        let b = self.bar;
        // cobre o fundo inteiro (a borda meio-pixel do desenho também)
        let x = self.pos.0 + b.x.floor() as i32;
        let y = self.pos.1 + b.y.floor() as i32;
        let (bw, bh) = ((b.x + b.w).ceil() as i32 - b.x.floor() as i32, (b.y + b.h).ceil() as i32 - b.y.floor() as i32);
        let visible = on && bw > 4 && y < self.floor - 2;
        let want = if visible { (x, y, bw, bh) } else { (0, 0, 0, 0) };
        if want == self.blur_rect {
            return;
        }
        self.blur_rect = want;
        unsafe {
            if !visible {
                let _ = ShowWindow(self.blur, SW_HIDE);
                return;
            }
            let _ = SetWindowPos(self.blur, self.hwnd, x, y, bw, bh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let rad = (self.metrics().radius * 2.0) as i32;
            if let Some(g) = &self.glass {
                g.shape(bw as f32, bh as f32, self.metrics().radius);
            } else {
                // sem Composition: desfoque antigo (o Windows novo ignora o recorte)
                let rgn = CreateRoundRectRgn(0, 0, bw + 1, bh + 1, rad, rad);
                let _ = SetWindowRgn(self.blur, rgn, true);
                set_accent(self.blur, abgr(tint, 0.0));
            }
        }
    }
}
