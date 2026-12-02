//! CPU, RAM e bateria. Leituras baratas, feitas só enquanto a ilha está aberta.

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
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
}

#[derive(Default)]
pub struct Sampler {
    last: Option<(u64, u64)>, // (idle, total)
    pub current: Snapshot,
}

fn ft(f: FILETIME) -> u64 {
    ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64
}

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

        self.current = s;
        s
    }
}
