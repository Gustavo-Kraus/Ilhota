//! Discos, redes, bateria e frequência pelo /sys, e a ficha do computador (lida uma vez).

use super::{gpu::hwmon, texto, Bateria, Disco, Ficha, Fixo, Rede, Totais};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// De quanto em quanto se procura o que foi ligado ou tirado, os endereços, as pastas
/// montadas, a bateria e a temperatura dos discos (ler acorda o aparelho).
const DE_VEZ_EM_QUANDO: Duration = Duration::from_secs(5);

struct UmDisco {
    sis: String,
    base: Disco,
    stat: Fixo,
    temp: Fixo,
    antes: Option<[u64; 11]>,
}

struct UmaRede {
    sis: String,
    base: Rede,
    /// Placa de verdade: entra na soma (o tráfego da VPN já passa por ela).
    fisica: bool,
    rx: Fixo,
    tx: Fixo,
    antes: Option<(u64, u64)>,
}

pub struct Amostrador {
    discos: Vec<UmDisco>,
    redes: Vec<UmaRede>,
    bateria: Option<Bateria>,
    freq: Vec<Fixo>,
    olhou: Option<Instant>,
}

fn nome_do(e: std::fs::DirEntry) -> String {
    e.file_name().to_string_lossy().into_owned()
}

fn pasta(p: &str) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(p).into_iter().flatten().flatten().map(nome_do).collect();
    v.sort();
    v
}

/// Valor de uma propriedade no banco do udev.
fn udev(arquivo: &str, chave: &str) -> Option<String> {
    texto(format!("/run/udev/data/{arquivo}"))?.lines().find_map(|l| Some(l.strip_prefix("E:")?.strip_prefix(chave)?.strip_prefix('=')?.to_string()))
}

/// "Picasso [Radeon Vega Mobile]" → "Radeon Vega Mobile": o nome de venda vem entre colchetes.
fn nome_curto(s: &str) -> String {
    // "Wi-Fi 5 [Thunder Peak] (Dual Band Wireless-AC 9260)": o dos parênteses é o da caixa
    if let Some((_, r)) = s.split_once("] (") {
        return r.trim_end_matches(')').to_string();
    }
    s.split_once('[').and_then(|(_, r)| r.split_once(']')).map_or(s, |(n, _)| n).to_string()
}

/// "Advanced Micro Devices, Inc. [AMD/ATI]" → "AMD".
fn marca(s: &str) -> String {
    let s = nome_curto(s);
    let s = s.split('/').next().unwrap_or(&s);
    s.split([',', ' ']).next().unwrap_or(s).to_string()
}

pub fn nome_pci(d: &Path) -> Option<String> {
    let real = std::fs::canonicalize(d).ok()?;
    let arq = format!("+pci:{}", real.file_name()?.to_str()?);
    let nome = nome_curto(&udev(&arq, "ID_MODEL_FROM_DATABASE")?);
    // "Radeon Vega Series / Radeon Vega Mobile Series": o último é o mais específico
    let nome = nome.rsplit(" / ").next().unwrap_or(&nome).to_string();
    Some(match udev(&arq, "ID_VENDOR_FROM_DATABASE").map(|v| marca(&v)) {
        Some(m) if !nome.starts_with(&m) => format!("{m} {nome}"),
        _ => nome,
    })
}

/// Discos e partições empilhados sobre `sis` (partições, LUKS, LVM): "nvme0n1p2", "dm-0"...
fn em_cima(sis: &str) -> HashSet<String> {
    let mut v: HashSet<String> = HashSet::new();
    let mut fila = vec![sis.to_string()];
    while let Some(n) = fila.pop() {
        fila.extend(pasta(&format!("/sys/class/block/{n}/holders")));
        fila.extend(pasta(&format!("/sys/class/block/{n}")).into_iter().filter(|p| p.starts_with(n.as_str())));
        if !v.insert(n) {
            fila.clear();
        }
    }
    v
}

/// Aparelho ("dm-0") → pastas em que está montado, a mais curta primeiro.
fn montagens() -> HashMap<String, Vec<String>> {
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    for l in std::fs::read_to_string("/proc/self/mounts").unwrap_or_default().lines() {
        let mut c = l.split(' ');
        let (Some(origem), Some(onde)) = (c.next().filter(|o| o.starts_with("/dev/")), c.next()) else { continue };
        let Some(nome) = std::fs::canonicalize(origem).ok().and_then(|p| Some(p.file_name()?.to_str()?.to_string())) else { continue };
        let v = m.entry(nome).or_default();
        let onde = onde.replace("\\040", " ");
        if !v.contains(&onde) {
            v.push(onde);
        }
    }
    m
}

