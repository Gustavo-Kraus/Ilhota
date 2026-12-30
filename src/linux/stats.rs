//! CPU, memória e bateria lidos de /proc e /sys.

use crate::stats::{Battery, Snapshot};

#[derive(Default)]
pub struct Sampler {
    last: Option<(u64, u64)>, // (ocioso, total)
    pub current: Snapshot,
    gpu: Option<Option<crate::gputemp::Gpu>>,
}

impl Sampler {
    pub fn sample(&mut self) -> Snapshot {
        if let Some((idle, total)) = cpu_times() {
            if let Some((li, lt)) = self.last {
                let dt = total.saturating_sub(lt);
                if dt > 0 {
                    self.current.cpu = (1.0 - idle.saturating_sub(li) as f32 / dt as f32).clamp(0.0, 1.0);
                }
            }
            self.last = Some((idle, total));
        }
        if let Some((total_kb, avail_kb)) = mem() {
            let used = total_kb.saturating_sub(avail_kb);
            self.current.ram = used as f32 / total_kb.max(1) as f32;
            self.current.ram_used_gb = used as f32 / 1048576.0;
            self.current.ram_total_gb = total_kb as f32 / 1048576.0;
        }
        self.current.battery = battery();
        self.current.gpu = self.gpu.get_or_insert_with(crate::gputemp::Gpu::open).as_ref().and_then(|g| g.util());
        self.current
    }
}

fn cpu_times() -> Option<(u64, u64)> {
    let s = std::fs::read_to_string("/proc/stat").ok()?;
    let line = s.lines().next()?;
    let v: Vec<u64> = line.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    let idle = v[3] + v.get(4).copied().unwrap_or(0); // idle + iowait
    Some((idle, v.iter().take(8).sum()))
}

fn mem() -> Option<(u64, u64)> {
    let s = std::fs::read_to_string("/proc/meminfo").ok()?;
    let field = |name: &str| s.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)).and_then(|n| n.parse::<u64>().ok());
    Some((field("MemTotal:")?, field("MemAvailable:")?))
}

pub fn battery() -> Option<Battery> {
    for e in std::fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let p = e.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" || std::fs::read_to_string(p.join("scope")).is_ok_and(|s| s.trim() == "Device") {
            continue; // mouse/fone sem fio aparecem aqui também
        }
        // sem capacity legível, pula esta e vê a próxima bateria
        let Ok(raw) = std::fs::read_to_string(p.join("capacity")) else { continue };
        let Ok(pct) = raw.trim().parse::<u8>() else { continue };
        let status = std::fs::read_to_string(p.join("status")).unwrap_or_default();
        let st = status.trim();
        return Some(Battery { percent: pct.min(100), charging: st == "Charging" || st == "Full" || st == "Not charging" || na_tomada() });
    }
    None
}

/// (carga da bateria, na tomada).
pub fn energia() -> (Option<u8>, bool) {
    let b = battery();
    (b.map(|b| b.percent), na_tomada())
}

fn na_tomada() -> bool {
    tomada_em("/sys/class/power_supply".as_ref())
}

/// Alguma fonte que alimenta o PC está ligada. Mouse e fone sem fio também dizem `online`.
fn tomada_em(dir: &std::path::Path) -> bool {
    let le = |p: std::path::PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| le(e.path().join("online")).trim() == "1" && le(e.path().join("scope")).trim() != "Device")
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn mouse_ligado_nao_e_tomada() {
        let d = std::env::temp_dir().join(format!("ilhota-tomada-{}", std::process::id()));
        let poe = |n: &str, a: &str, v: &str| {
            std::fs::create_dir_all(d.join(n)).unwrap();
            std::fs::write(d.join(n).join(a), v).unwrap();
        };
        poe("AC", "online", "0\n");
        poe("mouse", "online", "1\n");
        poe("mouse", "scope", "Device\n");
        assert!(!tomada_em(&d));
        poe("AC", "online", "1\n");
        assert!(tomada_em(&d));
        let _ = std::fs::remove_dir_all(&d);
    }
}
