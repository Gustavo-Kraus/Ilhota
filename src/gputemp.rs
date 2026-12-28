//! Temperatura da placa de vídeo para o modo jogo.
//!
//! NVIDIA: pela NVML, a biblioteca que vem com o driver (`nvml.dll`), que também
//! dá uso e memória de vídeo. AMD, Intel e o que mais houver: pelo mesmo dado que
//! o Gerenciador de Tarefas mostra (`D3DKMTQueryAdapterInfo` com
//! KMTQAITYPE_ADAPTERPERFDATA, drivers WDDM 2.4+), só a temperatura.
//! Carregado só quando o modo jogo liga; sem nenhum dos dois, não aparece.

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

    struct NvmlLib {
        lib: HMODULE,
        dev: *mut core::ffi::c_void,
        temp: Temp,
        util: Option<Util>,
        mem: Option<Mem>,
        shutdown: Shutdown,
    }

    impl NvmlLib {
        fn open() -> Option<NvmlLib> {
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
                Some(NvmlLib { lib, dev, temp: std::mem::transmute(temp), util, mem, shutdown: std::mem::transmute(shutdown) })
            }
        }

        /// °C da GPU 0.
        fn temp(&self) -> Option<u32> {
            let mut t = 0u32;
            // 0 = NVML_TEMPERATURE_GPU
            (unsafe { (self.temp)(self.dev, 0, &mut t) } == 0 && t > 0 && t < 130).then_some(t)
        }

        /// Uso da GPU 0 (0..1).
        fn util(&self) -> Option<f32> {
            let mut u = [0u32; 2];
            (unsafe { (self.util?)(self.dev, &mut u) } == 0 && u[0] <= 100).then(|| u[0] as f32 / 100.0)
        }

        /// Memória de vídeo: (usada, total) em bytes.
        fn vram(&self) -> Option<(u64, u64)> {
            let mut m = [0u64; 3];
            (unsafe { (self.mem?)(self.dev, &mut m) } == 0 && m[0] > 0).then_some((m[2], m[0]))
        }
    }

    impl Drop for NvmlLib {
        fn drop(&mut self) {
            unsafe {
                (self.shutdown)();
                let _ = FreeLibrary(self.lib);
            }
        }
    }

    // ---------- qualquer placa: o dado do Gerenciador de Tarefas ----------
    // Declarações próprias (gdi32.dll) para não precisar da feature Wdk do windows-rs.

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct AdapterInfo {
        h_adapter: u32,
        luid_low: u32,
        luid_high: i32,
        sources: u32,
        precise: i32,
    }

    #[repr(C)]
    struct EnumAdapters2 {
        count: u32,
        adapters: *mut AdapterInfo,
    }

    #[repr(C)]
    struct QueryAdapterInfo {
        h_adapter: u32,
        kind: i32,
        data: *mut core::ffi::c_void,
        size: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct SegmentSize {
        dedicated_video: u64,
        dedicated_system: u64,
        shared_system: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct PerfData {
        physical_index: u32,
        memory_frequency: u64,
        max_memory_frequency: u64,
        max_memory_frequency_oc: u64,
        memory_bandwidth: u64,
        pcie_bandwidth: u64,
        fan_rpm: u32,
        power: u32,
        /// décimos de grau Celsius
        temperature: u32,
        power_state_override: u8,
    }

    const KMTQAITYPE_GETSEGMENTSIZE: i32 = 3;
    const KMTQAITYPE_ADAPTERPERFDATA: i32 = 62;

    #[link(name = "gdi32")]
    extern "system" {
        fn D3DKMTEnumAdapters2(p: *mut EnumAdapters2) -> i32;
        fn D3DKMTQueryAdapterInfo(p: *mut QueryAdapterInfo) -> i32;
        fn D3DKMTCloseAdapter(p: *const u32) -> i32;
    }

    fn query<T>(h: u32, kind: i32, out: &mut T) -> bool {
        let mut q = QueryAdapterInfo { h_adapter: h, kind, data: out as *mut T as *mut _, size: std::mem::size_of::<T>() as u32 };
        unsafe { D3DKMTQueryAdapterInfo(&mut q) >= 0 }
    }

    /// A placa com mais memória de vídeo própria (a dedicada, num notebook com duas).
    struct Kmt {
        adapter: u32,
    }

    impl Kmt {
        fn open() -> Option<Kmt> {
            unsafe {
                let mut e = EnumAdapters2 { count: 0, adapters: std::ptr::null_mut() };
                if D3DKMTEnumAdapters2(&mut e) < 0 || e.count == 0 {
                    return None;
                }
                let mut list = vec![AdapterInfo::default(); e.count as usize];
                e.adapters = list.as_mut_ptr();
                if D3DKMTEnumAdapters2(&mut e) < 0 {
                    return None;
                }
                list.truncate(e.count as usize);
                let mut best: Option<(u64, u32)> = None;
                for a in &list {
                    let mut seg = SegmentSize::default();
                    let vram = if query(a.h_adapter, KMTQAITYPE_GETSEGMENTSIZE, &mut seg) { seg.dedicated_video } else { 0 };
                    let mut perf = PerfData::default();
                    // só serve se o driver der a temperatura
                    let has_temp = query(a.h_adapter, KMTQAITYPE_ADAPTERPERFDATA, &mut perf) && perf.temperature > 0;
                    if has_temp && best.is_none_or(|(v, _)| vram > v) {
                        best = Some((vram, a.h_adapter));
                    }
                }
                for a in &list {
                    if best.is_none_or(|(_, h)| h != a.h_adapter) {
                        D3DKMTCloseAdapter(&a.h_adapter);
                    }
                }
                best.map(|(_, adapter)| Kmt { adapter })
            }
        }

        fn temp(&self) -> Option<u32> {
            let mut perf = PerfData::default();
            if !query(self.adapter, KMTQAITYPE_ADAPTERPERFDATA, &mut perf) {
                return None;
            }
            let c = (perf.temperature + 5) / 10;
            (c > 0 && c < 130).then_some(c)
        }
    }

    impl Drop for Kmt {
        fn drop(&mut self) {
            unsafe {
                D3DKMTCloseAdapter(&self.adapter);
            }
        }
    }

    /// NVIDIA pela NVML; se não houver, qualquer placa pelo dado do Windows.
    pub struct Gpu {
        nv: Option<NvmlLib>,
        kmt: Option<Kmt>,
    }

    impl Gpu {
        pub fn open() -> Option<Gpu> {
            let nv = NvmlLib::open();
            let kmt = if nv.is_some() { None } else { Kmt::open() };
            (nv.is_some() || kmt.is_some()).then_some(Gpu { nv, kmt })
        }

        /// °C da placa de vídeo.
        pub fn temp(&self) -> Option<u32> {
            self.nv.as_ref().and_then(|n| n.temp()).or_else(|| self.kmt.as_ref().and_then(|k| k.temp()))
        }

        /// Uso (0..1): só NVIDIA.
        pub fn util(&self) -> Option<f32> {
            self.nv.as_ref().and_then(|n| n.util())
        }

        /// Memória de vídeo (usada, total): só NVIDIA.
        pub fn vram(&self) -> Option<(u64, u64)> {
            self.nv.as_ref().and_then(|n| n.vram())
        }
    }

    /// Para o teste ao vivo: a temperatura pelo caminho do Windows, mesmo com NVIDIA.
    #[cfg(test)]
    pub fn kmt_temp() -> Option<u32> {
        Kmt::open().and_then(|k| k.temp())
    }
}

/// Linux: AMD e Intel pelo sysfs; NVIDIA pela mesma NVML do Windows.
#[cfg(not(windows))]
mod imp {
    use std::ffi::c_void;
    use std::path::PathBuf;

    pub enum Gpu {
        Sys { dev: PathBuf, temp: Option<PathBuf> },
        Nvidia(Nvml),
    }

    pub struct Nvml {
        lib: *mut c_void,
        dev: *mut c_void,
    }

    fn numero(p: PathBuf) -> Option<u64> {
        std::fs::read_to_string(p).ok()?.trim().parse().ok()
    }

    impl Nvml {
        fn open() -> Option<Nvml> {
            unsafe {
                let lib = libc::dlopen(c"libnvidia-ml.so.1".as_ptr(), libc::RTLD_LAZY);
                if lib.is_null() {
                    return None;
                }
                let mut n = Nvml { lib, dev: std::ptr::null_mut() };
                let init: extern "C" fn() -> i32 = std::mem::transmute(n.f(c"nvmlInit_v2")?);
                let pega: extern "C" fn(u32, *mut *mut c_void) -> i32 = std::mem::transmute(n.f(c"nvmlDeviceGetHandleByIndex_v2")?);
                (init() == 0 && pega(0, &mut n.dev) == 0 && !n.dev.is_null()).then_some(n)
            }
        }
        fn f(&self, nome: &std::ffi::CStr) -> Option<*mut c_void> {
            let p = unsafe { libc::dlsym(self.lib, nome.as_ptr()) };
            (!p.is_null()).then_some(p)
        }
    }

    impl Drop for Nvml {
        fn drop(&mut self) {
            unsafe {
                if let Some(f) = self.f(c"nvmlShutdown") {
                    std::mem::transmute::<_, extern "C" fn() -> i32>(f)();
                }
                libc::dlclose(self.lib);
            }
        }
    }

    impl Gpu {
        pub fn open() -> Option<Gpu> {
            if let Some(n) = Nvml::open() {
                return Some(Gpu::Nvidia(n));
            }
            // com duas placas, a de mais memória (a dedicada)
            let dev = std::fs::read_dir("/sys/class/drm").ok()?.flatten().map(|e| e.path().join("device")).filter(|d| d.join("gpu_busy_percent").exists()).max_by_key(|d| numero(d.join("mem_info_vram_total")))?;
            let temp = std::fs::read_dir(dev.join("hwmon")).ok().and_then(|r| r.flatten().map(|e| e.path().join("temp1_input")).find(|p| p.exists()));
            Some(Gpu::Sys { dev, temp })
        }
        pub fn temp(&self) -> Option<u32> {
            let t = match self {
                Gpu::Sys { temp, .. } => numero(temp.clone()?)? as u32 / 1000,
                Gpu::Nvidia(n) => {
                    let mut t = 0;
                    let f: extern "C" fn(*mut c_void, i32, *mut u32) -> i32 = unsafe { std::mem::transmute(n.f(c"nvmlDeviceGetTemperature")?) };
                    (f(n.dev, 0, &mut t) == 0).then_some(t)?
                }
            };
            (t > 0 && t < 130).then_some(t)
        }
        /// 0..1
        pub fn util(&self) -> Option<f32> {
            let u = match self {
                Gpu::Sys { dev, .. } => numero(dev.join("gpu_busy_percent"))? as u32,
                Gpu::Nvidia(n) => {
                    let mut u = [0u32; 2];
                    let f: extern "C" fn(*mut c_void, *mut [u32; 2]) -> i32 = unsafe { std::mem::transmute(n.f(c"nvmlDeviceGetUtilizationRates")?) };
                    (f(n.dev, &mut u) == 0).then_some(u[0])?
                }
            };
            (u <= 100).then_some(u as f32 / 100.0)
        }
        /// (usada, total) em bytes
        pub fn vram(&self) -> Option<(u64, u64)> {
            match self {
                Gpu::Sys { dev, .. } => Some((numero(dev.join("mem_info_vram_used"))?, numero(dev.join("mem_info_vram_total")).filter(|t| *t > 0)?)),
                Gpu::Nvidia(n) => {
                    let mut m = [0u64; 3];
                    let f: extern "C" fn(*mut c_void, *mut [u64; 3]) -> i32 = unsafe { std::mem::transmute(n.f(c"nvmlDeviceGetMemoryInfo")?) };
                    (f(n.dev, &mut m) == 0 && m[0] > 0).then_some((m[2], m[0]))
                }
            }
        }
    }
}

pub use imp::Gpu;

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn read() {
        match super::Gpu::open() {
            Some(n) => println!("GPU {:?} °C, uso {:?}, VRAM {:?}", n.temp(), n.util(), n.vram()),
            None => println!("sem leitura da placa"),
        }
        #[cfg(windows)]
        println!("pelo Windows (D3DKMT): {:?} °C", super::imp::kmt_temp());
    }
}