fn tipo_disco(sis: &str, d: &Path) -> &'static str {
    let gira = texto(d.join("queue/rotational")).is_some_and(|v| v == "1");
    let usb = std::fs::canonicalize(d).is_ok_and(|p| p.to_string_lossy().contains("/usb"));
    if sis.starts_with("nvme") {
        "SSD (NVMe)"
    } else if sis.starts_with("mmcblk") {
        if texto(d.join("device/type")).is_some_and(|t| t == "SD") { "Cartão SD" } else { "eMMC" }
    } else if usb {
        if gira { "HD (USB)" } else { "USB" }
    } else if sis.starts_with("vd") {
        "Virtual"
    } else if gira {
        "HD (SATA)"
    } else {
        "SSD (SATA)"
    }
}

/// Endereços de cada interface: (IPv4, IPv6).
fn enderecos() -> HashMap<String, (Vec<String>, Vec<String>)> {
    let mut m: HashMap<String, (Vec<String>, Vec<String>)> = HashMap::new();
    let mut p: *mut libc::ifaddrs = std::ptr::null_mut();
    unsafe {
        if libc::getifaddrs(&mut p) != 0 {
            return m;
        }
        let mut a = p;
        while let Some(i) = a.as_ref() {
            a = i.ifa_next;
            if i.ifa_addr.is_null() {
                continue;
            }
            let nome = std::ffi::CStr::from_ptr(i.ifa_name).to_string_lossy().into_owned();
            match (*i.ifa_addr).sa_family as i32 {
                libc::AF_INET => {
                    let s = &*(i.ifa_addr as *const libc::sockaddr_in);
                    m.entry(nome).or_default().0.push(std::net::Ipv4Addr::from(u32::from_be(s.sin_addr.s_addr)).to_string());
                }
                libc::AF_INET6 => {
                    let s = &*(i.ifa_addr as *const libc::sockaddr_in6);
                    m.entry(nome).or_default().1.push(std::net::Ipv6Addr::from(s.sin6_addr.s6_addr).to_string());
                }
                _ => {}
            }
        }
        libc::freeifaddrs(p);
    }
    m
}

fn ler_bateria() -> Option<Bateria> {
    let base = Path::new("/sys/class/power_supply");
    let fontes: Vec<PathBuf> = pasta("/sys/class/power_supply").iter().map(|n| base.join(n)).collect();
    let tipo = |p: &Path, t: &str| texto(p.join("type")).is_some_and(|v| v == t);
    // a do mouse ou do fone é "Device"
    let b = fontes.iter().find(|p| tipo(p, "Battery") && texto(p.join("scope")).is_none_or(|s| s != "Device"))?;
    let n = |a: &str| texto(b.join(a)).and_then(|v| v.parse::<f64>().ok());
    // umas informam energia (µWh), outras carga (µAh)
    let volts = n("voltage_min_design").or_else(|| n("voltage_now")).unwrap_or(0.0) / 1e6;
    let mwh = |que: &str| n(&format!("energy_{que}")).or_else(|| Some(n(&format!("charge_{que}"))? * volts)).map(|v| v / 1000.0);
    let mw = n("power_now").or_else(|| Some(n("current_now")? * n("voltage_now")? / 1e6)).map(|v| v.abs() / 1000.0);
    let estado = texto(b.join("status")).unwrap_or_default();
    let na_tomada = fontes.iter().any(|p| tipo(p, "Mains") && texto(p.join("online")).is_some_and(|v| v == "1")) || estado != "Discharging";
    let restante_s = mwh("now").zip(mw).filter(|(_, mw)| estado == "Discharging" && *mw > 100.0).map(|(e, mw)| (e / mw * 3600.0) as u32);
    Some(Bateria {
        carga: (n("capacity").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0) as f32,
        na_tomada,
        restante_s,
        cheia_mwh: mwh("full").map(|v| v as u32),
        projeto_mwh: mwh("full_design").map(|v| v as u32),
        taxa_mw: mw.map(|v| if estado == "Discharging" { -(v as i32) } else { v as i32 }),
    })
}

impl Amostrador {
    pub fn novo() -> Amostrador {
        // shortcut: média dos 16 primeiros processadores; em máquinas maiores, ler todos custaria mais que o resto
        let freq = (0..16).map(|i| Fixo::novo(format!("/sys/devices/system/cpu/cpu{i}/cpufreq/scaling_cur_freq"))).filter(|f| f.0.is_some()).collect();
        Amostrador { discos: Vec::new(), redes: Vec::new(), bateria: None, freq, olhou: None }
    }

