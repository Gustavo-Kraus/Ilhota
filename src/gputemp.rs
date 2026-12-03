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

    pub struct Nvml {
        lib: HMODULE,
        dev: *mut core::ffi::c_void,
        temp: Temp,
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
                Some(Nvml { lib, dev, temp: std::mem::transmute(temp), shutdown: std::mem::transmute(shutdown) })
            }
        }

        /// °C da GPU 0.
        pub fn temp(&self) -> Option<u32> {
            let mut t = 0u32;
            // 0 = NVML_TEMPERATURE_GPU
            (unsafe { (self.temp)(self.dev, 0, &mut t) } == 0 && t > 0 && t < 130).then_some(t)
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
    }
}

pub use imp::Nvml;

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn read() {
        match super::Nvml::open() {
            Some(n) => println!("GPU {:?} °C", n.temp()),
            None => println!("sem NVML"),
        }
    }
}
