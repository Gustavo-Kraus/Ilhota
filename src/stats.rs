//! CPU, RAM e bateria. Leituras baratas, feitas só enquanto a ilha está aberta.

#[cfg(windows)]
use windows::Win32::Foundation::FILETIME;
#[cfg(windows)]
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
#[cfg(windows)]
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
#[cfg(windows)]
use windows::Win32::System::Threading::GetSystemTimes;

#[derive(Clone, Copy, Debug, Default)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Snapshot {
    pub cpu: f32,
    pub ram: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub battery: Option<Battery>,
    /// Uso da GPU (motor 3D, somado entre processos). `None` = sem contador.
    pub gpu: Option<f32>,
}

/// Notebook fora da tomada.
#[cfg(windows)]
pub fn na_bateria() -> bool {
    let mut p = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut p) }.is_ok() && p.ACLineStatus == 0
}

#[cfg(target_os = "linux")]
pub use crate::linux::stats::Sampler;

#[cfg(windows)]
#[derive(Default)]
pub struct Sampler {
    last: Option<(u64, u64)>, // (idle, total)
    pub current: Snapshot,
    gpu: Option<Contador>,
    gpu_failed: bool,
    /// "% Processor Utility": o número do Gerenciador de Tarefas. Em alguns PCs o
    /// GetSystemTimes fica em 1-2% com a máquina ocupada; ele vira só reserva.
    cpu_pdh: Option<Contador>,
    cpu_failed: bool,
}

#[cfg(windows)]
/// Contador "GPU Engine" do Windows (o mesmo do Gerenciador de Tarefas). Nome em
/// inglês: o PDH traduz para o idioma do sistema.
pub struct Contador {
    query: isize,
    counter: isize,
}

#[cfg(windows)]
impl Contador {
    fn open() -> Option<Contador> {
        Contador::open_path(windows::core::w!("\\GPU Engine(*engtype_3D)\\Utilization Percentage"))
    }

    pub fn open_path(path: windows::core::PCWSTR) -> Option<Contador> {
        use windows::Win32::System::Performance::*;
        unsafe {
            let mut q = 0isize;
            if PdhOpenQueryW(None, 0, &mut q) != 0 {
                return None;
            }
            let mut c = 0isize;
            if PdhAddEnglishCounterW(q, path, 0, &mut c) != 0 {
                let _ = PdhCloseQuery(q);
                return None;
            }
            let _ = PdhCollectQueryData(q); // primeira leitura é a base
            Some(Contador { query: q, counter: c })
        }
    }

    /// O valor de cada instância (vazio = nenhuma).
    pub fn valores(&self) -> Option<Vec<f64>> {
        use windows::Win32::System::Performance::*;
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let (mut size, mut count) = (0u32, 0u32);
            let _ = PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
            if size == 0 {
                return Some(Vec::new());
            }
            // u64 garante alinhamento de PDH_FMT_COUNTERVALUE_ITEM_W (size segue em bytes)
            let mut buf = vec![0u64; (size as usize + 7) / 8];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(items)) != 0 {
                return None;
            }
            let list = std::slice::from_raw_parts(items, count as usize);
            Some(list.iter().map(|it| it.FmtValue.Anonymous.doubleValue).filter(|v| v.is_finite()).collect())
        }
    }

    /// A soma das porcentagens, em 0..1.
    fn read(&self) -> Option<f32> {
        Some((self.valores()?.iter().sum::<f64>() / 100.0).clamp(0.0, 1.0) as f32)
    }
}

#[cfg(windows)]
impl Drop for Contador {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::Performance::PdhCloseQuery(self.query);
        }
    }
}

#[cfg(windows)]
fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

#[cfg(windows)]
impl Sampler {
    pub fn sample(&mut self) -> Snapshot {
        let mut s = self.current;

        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_ok() {
            let idle = ft(idle);
            let total = ft(kernel) + ft(user); // kernel já inclui idle
            if let Some((li, lt)) = self.last {
                let dt = total.saturating_sub(lt);
                if dt > 0 {
                    let busy = dt.saturating_sub(idle.saturating_sub(li));
                    s.cpu = (busy as f32 / dt as f32).clamp(0.0, 1.0);
                }
            }
            self.last = Some((idle, total));
        }
        if self.cpu_pdh.is_none() && !self.cpu_failed {
            self.cpu_pdh = Contador::open_path(windows::core::w!("\\Processor Information(_Total)\\% Processor Utility"));
            self.cpu_failed = self.cpu_pdh.is_none();
        }
        if let Some(v) = self.cpu_pdh.as_ref().and_then(|c| c.read()) {
            s.cpu = v; // com turbo passa de 100%; read() já corta em 1.0
        }

        let mut m = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() {
            let gb = 1024.0 * 1024.0 * 1024.0;
            s.ram_total_gb = m.ullTotalPhys as f32 / gb;
            s.ram_used_gb = (m.ullTotalPhys - m.ullAvailPhys) as f32 / gb;
            s.ram = m.dwMemoryLoad as f32 / 100.0;
        }

        let mut p = SYSTEM_POWER_STATUS::default();
        s.battery = None;
        if unsafe { GetSystemPowerStatus(&mut p) }.is_ok() && p.BatteryFlag != 128 && p.BatteryLifePercent <= 100 {
            s.battery = Some(Battery { percent: p.BatteryLifePercent, charging: p.ACLineStatus == 1 });
        }

        if self.gpu.is_none() && !self.gpu_failed {
            self.gpu = Contador::open();
            self.gpu_failed = self.gpu.is_none();
        }
        s.gpu = self.gpu.as_ref().and_then(|g| g.read());

        self.current = s;
        s
    }
}

#[cfg(all(test, windows))]
mod live {
    /// `cargo test --release cpu_ao_vivo -- --ignored --nocapture`: compare com o Gerenciador de Tarefas.
    #[test]
    #[ignore]
    fn cpu_ao_vivo() {
        let mut s = super::Sampler::default();
        s.sample();
        for _ in 0..3 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let v = s.sample();
            println!("cpu {:.1}% (pdh: {})", v.cpu * 100.0, s.cpu_pdh.is_some());
        }
    }
}