    fn procurar_discos(&mut self, buf: &mut Vec<u8>) {
        let mut antigos = std::mem::take(&mut self.discos);
        let montadas = montagens();
        let mut lista = pasta("/sys/block");
        // cartão e pendrive depois dos discos de dentro
        lista.sort_by_key(|s| s.starts_with("mmcblk"));
        for sis in lista {
            if ["loop", "ram", "zram", "dm-", "md", "sr", "fd"].iter().any(|p| sis.starts_with(p)) {
                continue;
            }
            let d = PathBuf::from("/sys/block").join(&sis);
            let capacidade = texto(d.join("size")).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 512;
            // leitor de cartão vazio
            if capacidade == 0 {
                continue;
            }
            let mut u = match antigos.iter().position(|a| a.sis == sis) {
                Some(i) => antigos.swap_remove(i),
                None => {
                    let modelo = texto(d.join("device/model")).or_else(|| texto(d.join("device/name")).filter(|n| n.chars().any(|c| c != '0'))).unwrap_or_else(|| tipo_disco(&sis, &d).into());
                    let temp = hwmon(&d.join("device")).map(|h| h.join("temp1_input")).unwrap_or_default();
                    UmDisco { base: Disco { modelo, tipo: tipo_disco(&sis, &d).into(), ..Default::default() }, stat: Fixo::novo(d.join("stat")), temp: Fixo::novo(temp), antes: None, sis: sis.clone() }
                }
            };
            let mut onde: Vec<&String> = em_cima(&sis).iter().filter_map(|n| montadas.get(n)).flatten().collect();
            onde.sort_by_key(|o| (o.len(), o.as_str()));
            u.base.letras = onde.into_iter().take(3).cloned().collect::<Vec<_>>().join(" ");
            u.base.num = self.discos.len() as u32;
            u.base.capacidade = capacidade;
            u.base.temp = u.temp.numero(buf).map(|v| (v / 1000) as u32);
            self.discos.push(u);
        }
    }

    fn procurar_redes(&mut self) {
        let mut antigas = std::mem::take(&mut self.redes);
        let mut ips = enderecos();
        for sis in pasta("/sys/class/net") {
            let d = PathBuf::from("/sys/class/net").join(&sis);
            let fisica = d.join("device").exists();
            let vpn = !fisica && (d.join("tun_flags").exists() || texto(d.join("uevent")).is_some_and(|u| u.contains("DEVTYPE=wireguard")));
            if !(fisica || vpn) || !texto(d.join("carrier")).is_some_and(|c| c == "1") {
                continue;
            }
            let mut u = match antigas.iter().position(|a| a.sis == sis) {
                Some(i) => antigas.swap_remove(i),
                None => {
                    let id = texto(d.join("ifindex")).and_then(|v| v.parse().ok()).unwrap_or(0);
                    let tipo = if vpn { "VPN" } else if d.join("wireless").exists() { "Wi-Fi" } else { "Ethernet" };
                    let ud = |c: &str| udev(&format!("n{id}"), c);
                    let adaptador = match (ud("ID_VENDOR_FROM_DATABASE"), ud("ID_MODEL_FROM_DATABASE")) {
                        (Some(v), Some(m)) => format!("{} {}", marca(&v), nome_curto(&m)),
                        _ => sis.clone(),
                    };
                    UmaRede {
                        base: Rede { id, nome: tipo.into(), adaptador, tipo: format!("{tipo} ({sis})"), mac: texto(d.join("address")).unwrap_or_default().to_uppercase(), ..Default::default() },
                        fisica,
                        rx: Fixo::novo(d.join("statistics/rx_bytes")),
                        tx: Fixo::novo(d.join("statistics/tx_bytes")),
                        antes: None,
                        sis: sis.clone(),
                    }
                }
            };
            // Mbps; o Wi-Fi não informa por aqui
            u.base.velocidade = texto(d.join("speed")).and_then(|v| v.parse::<i64>().ok()).filter(|v| *v > 0).unwrap_or(0) as u64 * 1_000_000;
            (u.base.ipv4, u.base.ipv6) = ips.remove(&sis).unwrap_or_default();
            self.redes.push(u);
        }
        self.redes.sort_by_key(|r| !r.fisica);
    }

