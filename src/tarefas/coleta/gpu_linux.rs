//! Placas de vídeo pelo DRM: uso, memória e temperatura do /sys e, por processo, o
//! `fdinfo` de quem tem a placa aberta (amdgpu, i915 e xe).
//! NVIDIA com o driver próprio: uso, memória e temperatura pela NVML de `gputemp`.
//! shortcut: a NVML não dá o uso por processo aqui; `nvmlDeviceGetProcessUtilization` daria.

use super::{ler_curto, texto, Fixo, Gpu, Totais};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

struct Placa {
    base: Gpu,
    /// Placa que o sistema desligou para economizar: ler os sensores a acordaria.
    energia: Fixo,
    uso: Fixo,
    dedicada: Fixo,
    compartilhada: Fixo,
    temp: Fixo,
}

/// Placa com o driver da NVIDIA: (dados fixos, se está acordada, leitura).
struct Nvidia(Gpu, Fixo, crate::gputemp::Gpu);

fn nvidia() -> Option<Nvidia> {
    let e = std::fs::read_dir("/proc/driver/nvidia/gpus").ok()?.flatten().next()?;
    let nome = e.file_name().to_string_lossy().into_owned();
    let d = Path::new("/sys/bus/pci/devices").join(&nome);
    let g = crate::gputemp::Gpu::open().filter(|g| matches!(g, crate::gputemp::Gpu::Nvidia(_)))?;
    let base = Gpu {
        id: endereco(&nome)?,
        nome: super::aparelhos::nome_pci(&d).unwrap_or_else(|| "NVIDIA".into()),
        dedicada_total: g.vram().map_or(0, |v| v.1),
        driver: format!("nvidia {}", texto("/sys/module/nvidia/version").unwrap_or_default()),
        ..Default::default()
    };
    Some(Nvidia(base, Fixo::novo(d.join("power/runtime_status")), g))
}

/// Contadores de um cliente da placa, por tipo de motor (a ordem de `MOTORES`).
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Cliente {
    ns: [u64; 4],
    ciclos: [u64; 4],
    ciclos_total: [u64; 4],
}

impl Cliente {
    /// Fração (0..1) de cada motor desde `antes`.
    fn uso(&self, antes: &Cliente, dt: f64) -> [f32; 4] {
        std::array::from_fn(|i| {
            let ns = self.ns[i].saturating_sub(antes.ns[i]) as f64 / 1e9 / dt;
            let total = self.ciclos_total[i].saturating_sub(antes.ciclos_total[i]);
            let ciclos = if total > 0 { self.ciclos[i].saturating_sub(antes.ciclos[i]) as f64 / total as f64 } else { 0.0 };
            (ns + ciclos).min(1.0) as f32
        })
    }
}

fn motor(nome: &str) -> Option<usize> {
    Some(match nome {
        "gfx" | "compute" | "render" | "rcs" | "ccs" => 0,
        "dma" | "copy" | "bcs" => 1,
        "dec" | "jpeg" | "video" | "video-enhance" | "vcs" | "vecs" => 2,
        "enc" | "enc_1" => 3,
        _ => return None,
    })
}

/// "0000:06:00.0" → número.
fn endereco(s: &str) -> Option<u64> {
    u64::from_str_radix(&s.trim().replace([':', '.'], ""), 16).ok()
}

/// `fdinfo` → (placa, cliente, contadores).
fn interpretar(t: &str) -> Option<(u64, u64, Cliente)> {
    let (mut placa, mut id, mut c) = (None, None, Cliente::default());
    for l in t.lines() {
        let Some((k, v)) = l.strip_prefix("drm-").and_then(|l| l.split_once(':')) else { continue };
        let n = || v.split_ascii_whitespace().next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
        if k == "pdev" {
            placa = endereco(v);
        } else if k == "client-id" {
            id = Some(n());
        } else if let Some(i) = k.strip_prefix("engine-").and_then(motor) {
            c.ns[i] += n();
        } else if let Some(i) = k.strip_prefix("cycles-").and_then(motor) {
            c.ciclos[i] += n();
        } else if let Some(i) = k.strip_prefix("total-cycles-").and_then(motor) {
            c.ciclos_total[i] = c.ciclos_total[i].max(n());
        }
    }
    Some((placa?, id?, c))
}

