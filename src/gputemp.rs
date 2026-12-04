//! Temperatura da placa de vídeo NVIDIA pela NVML, a biblioteca que vem com o
//! driver (`nvml.dll` no Windows, `libnvidia-ml.so.1` no Linux — mesma API).
//! Carregada só quando o modo jogo liga; sem NVIDIA, simplesmente não aparece.

#[cfg(windows)]
mod imp {
    use windows::core::{s, w};
    use windows::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type Init = unsafe extern "C" fn() -> i32;
    type Handle = unsafe extern "C" fn(u32, *mut *mut core::ffi::c_void) -> i32;
    type Temp = unsafe extern "C" fn(*mut core::ffi::c_void, i32, *mut u32) -> i32;
    type Shutdown = unsafe extern "C" fn() -> i32;
    /// nvmlUtilization_t { gpu, memory } (%)
    type Util = unsafe extern "C" fn(*mut core::ffi::c_void, *mut [u32; 2]) -> i32;
    /// nvmlMemory_t { total, free, used } (bytes)
    type Mem = unsafe extern "C" fn(*mut core::ffi::c_void, *mut [u64; 3]) -> i32;

    pub struct Nvml {
        lib: HMODULE,
        dev: *mut core::ffi::c_void,
        temp: Temp,
        util: Option<Util>,
        mem: Option<Mem>,
        shutdown: Shutdown,
    }

    impl Nvml {
        pub fn open() -> Option<Nvml> {
            unsafe {
                let lib = LoadLibraryW(w!("nvml.dll")).ok()?;
                let get = |name| GetProcAddress(lib, name);
                let (Some(init), Some(handle), Some(temp), Some(shutdown)) = (get(s!("nvmlInit_v2")), get(s!("nvmlDeviceGetHandleByIndex_v2")), get(s!("nvmlDeviceGetTemperature")), get(s!("nvmlShutdown"))) else {
                    let _ = FreeLibrary(lib);
                    return None;
                };
                let init: Init = std::mem::transmute(init);
                let handle: Handle = std::mem::transmute(handle);
                if init() != 0 {
                    let _ = FreeLibrary(lib);
                    return None;
                }
                let mut dev = std::ptr::null_mut();
                if handle(0, &mut dev) != 0 || dev.is_null() {
                    let shutdown: Shutdown = std::mem::transmute(shutdown);
                    shutdown();
                    let _ = FreeLibrary(lib);
                    return None;
                }
                let util = get(s!("nvmlDeviceGetUtilizationRates")).map(|f| std::mem::transmute::<_, Util>(f));
                let mem = get(s!("nvmlDeviceGetMemoryInfo")).map(|f| std::mem::transmute::<_, Mem>(f));
                Some(Nvml { lib, dev, temp: std::mem::transmute(temp), util, mem, shutdown: std::mem::transmute(shutdown) })
            }
        }

        /// °C da GPU 0.
        pub fn temp(&self) -> Option<u32> {
            let mut t = 0u32;
            // 0 = NVML_TEMPERATURE_GPU
            (unsafe { (self.temp)(self.dev, 0, &mut t) } == 0 && t > 0 && t < 130).then_some(t)
        }

        /// Uso da GPU 0 (0..1).
        pub fn util(&self) -> Option<f32> {
            let mut u = [0u32; 2];
            (unsafe { (self.util?)(self.dev, &mut u) } == 0 && u[0] <= 100).then(|| u[0] as f32 / 100.0)
        }

        /// Memória de vídeo: (usada, total) em bytes.
        pub fn vram(&self) -> Option<(u64, u64)> {
            let mut m = [0u64; 3];
            (unsafe { (self.mem?)(self.dev, &mut m) } == 0 && m[0] > 0).then_some((m[2], m[0]))
        }
    }

    impl Drop for Nvml {
        fn drop(&mut self) {
            unsafe {
                (self.shutdown)();
                let _ = FreeLibrary(self.lib);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct Nvml;
    impl Nvml {
        pub fn open() -> Option<Nvml> {
            None // Linux: dlopen("libnvidia-ml.so.1"), mesmas funções
        }
        pub fn temp(&self) -> Option<u32> {
            None
        }
        pub fn util(&self) -> Option<f32> {
            None
        }
        pub fn vram(&self) -> Option<(u64, u64)> {
            None
        }
    }
}

pub use imp::Nvml;

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn read() {
        match super::Nvml::open() {
            Some(n) => println!("GPU {:?} °C, uso {:?}, VRAM {:?}", n.temp(), n.util(), n.vram()),
            None => println!("sem NVML"),
        }
    }
}