    pub fn amostra(&mut self, t: &mut Totais, dt: f64, buf: &mut Vec<u8>) {
        if self.olhou.is_none_or(|q| q.elapsed() >= DE_VEZ_EM_QUANDO) {
            self.olhou = Some(Instant::now());
            self.procurar_discos(buf);
            self.procurar_redes();
            self.bateria = ler_bateria();
        }
        t.bateria = self.bateria.clone();
        let taxa = |a: u64, b: u64| if dt > 0.0 { a.saturating_sub(b) as f64 / dt } else { 0.0 };
        for u in &mut self.discos {
            let mut v = [0u64; 11];
            for (o, n) in v.iter_mut().zip(u.stat.ler(buf).split_ascii_whitespace()) {
                *o = n.parse().unwrap_or(0);
            }
            let mut d = u.base.clone();
            if let Some(a) = u.antes.filter(|_| dt > 0.0) {
                let ms = dt * 1000.0;
                d.ler = taxa(v[2], a[2]) * 512.0;
                d.gravar = taxa(v[6], a[6]) * 512.0;
                d.ativo = (v[9].saturating_sub(a[9]) as f64 / ms).min(1.0) as f32;
                d.fila = (v[10].saturating_sub(a[10]) as f64 / ms) as f32;
                let feitas = (v[0] + v[4]).saturating_sub(a[0] + a[4]);
                d.resposta_ms = if feitas > 0 { (v[3] + v[7]).saturating_sub(a[3] + a[7]) as f32 / feitas as f32 } else { 0.0 };
            }
            u.antes = Some(v);
            t.disco_ler += d.ler;
            t.disco_gravar += d.gravar;
            t.disco_ativo = t.disco_ativo.max(d.ativo);
            t.discos.push(d);
        }
        for u in &mut self.redes {
            let agora = (u.rx.numero(buf).unwrap_or(0), u.tx.numero(buf).unwrap_or(0));
            let mut r = u.base.clone();
            if let Some(a) = u.antes {
                (r.baixar, r.enviar) = (taxa(agora.0, a.0), taxa(agora.1, a.1));
            }
            u.antes = Some(agora);
            if u.fisica {
                t.net_baixar += r.baixar;
                t.net_enviar += r.enviar;
            }
            t.redes.push(r);
        }
        let khz: Vec<u64> = self.freq.iter().filter_map(|f| f.numero(buf)).collect();
        if !khz.is_empty() {
            t.cpu_ghz = khz.iter().sum::<u64>() as f64 / khz.len() as f64 / 1e6;
        }
    }
}

/// "32K", "4096K" → bytes.
fn tamanho(s: &str) -> u64 {
    let n = s.trim_end_matches(['K', 'M']).parse::<u64>().unwrap_or(0);
    n * if s.ends_with('M') { 1 << 20 } else { 1 << 10 }
}

/// Quantos núcleos há numa lista como "0-7,16".
fn na_lista(s: &str) -> Vec<u32> {
    s.split(',').filter_map(|f| {
        let (a, b) = f.split_once('-').unwrap_or((f, f));
        Some(a.trim().parse::<u32>().ok()?..=b.trim().parse::<u32>().ok()?)
    }).flatten().collect()
}