fn placas() -> Vec<Placa> {
    let mut v = Vec::new();
    for e in std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten() {
        let nome = e.file_name().to_string_lossy().into_owned();
        // "card1", não "card1-DP-1"
        if !nome.strip_prefix("card").is_some_and(|n| n.bytes().all(|c| c.is_ascii_digit())) {
            continue;
        }
        let d = e.path().join("device");
        let Ok(driver) = std::fs::read_link(d.join("driver")) else { continue };
        let driver = driver.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !["amdgpu", "radeon", "i915", "xe"].contains(&driver.as_str()) {
            continue;
        }
        let Some(id) = std::fs::canonicalize(&d).ok().and_then(|p| endereco(p.file_name()?.to_str()?)) else { continue };
        let n = |a: &str| texto(d.join(a)).and_then(|s| s.parse().ok()).unwrap_or(0);
        let hwmon = |a: &str| hwmon(&d).map(|h| h.join(a)).unwrap_or_default();
        v.push(Placa {
            base: Gpu {
                id,
                nome: super::aparelhos::nome_pci(&d).unwrap_or_else(|| driver.clone()),
                dedicada_total: n("mem_info_vram_total"),
                compartilhada_total: n("mem_info_gtt_total"),
                driver: format!("{driver} ({})", texto("/proc/sys/kernel/osrelease").unwrap_or_default()),
                ..Default::default()
            },
            energia: Fixo::novo(d.join("power/runtime_status")),
            uso: Fixo::novo(d.join("gpu_busy_percent")),
            dedicada: Fixo::novo(d.join("mem_info_vram_used")),
            compartilhada: Fixo::novo(d.join("mem_info_gtt_used")),
            temp: Fixo::novo(hwmon("temp1_input")),
        });
    }
    v.sort_by_key(|p| p.base.id);
    v
}

/// Pasta dos sensores de um aparelho.
pub fn hwmon(aparelho: &Path) -> Option<PathBuf> {
    [aparelho.join("hwmon"), aparelho.to_path_buf()].iter().find_map(|d| std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("hwmon") && n != "hwmon")))
}

pub struct Amostrador {
    placas: Vec<Placa>,
    nvidia: Option<Nvidia>,
    /// Descritores da placa abertos por cada processo.
    abertos: HashMap<u32, Vec<u32>>,
    vivos: HashSet<u32>,
    antes: HashMap<(u64, u64), Cliente>,
}

impl Amostrador {
    pub fn novo() -> Amostrador {
        Amostrador { placas: placas(), nvidia: nvidia(), abertos: HashMap::new(), vivos: HashSet::new(), antes: HashMap::new() }
    }