/// (ficha do computador, nome do processador).
pub fn ficha() -> (Ficha, String) {
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let campo = |n: &str| info.lines().find(|l| l.starts_with(n)).and_then(|l| l.split_once(':')).map(|v| v.1.trim().to_string());
    let bruto = campo("model name").or_else(|| campo("Hardware")).unwrap_or_else(|| "Processador".into());
    let mut f = Ficha::default();
    let base = Path::new("/sys/devices/system/cpu");
    let khz = |a: &str| texto(base.join("cpu0").join(a)).and_then(|v| v.parse::<f64>().ok()).map(|v| v / 1e6);
    let acpi = texto(base.join("cpu0/cpufreq/scaling_driver")).is_some_and(|d| d == "acpi-cpufreq");
    f.cpu_base_ghz = khz("cpufreq/base_frequency")
        .or_else(|| khz("acpi_cppc/nominal_freq").map(|v| v * 1000.0).filter(|v| *v > 0.0))
        .or_else(|| bruto.split_once('@').and_then(|(_, v)| v.trim().trim_end_matches("GHz").trim().parse().ok()))
        // neste driver a lista não conta o turbo, e a primeira é a maior
        .or_else(|| texto(base.join("cpu0/cpufreq/scaling_available_frequencies")).filter(|_| acpi).and_then(|l| l.split(' ').next()?.parse::<f64>().ok()).map(|v| v / 1e6))
        .unwrap_or(0.0);
    let (mut nucleos, mut soquetes, mut caches) = (HashSet::new(), HashSet::new(), HashSet::new());
    let mut nucleo_de = HashMap::new();
    for n in pasta("/sys/devices/system/cpu").into_iter().filter_map(|n| n.strip_prefix("cpu")?.parse::<u32>().ok()) {
        let d = base.join(format!("cpu{n}"));
        let Some(soq) = texto(d.join("topology/physical_package_id")) else { continue };
        let nuc = (soq.clone(), texto(d.join("topology/core_id")).unwrap_or_default());
        soquetes.insert(soq);
        nucleos.insert(nuc.clone());
        nucleo_de.insert(n, nuc);
        for i in 0..5 {
            let c = |a: &str| texto(d.join(format!("cache/index{i}/{a}"))).unwrap_or_default();
            let chave = (c("level"), c("type"), c("shared_cpu_list"));
            if chave.0.is_empty() || !caches.insert(chave.clone()) {
                continue;
            }
            let t = tamanho(&c("size"));
            match chave.0.as_str() {
                "1" => f.l1 += t,
                "2" => f.l2 += t,
                "3" => f.l3 += t,
                _ => {}
            }
        }
    }
    (f.nucleos, f.soquetes) = (nucleos.len() as u32, soquetes.len() as u32);
    let do_tipo = |t: &str| texto(format!("/sys/devices/{t}/cpus")).map(|l| na_lista(&l).iter().filter_map(|c| nucleo_de.get(c)).collect::<HashSet<_>>().len() as u32);
    f.hibrido = do_tipo("cpu_core").zip(do_tipo("cpu_atom"));
    f.virtualizacao = campo("flags").is_some_and(|l| l.split(' ').any(|x| x == "vmx" || x == "svm"));

    // os pentes de memória, que o udev já leu do SMBIOS
    let dmi = |c: &str| udev("+dmi:id", c);
    if let Some(total) = dmi("MEMORY_ARRAY_NUM_DEVICES").and_then(|v| v.parse::<u32>().ok()) {
        let dev = |i: u32, c: &str| dmi(&format!("MEMORY_DEVICE_{i}_{c}"));
        let usados: Vec<(u32, u64)> = (0..total).filter_map(|i| Some((i, dev(i, "SIZE")?.parse::<u64>().ok().filter(|t| *t > 0)?))).collect();
        f.slots = Some((usados.len() as u32, total));
        if let Some((i, _)) = usados.first() {
            f.mem_mhz = dev(*i, "CONFIGURED_SPEED_MTS").or_else(|| dev(*i, "SPEED_MTS")).and_then(|v| v.parse().ok());
            f.formato = dev(*i, "FORM_FACTOR").and_then(|v| match v.as_str() {
                "SODIMM" => Some("SODIMM"),
                "DIMM" => Some("DIMM"),
                "Row Of Chips" => Some("Soldada"),
                _ => None,
            });
        }
        let mem = texto("/proc/meminfo").and_then(|m| m.lines().next()?.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or(0) * 1024;
        f.reservada = usados.iter().map(|u| u.1).sum::<u64>().checked_sub(mem).filter(|_| mem > 0);
    }
    let so = texto("/etc/os-release").and_then(|t| t.lines().find_map(|l| Some(l.strip_prefix("PRETTY_NAME=")?.trim_matches('"').to_string()))).unwrap_or_else(|| "Linux".into());
    f.sistema = format!("{so} · Linux {}", texto("/proc/sys/kernel/osrelease").unwrap_or_default());
    f.computador = texto("/proc/sys/kernel/hostname").unwrap_or_default();
    let nome = bruto.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    (f, nome.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nomes_e_tamanhos() {
        assert_eq!(nome_curto("Picasso [Radeon Vega Mobile]"), "Radeon Vega Mobile");
        assert_eq!(nome_curto("Wi-Fi 5 [Thunder Peak] (Wireless-AC 9260)"), "Wireless-AC 9260");
        assert_eq!(marca("Advanced Micro Devices, Inc. [AMD/ATI]"), "AMD");
        assert_eq!((marca("Intel Corporation"), marca("Realtek Semiconductor Co., Ltd.")), ("Intel".into(), "Realtek".into()));
        assert_eq!((tamanho("32K"), tamanho("8M")), (32768, 8 << 20));
        assert_eq!(na_lista("0-3,8"), [0, 1, 2, 3, 8]);
    }
}