    /// Chamar para cada processo da amostra: de vez em quando (cada um na sua vez) procura
    /// os descritores da placa entre os dele, que é a parte cara.
    pub fn vigiar(&mut self, pid: u32, meu: bool, n: u32, volta: u64) {
        if !meu || self.placas.is_empty() {
            return;
        }
        self.vivos.insert(pid);
        if n != 2 && !(volta + pid as u64).is_multiple_of(30) {
            return;
        }
        let (mut clientes, mut curto) = (HashSet::new(), [0u8; 4096]);
        let fds: Vec<u32> = std::fs::read_dir(format!("/proc/{pid}/fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| std::fs::read_link(e.path()).is_ok_and(|l| l.starts_with("/dev/dri")))
            .filter_map(|e| e.file_name().to_str()?.parse().ok())
            // o mesmo cliente aparece em vários descritores: basta um
            .filter(|fd: &u32| ler_curto(&format!("/proc/{pid}/fdinfo/{fd}"), &mut curto).and_then(|b| interpretar(std::str::from_utf8(b).ok()?)).is_some_and(|(placa, id, _)| clientes.insert((placa, id))))
            .collect();
        if fds.is_empty() {
            self.abertos.remove(&pid);
        } else {
            self.abertos.insert(pid, fds);
        }
    }

    /// Preenche as placas de `t` e devolve o uso (0..1) por processo.
    pub fn amostra(&mut self, t: &mut Totais, dt: f64, buf: &mut Vec<u8>) -> HashMap<u32, f32> {
        let vivos = std::mem::take(&mut self.vivos);
        self.abertos.retain(|p, _| vivos.contains(p));
        let mut agora = HashMap::new();
        let mut por_pid = HashMap::new();
        let mut motores: HashMap<u64, [f32; 4]> = HashMap::new();
        let mut curto = [0u8; 4096];
        for (pid, fds) in &self.abertos {
            let mut soma = [0f32; 4];
            for fd in fds {
                let Some((placa, id, c)) = ler_curto(&format!("/proc/{pid}/fdinfo/{fd}"), &mut curto).and_then(|b| interpretar(std::str::from_utf8(b).ok()?)) else { continue };
                // o mesmo cliente pode estar em dois processos
                if agora.insert((placa, id), c).is_some() || dt <= 0.0 {
                    continue;
                }
                let Some(antes) = self.antes.get(&(placa, id)) else { continue };
                let m = motores.entry(placa).or_default();
                for (i, u) in c.uso(antes, dt).into_iter().enumerate() {
                    soma[i] += u;
                    m[i] = (m[i] + u).min(1.0);
                }
            }
            let u = soma.into_iter().fold(0.0, f32::max).min(1.0);
            if u > 0.0 {
                por_pid.insert(*pid, u);
            }
        }
        self.antes = agora;
        for p in &self.placas {
            let mut g = p.base.clone();
            if p.energia.ler(buf).trim() != "suspended" {
                g.motores = motores.get(&g.id).copied().unwrap_or_default();
                g.uso = p.uso.numero(buf).map_or_else(|| g.motores.iter().copied().fold(0.0, f32::max), |v| (v as f32 / 100.0).min(1.0));
                g.dedicada = p.dedicada.numero(buf).unwrap_or(0);
                g.compartilhada = p.compartilhada.numero(buf).unwrap_or(0);
                g.temp = p.temp.numero(buf).map(|v| (v / 1000) as u32);
            }
            t.gpus.push(g);
        }
        if let Some(Nvidia(base, energia, placa)) = &self.nvidia {
            let mut g = base.clone();
            if energia.ler(buf).trim() != "suspended" {
                g.uso = placa.util().unwrap_or(0.0);
                g.dedicada = placa.vram().map_or(0, |v| v.0);
                g.temp = placa.temp();
            }
            t.gpus.push(g);
        }
        if let Some(g) = super::gpu_principal(&t.gpus) {
            // sem o contador da placa, só dá para somar os processos
            let sabe = self.nvidia.as_ref().is_some_and(|n| n.0.id == g.id) || self.placas.iter().any(|p| p.base.id == g.id && p.uso.0.is_some()) || !self.abertos.is_empty();
            (t.gpu, t.gpu_temp) = (sabe.then_some(g.uso), g.temp);
            t.vram = Some((g.dedicada, g.dedicada_total));
        }
        por_pid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_fdinfo_e_calcula_uso() {
        let t = "pos:\t0\ndrm-driver:\tamdgpu\ndrm-client-id:\t58\ndrm-pdev:\t0000:06:00.0\ndrm-engine-gfx:\t1000000000 ns\ndrm-engine-compute:\t0 ns\ndrm-engine-dec:\t500 ns\n";
        let (placa, id, a) = interpretar(t).unwrap();
        assert_eq!((placa, id, a.ns), (0x0000_0600_0, 58, [1_000_000_000, 0, 500, 0]));
        let b = Cliente { ns: [1_500_000_000, 0, 500, 0], ..a };
        assert_eq!(b.uso(&a, 1.0), [0.5, 0.0, 0.0, 0.0]);
        let x = |c, t| Cliente { ciclos: [c, 0, 0, 0], ciclos_total: [t, 0, 0, 0], ..Default::default() };
        assert_eq!(x(150, 1200).uso(&x(100, 1000), 1.0)[0], 0.25);
        assert!(interpretar("pos: 0\nflags: 02\n").is_none());
    }
}
