//! Dados por aparelho (discos, placas de rede e de vídeo, bateria) e a ficha
//! fixa do computador. Tudo com o que um usuário comum pode ler: PDH, DXGI,
//! IOCTLs de consulta, tabela SMBIOS e IpHelper. O que não vier fica `None`.

use std::collections::HashMap;
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::SystemInformation::*;

#[derive(Clone, Debug, Default)]
pub struct Disco {
    pub num: u32,
    /// "C:" ou "D: E:".
    pub letras: String,
    pub modelo: String,
    /// "SSD (NVMe)", "HD (SATA)"...
    pub tipo: String,
    pub capacidade: u64,
    /// 0..1 do tempo ocupado.
    pub ativo: f32,
    pub ler: f64,
    pub gravar: f64,
    pub resposta_ms: f32,
    pub fila: f32,
    pub temp: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Rede {
    pub id: u64,
    /// "Ethernet", "Wi-Fi".
    pub nome: String,
    pub adaptador: String,
    pub tipo: String,
    pub baixar: f64,
    pub enviar: f64,
    /// bits por segundo.
    pub velocidade: u64,
    pub mac: String,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
}

/// Motores mostrados na página, na ordem de `Gpu::motores`.
pub const MOTORES: [(&str, &str); 4] = [("3D", "3D"), ("Copy", "Cópia"), ("VideoDecode", "Decodificação de vídeo"), ("VideoEncode", "Codificação de vídeo")];

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    /// LUID do adaptador.
    pub id: u64,
    pub nome: String,
    pub uso: f32,
    pub motores: [f32; 4],
    pub dedicada: u64,
    pub dedicada_total: u64,
    pub compartilhada: u64,
    pub compartilhada_total: u64,
    pub temp: Option<u32>,
    pub driver: String,
}

#[derive(Clone, Debug, Default)]
pub struct Bateria {
    /// 0..1.
    pub carga: f32,
    pub na_tomada: bool,
    pub restante_s: Option<u32>,
    pub cheia_mwh: Option<u32>,
    pub projeto_mwh: Option<u32>,
    /// Positivo carregando, negativo descarregando.
    pub taxa_mw: Option<i32>,
}

/// Composição da memória física (bytes).
#[derive(Clone, Debug, Default)]
pub struct Composicao {
    pub modificada: u64,
    pub reserva: u64,
    pub livre: u64,
    /// Memória física do processo "Memory Compression".
    pub comprimida: u64,
}

/// O que não muda com o computador ligado.
#[derive(Clone, Debug, Default)]
pub struct Ficha {
    pub cpu_base_ghz: f64,
    pub soquetes: u32,
    pub nucleos: u32,
    /// (P, E) em processadores híbridos.
    pub hibrido: Option<(u32, u32)>,
    pub l1: u64,
    pub l2: u64,
    pub l3: u64,
    pub virtualizacao: bool,
    pub mem_mhz: Option<u32>,
    /// (usados, total).
    pub slots: Option<(u32, u32)>,
    pub formato: Option<&'static str>,
    /// Memória instalada que o Windows não usa (reservada pelo hardware).
    pub reservada: Option<u64>,
    pub sistema: String,
    pub computador: String,
}

// ---------- PDH com várias instâncias ----------

/// Uma consulta com vários contadores, lida de uma vez.
pub struct Pdh {
    consulta: isize,
    contadores: Vec<isize>,
}

impl Pdh {
    pub fn novo(nomes: &[PCWSTR]) -> Pdh {
        let mut consulta = 0isize;
        let mut contadores = Vec::new();
        unsafe {
            if PdhOpenQueryW(None, 0, &mut consulta) == 0 {
                for n in nomes {
                    let mut c = 0isize;
                    // contador que não existe fica 0 e devolve vazio
                    if PdhAddEnglishCounterW(consulta, *n, 0, &mut c) != 0 {
                        c = 0;
                    }
                    contadores.push(c);
                }
                let _ = PdhCollectQueryData(consulta);
            }
        }
        Pdh { consulta, contadores }
    }

    pub fn coletar(&self) {
        unsafe {
            let _ = PdhCollectQueryData(self.consulta);
        }
    }

    /// (instância, valor) do contador `i`.
    pub fn ler(&self, i: usize) -> Vec<(String, f64)> {
        let Some(&c) = self.contadores.get(i).filter(|c| **c != 0) else { return Vec::new() };
        // PDH_FMT_NOCAP100: o desempenho do processador passa de 100%
        let formato = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);
        unsafe {
            let (mut tam, mut n) = (0u32, 0u32);
            PdhGetFormattedCounterArrayW(c, formato, &mut tam, &mut n, None);
            if tam == 0 {
                return Vec::new();
            }
            // u64: o buffer precisa do alinhamento dos itens
            let mut buf = vec![0u64; tam as usize / 8 + 1];
            let itens = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(c, formato, &mut tam, &mut n, Some(itens)) != 0 {
                return Vec::new();
            }
            std::slice::from_raw_parts(itens, n as usize)
                .iter()
                .filter(|i| i.FmtValue.CStatus <= 1)
                .map(|i| (i.szName.to_string().unwrap_or_default(), i.FmtValue.Anonymous.doubleValue))
                .collect()
        }
    }

    /// Contador de uma instância só.
    pub fn um(&self, i: usize) -> Option<f64> {
        self.ler(i).first().map(|v| v.1)
    }
}

impl Drop for Pdh {
    fn drop(&mut self) {
        unsafe {
            let _ = PdhCloseQuery(self.consulta);
        }
    }
}

// ---------- GPU (contadores "GPU Engine", os do Gerenciador de Tarefas) ----------

/// (luid, motor físico, tipo) de uma instância
/// "pid_12_luid_0x00000000_0x0000C0DE_phys_0_eng_3_engtype_3D".
fn motor(nome: &str) -> Option<(u32, u64, &str, &str)> {
    let resto = nome.strip_prefix("pid_")?;
    let (pid, resto) = resto.split_once("_luid_")?;
    let (eng, tipo) = resto.split_once("_engtype_")?;
    Some((pid.parse().ok()?, luid(eng)?, eng, tipo))
}

/// "0x00000000_0x0000C0DE..." → LUID.
fn luid(s: &str) -> Option<u64> {
    let mut p = s.split('_').map(|x| u64::from_str_radix(x.trim_start_matches("0x"), 16));
    Some((p.next()?.ok()? << 32) | p.next()?.ok()?)
}

/// Uso por processo e, por adaptador, o uso de cada tipo de motor (0..1).
type UsoGpu = (HashMap<u32, f32>, HashMap<u64, [f32; 4]>);

fn somar_gpu(itens: &[(String, f64)]) -> UsoGpu {
    let mut por_pid: HashMap<(u32, &str), f64> = HashMap::new();
    let mut por_motor: HashMap<(u64, &str, &str), f64> = HashMap::new();
    for (nome, v) in itens {
        let Some((pid, adaptador, eng, tipo)) = motor(nome) else { continue };
        *por_pid.entry((pid, tipo)).or_default() += v;
        *por_motor.entry((adaptador, eng, tipo)).or_default() += v;
    }
    // como no Gerenciador de Tarefas: o motor mais ocupado vale pelo todo
    let mut pids: HashMap<u32, f32> = HashMap::new();
    for ((pid, _), v) in por_pid {
        let e = pids.entry(pid).or_default();
        *e = e.max((v / 100.0).min(1.0) as f32);
    }
    let mut placas: HashMap<u64, [f32; 4]> = HashMap::new();
    for ((adaptador, _, tipo), v) in por_motor {
        let m = placas.entry(adaptador).or_default();
        if let Some(i) = MOTORES.iter().position(|(t, _)| *t == tipo) {
            m[i] = m[i].max((v / 100.0).min(1.0) as f32);
        }
    }
    (pids, placas)
}

/// Adaptadores de vídeo de verdade (sem o de software).
fn placas() -> Vec<Gpu> {
    use windows::Win32::Graphics::Dxgi::*;
    let mut out = Vec::new();
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let Ok(d) = a.GetDesc1() else { continue };
            // 2 = DXGI_ADAPTER_FLAG_SOFTWARE
            if d.Flags & 2 != 0 {
                continue;
            }
            let driver = a
                .CheckInterfaceSupport(&IDXGIDevice::IID)
                .map(|v| format!("{}.{}.{}.{}", v >> 48 & 0xffff, v >> 32 & 0xffff, v >> 16 & 0xffff, v & 0xffff))
                .unwrap_or_default();
            out.push(Gpu {
                id: ((d.AdapterLuid.HighPart as u32 as u64) << 32) | d.AdapterLuid.LowPart as u64,
                nome: texto(&d.Description),
                dedicada_total: d.DedicatedVideoMemory as u64,
                compartilhada_total: d.SharedSystemMemory as u64,
                driver,
                ..Default::default()
            });
        }
    }
    out
}

/// A de mais memória própria; no empate, a que mais a usa.
pub fn principal(g: &[Gpu]) -> Option<&Gpu> {
    g.iter().max_by_key(|x| (x.dedicada_total, x.dedicada))
}

/// O DXGI pode listar a mesma placa duas vezes (driver de tela virtual): sai a
/// cópia sem uso nem memória, desde que a gêmea tenha.
fn sem_fantasmas(g: &mut Vec<Gpu>) {
    let parada = |x: &Gpu| x.dedicada == 0 && x.compartilhada == 0 && x.uso == 0.0;
    let vivas: Vec<(String, u64)> = g.iter().filter(|x| !parada(x)).map(|x| (x.nome.clone(), x.dedicada_total)).collect();
    g.retain(|x| !parada(x) || !vivas.iter().any(|v| v.0 == x.nome && v.1 == x.dedicada_total));
}

fn texto(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())]).trim().to_string()
}

// ---------- discos ----------

/// DeviceIoControl de consulta num disco físico, sem pedir leitura nem escrita.
fn consultar_disco(num: u32, codigo: u32, entrada: &[u32], saida: &mut [u8]) -> bool {
    use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows::Win32::System::IO::DeviceIoControl;
    unsafe {
        let nome = HSTRING::from(format!("\\\\.\\PhysicalDrive{num}"));
        let Ok(h) = CreateFileW(&nome, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else { return false };
        let mut n = 0u32;
        let ent = (!entrada.is_empty()).then_some(entrada.as_ptr() as *const _);
        let r = DeviceIoControl(h, codigo, ent, std::mem::size_of_val(entrada) as u32, Some(saida.as_mut_ptr() as *mut _), saida.len() as u32, Some(&mut n), None);
        let _ = CloseHandle(h);
        r.is_ok()
    }
}

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const IOCTL_DISK_GET_DRIVE_GEOMETRY_EX: u32 = 0x0007_00A0;

fn u32_em(b: &[u8], i: usize) -> u32 {
    b.get(i..i + 4).map_or(0, |s| u32::from_le_bytes(s.try_into().unwrap()))
}

fn disco_fixo(num: u32) -> Disco {
    let mut d = Disco { num, ..Default::default() };
    let mut b = [0u8; 1024];
    // STORAGE_PROPERTY_QUERY { PropertyId, QueryType, extra }
    if consultar_disco(num, IOCTL_STORAGE_QUERY_PROPERTY, &[0, 0, 0], &mut b) {
        let ascii = |ini: usize| -> String {
            if ini == 0 || ini >= b.len() {
                return String::new();
            }
            b[ini..].iter().take_while(|&&c| c != 0).map(|&c| c as char).collect::<String>().trim().to_string()
        };
        d.modelo = format!("{} {}", ascii(u32_em(&b, 12) as usize), ascii(u32_em(&b, 16) as usize)).trim().to_string();
        let barramento = match u32_em(&b, 28) {
            3 => "ATA",
            7 => "USB",
            8 => "RAID",
            10 => "SAS",
            11 => "SATA",
            12 => "SD",
            17 => "NVMe",
            14 | 15 => "Virtual",
            _ => "",
        };
        let mut s = [0u8; 16];
        // StorageDeviceSeekPenaltyProperty: com "custo de busca" é disco de prato
        let midia = if barramento == "NVMe" {
            "SSD"
        } else if consultar_disco(num, IOCTL_STORAGE_QUERY_PROPERTY, &[7, 0, 0], &mut s) {
            if s[8] != 0 {
                "HD"
            } else {
                "SSD"
            }
        } else {
            "Disco"
        };
        d.tipo = if barramento.is_empty() { midia.into() } else { format!("{midia} ({barramento})") };
    }
    let mut g = [0u8; 256];
    if consultar_disco(num, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], &mut g) {
        // DISK_GEOMETRY (24 bytes) e depois o tamanho
        d.capacidade = u64::from_le_bytes(g[24..32].try_into().unwrap());
    }
    d
}

/// StorageDeviceTemperatureProperty (nem todo driver informa).
fn disco_temp(num: u32) -> Option<u32> {
    let mut b = [0u8; 512];
    if !consultar_disco(num, IOCTL_STORAGE_QUERY_PROPERTY, &[52, 0, 0], &mut b) || u16::from_le_bytes([b[12], b[13]]) == 0 {
        return None;
    }
    let t = i16::from_le_bytes([b[26], b[27]]);
    (t > 0 && t < 120).then_some(t as u32)
}

// ---------- rede ----------

/// Placas ligadas: Ethernet e Wi-Fi, físicas ou virtuais (sem filtros nem loopback).
fn interfaces() -> Vec<(Rede, u64, u64)> {
    let mut out = Vec::new();
    unsafe {
        let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut t).is_err() || t.is_null() {
            return out;
        }
        for r in std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize) {
            let bits = r.InterfaceAndOperStatusFlags._bitfield;
            let nome = texto(&r.Alias);
            // bit 0 = placa física, bit 1 = filtro (cópia da mesma placa)
            let fisica = bits & 1 != 0;
            if r.OperStatus.0 != 1 || bits & 2 != 0 || !matches!(r.Type, 6 | 71) || !(fisica || nome.starts_with("vEthernet")) {
                continue;
            }
            let mac = r.PhysicalAddress[..(r.PhysicalAddressLength as usize).min(8)].iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join("-");
            let rede = Rede {
                id: r.InterfaceLuid.Value,
                nome,
                adaptador: texto(&r.Description),
                tipo: if r.Type == 71 { "Wi-Fi".into() } else { "Ethernet".into() },
                velocidade: r.ReceiveLinkSpeed,
                mac,
                ..Default::default()
            };
            out.push((rede, r.InOctets, r.OutOctets));
        }
        FreeMibTable(t as *const _);
    }
    out.sort_by(|a, b| a.0.nome.cmp(&b.0.nome));
    out
}

/// (LUID) → (IPv4, IPv6).
fn enderecos() -> HashMap<u64, (Vec<String>, Vec<String>)> {
    use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKADDR_IN6};
    let mut out: HashMap<u64, (Vec<String>, Vec<String>)> = HashMap::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut buf = vec![0u64; 4096];
    let mut tam = (buf.len() * 8) as u32;
    unsafe {
        let p = buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        if GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(p), &mut tam) != 0 {
            return out;
        }
        let mut a = p as *const IP_ADAPTER_ADDRESSES_LH;
        while !a.is_null() {
            let e = out.entry((*a).Luid.Value).or_default();
            let mut u = (*a).FirstUnicastAddress;
            while !u.is_null() {
                let s = (*u).Address.lpSockaddr;
                if !s.is_null() && (*s).sa_family == AF_INET {
                    let b = (*(s as *const SOCKADDR_IN)).sin_addr.S_un.S_addr.to_ne_bytes();
                    e.0.push(std::net::Ipv4Addr::from(b).to_string());
                } else if !s.is_null() && (*s).sa_family == AF_INET6 {
                    let b = (*(s as *const SOCKADDR_IN6)).sin6_addr.u.Byte;
                    e.1.push(std::net::Ipv6Addr::from(b).to_string());
                }
                u = (*u).Next;
            }
            a = (*a).Next;
        }
    }
    out
}

// ---------- bateria ----------

fn bateria() -> Option<Bateria> {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    // 128 = sem bateria; 255 = desconhecido
    if s.BatteryFlag & 128 != 0 || s.BatteryLifePercent > 100 {
        return None;
    }
    let mut b = Bateria {
        carga: s.BatteryLifePercent as f32 / 100.0,
        na_tomada: s.ACLineStatus == 1,
        restante_s: (s.BatteryLifeTime != u32::MAX).then_some(s.BatteryLifeTime),
        ..Default::default()
    };
    if let Ok(r) = windows::Devices::Power::Battery::AggregateBattery().and_then(|b| b.GetReport()) {
        let v = |x: windows::core::Result<windows::Foundation::IReference<i32>>| x.ok().and_then(|x| x.Value().ok());
        b.cheia_mwh = v(r.FullChargeCapacityInMilliwattHours()).map(|x| x as u32);
        b.projeto_mwh = v(r.DesignCapacityInMilliwattHours()).map(|x| x as u32);
        b.taxa_mw = v(r.ChargeRateInMilliwatts());
    }
    Some(b)
}

// ---------- ficha do computador ----------

/// Lê os registros de `GetLogicalProcessorInformationEx(RelationAll)`.
fn topologia(b: &[u8], f: &mut Ficha) {
    let mut i = 0;
    let mut classes: Vec<u8> = Vec::new();
    while i + 16 <= b.len() {
        let (tipo, tam) = (u32_em(b, i), u32_em(b, i + 4) as usize);
        if tam == 0 || i + tam > b.len() {
            break;
        }
        match tipo {
            // núcleo: classe de eficiência no byte 9
            0 => classes.push(b[i + 9]),
            // cache: nível no byte 8, tamanho no 12
            2 => {
                let n = u32_em(b, i + 12) as u64;
                match b[i + 8] {
                    1 => f.l1 += n,
                    2 => f.l2 += n,
                    3 => f.l3 += n,
                    _ => {}
                }
            }
            // pacote
            3 => f.soquetes += 1,
            _ => {}
        }
        i += tam;
    }
    f.nucleos = classes.len() as u32;
    let max = classes.iter().copied().max().unwrap_or(0);
    let p = classes.iter().filter(|c| **c == max).count() as u32;
    f.hibrido = (p < f.nucleos).then_some((p, f.nucleos - p));
}

/// Tipo 17 (módulo de memória) da tabela SMBIOS: velocidade, slots e formato.
fn memoria_smbios(t: &[u8], f: &mut Ficha) {
    let (mut usados, mut total) = (0u32, 0u32);
    let mut i = 0;
    while i + 4 <= t.len() {
        let (tipo, len) = (t[i], t[i + 1] as usize);
        if len < 4 || i + len > t.len() || tipo == 127 {
            break;
        }
        let s = &t[i..i + len];
        let palavra = |o: usize| s.get(o..o + 2).map_or(0, |v| u16::from_le_bytes([v[0], v[1]]));
        if tipo == 17 {
            total += 1;
            if palavra(0x0C) != 0 {
                usados += 1;
                f.formato = f.formato.or(match s.get(0x0E) {
                    Some(9) => Some("DIMM"),
                    Some(13) => Some("SODIMM"),
                    Some(11) => Some("Soldada"),
                    _ => None,
                });
                // a configurada (0x20), se houver; senão a nominal (0x15)
                let mhz = [palavra(0x20), palavra(0x15)].into_iter().find(|&v| v != 0 && v != 0xFFFF);
                f.mem_mhz = f.mem_mhz.or(mhz.map(u32::from));
            }
        }
        // depois da parte fixa vêm os textos, até dois zeros seguidos
        let mut j = i + len;
        while j + 1 < t.len() && (t[j] != 0 || t[j + 1] != 0) {
            j += 1;
        }
        i = j + 2;
    }
    f.slots = (total > 0).then_some((usados, total));
}

fn registro_u32(chave: PCWSTR, valor: PCWSTR) -> Option<u32> {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, chave, valor, RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as _), Some(&mut n)) };
    r.is_ok().then_some(v)
}

fn registro_texto(chave: PCWSTR, valor: PCWSTR) -> String {
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let mut buf = [0u16; 128];
    let mut n = 256u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, chave, valor, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut n)) };
    if r.is_err() {
        return String::new();
    }
    texto(&buf)
}

pub fn ficha(mem_visivel: u64) -> Ficha {
    let mut f = Ficha { cpu_base_ghz: registro_u32(w!("HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0"), w!("~MHz")).unwrap_or(0) as f64 / 1000.0, ..Default::default() };
    unsafe {
        let mut n = 0u32;
        let _ = GetLogicalProcessorInformationEx(RelationAll, None, &mut n);
        let mut buf = vec![0u64; n as usize / 8 + 1];
        if GetLogicalProcessorInformationEx(RelationAll, Some(buf.as_mut_ptr() as *mut _), &mut n).is_ok() {
            topologia(std::slice::from_raw_parts(buf.as_ptr() as *const u8, n as usize), &mut f);
        }
        // "RSMB": a tabela SMBIOS crua (8 bytes de cabeçalho)
        let rsmb = FIRMWARE_TABLE_PROVIDER(0x5253_4D42);
        let n = GetSystemFirmwareTable(rsmb, 0, None);
        let mut buf = vec![0u8; n as usize];
        if n > 8 && GetSystemFirmwareTable(rsmb, 0, Some(&mut buf)) == n {
            memoria_smbios(&buf[8..], &mut f);
        }
        let mut kb = 0u64;
        if GetPhysicallyInstalledSystemMemory(&mut kb).is_ok() {
            f.reservada = (kb * 1024).checked_sub(mem_visivel);
        }
    }
    // com o Hyper-V ligado, o recurso some: o hipervisor presente também prova
    f.virtualizacao = unsafe { windows::Win32::System::Threading::IsProcessorFeaturePresent(windows::Win32::System::Threading::PROCESSOR_FEATURE_ID(21)) }.as_bool()
        || hipervisor();
    let versao = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
    let build = registro_texto(versao, w!("CurrentBuildNumber"));
    let nome = if build.parse::<u32>().is_ok_and(|b| b >= 22000) { "Windows 11" } else { "Windows 10" };
    f.sistema = format!("{nome} {} (build {build})", registro_texto(versao, w!("DisplayVersion")));
    f.computador = std::env::var("COMPUTERNAME").unwrap_or_default();
    f
}

#[cfg(target_arch = "x86_64")]
fn hipervisor() -> bool {
    // CPUID 1, ECX bit 31
    #[allow(unused_unsafe)]
    let r = unsafe { std::arch::x86_64::__cpuid(1) };
    r.ecx >> 31 != 0
}

#[cfg(not(target_arch = "x86_64"))]
fn hipervisor() -> bool {
    false
}

// ---------- amostragem ----------

/// O que sai de uma amostra dos aparelhos.
#[derive(Default)]
pub struct Aparelhos {
    pub discos: Vec<Disco>,
    pub redes: Vec<Rede>,
    pub gpus: Vec<Gpu>,
    pub bateria: Option<Bateria>,
    pub composicao: Composicao,
    pub gpu_por_pid: HashMap<u32, f32>,
    /// Velocidade atual da CPU.
    pub cpu_ghz: f64,
}

pub struct Amostrador {
    discos: Pdh,
    gpu: Pdh,
    memoria: Pdh,
    cpu: Pdh,
    fixos: HashMap<u32, Disco>,
    placas: Vec<Gpu>,
    /// LUID → (recebidos, enviados) da amostra anterior.
    redes: HashMap<u64, (u64, u64)>,
    ips: HashMap<u64, (Vec<String>, Vec<String>)>,
    voltas: u32,
}

impl Amostrador {
    pub fn novo() -> Amostrador {
        Amostrador {
            discos: Pdh::novo(&[
                w!("\\PhysicalDisk(*)\\% Idle Time"),
                w!("\\PhysicalDisk(*)\\Disk Read Bytes/sec"),
                w!("\\PhysicalDisk(*)\\Disk Write Bytes/sec"),
                w!("\\PhysicalDisk(*)\\Avg. Disk sec/Transfer"),
                w!("\\PhysicalDisk(*)\\Current Disk Queue Length"),
            ]),
            gpu: Pdh::novo(&[w!("\\GPU Engine(*)\\Utilization Percentage"), w!("\\GPU Adapter Memory(*)\\Dedicated Usage"), w!("\\GPU Adapter Memory(*)\\Shared Usage")]),
            memoria: Pdh::novo(&[
                w!("\\Memory\\Modified Page List Bytes"),
                w!("\\Memory\\Standby Cache Normal Priority Bytes"),
                w!("\\Memory\\Standby Cache Reserve Bytes"),
                w!("\\Memory\\Standby Cache Core Bytes"),
                w!("\\Memory\\Free & Zero Page List Bytes"),
            ]),
            cpu: Pdh::novo(&[w!("\\Processor Information(_Total)\\% Processor Performance")]),
            fixos: HashMap::new(),
            placas: placas(),
            redes: HashMap::new(),
            ips: HashMap::new(),
            voltas: 0,
        }
    }

    /// `dt` = segundos desde a amostra anterior (0 na primeira).
    pub fn amostra(&mut self, dt: f64, base_ghz: f64, temp_gpu: Option<u32>) -> Aparelhos {
        let mut a = Aparelhos::default();
        // o que muda pouco (endereços, temperatura do disco) é lido de vez em quando
        let devagar = self.voltas % 10 == 0;
        self.voltas = self.voltas.wrapping_add(1);

        for p in [&self.discos, &self.gpu, &self.memoria, &self.cpu] {
            p.coletar();
        }
        let col: Vec<HashMap<String, f64>> = (1..5).map(|i| self.discos.ler(i).into_iter().collect()).collect();
        for (inst, ocioso) in self.discos.ler(0) {
            // "0 C:"; o "_Total" não entra
            let (num, letras) = inst.split_once(' ').unwrap_or((&inst, ""));
            let Ok(num) = num.parse::<u32>() else { continue };
            let fixo = self.fixos.entry(num).or_insert_with(|| disco_fixo(num));
            if devagar {
                fixo.temp = disco_temp(num);
            }
            // leitor USB sem cartão: não tem o que mostrar
            if fixo.capacidade == 0 && fixo.tipo.contains("USB") {
                continue;
            }
            let v = |i: usize| col[i].get(&inst).copied().unwrap_or(0.0);
            a.discos.push(Disco {
                letras: letras.to_string(),
                ativo: (1.0 - ocioso / 100.0).clamp(0.0, 1.0) as f32,
                ler: v(0),
                gravar: v(1),
                resposta_ms: (v(2) * 1000.0) as f32,
                fila: v(3) as f32,
                ..fixo.clone()
            });
        }
        a.discos.sort_by_key(|d| d.num);

        let ifs = interfaces();
        if devagar || ifs.iter().any(|i| !self.ips.contains_key(&i.0.id)) {
            self.ips = enderecos();
        }
        let mut agora = HashMap::new();
        for (mut r, rx, tx) in ifs {
            agora.insert(r.id, (rx, tx));
            let (rx0, tx0) = self.redes.get(&r.id).copied().unwrap_or((rx, tx));
            if dt > 0.0 {
                r.baixar = rx.saturating_sub(rx0) as f64 / dt;
                r.enviar = tx.saturating_sub(tx0) as f64 / dt;
            }
            (r.ipv4, r.ipv6) = self.ips.get(&r.id).cloned().unwrap_or_default();
            a.redes.push(r);
        }
        self.redes = agora;

        let (por_pid, motores) = somar_gpu(&self.gpu.ler(0));
        a.gpu_por_pid = por_pid;
        let memoria = |i: usize| -> HashMap<u64, u64> {
            self.gpu.ler(i).into_iter().filter_map(|(n, v)| Some((luid(n.strip_prefix("luid_")?)?, v as u64))).collect()
        };
        let (dedicada, compartilhada) = (memoria(1), memoria(2));
        a.gpus = self
            .placas
            .iter()
            .map(|g| {
                let m = motores.get(&g.id).copied().unwrap_or_default();
                Gpu {
                    motores: m,
                    uso: m.into_iter().fold(0.0, f32::max),
                    dedicada: dedicada.get(&g.id).copied().unwrap_or(0),
                    compartilhada: compartilhada.get(&g.id).copied().unwrap_or(0),
                    ..g.clone()
                }
            })
            .collect();
        sem_fantasmas(&mut a.gpus);
        // a temperatura lida é a da placa principal
        if let Some(id) = principal(&a.gpus).map(|g| g.id) {
            a.gpus.iter_mut().filter(|g| g.id == id).for_each(|g| g.temp = temp_gpu);
        }

        let m = |i: usize| self.memoria.um(i).unwrap_or(0.0) as u64;
        a.composicao = Composicao { modificada: m(0), reserva: m(1) + m(2) + m(3), livre: m(4), comprimida: 0 };
        a.cpu_ghz = self.cpu.um(0).map_or(base_ghz, |p| base_ghz * p / 100.0);
        a.bateria = bateria();
        a
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tira_a_placa_repetida_e_parada() {
        let g = |id, nome: &str, dedicada| Gpu { id, nome: nome.into(), dedicada, ..Default::default() };
        let mut v = vec![g(1, "A", 10), g(2, "A", 0), g(3, "B", 0)];
        sem_fantasmas(&mut v);
        assert_eq!(v.iter().map(|x| x.id).collect::<Vec<_>>(), [1, 3]);
    }

    #[test]
    fn soma_os_motores_da_gpu() {
        let n = |pid: u32, eng: u32, tipo: &str| format!("pid_{pid}_luid_0x00000000_0x0000C0DE_phys_0_eng_{eng}_engtype_{tipo}");
        let (pids, placas) = somar_gpu(&[(n(1, 0, "3D"), 30.0), (n(2, 0, "3D"), 20.0), (n(1, 1, "Copy"), 10.0), ("lixo".into(), 99.0)]);
        assert_eq!((pids[&1], pids[&2]), (0.3, 0.2));
        assert_eq!(placas[&0xC0DE], [0.5, 0.1, 0.0, 0.0]);
    }

    #[test]
    fn le_os_modulos_de_memoria() {
        // um módulo de 16 GB a 3200 MHz em DIMM e um slot vazio
        let modulo = |tam: u16, mhz: u16| {
            let mut s = vec![0u8; 0x22];
            (s[0], s[1], s[0x0E]) = (17, 0x22, 9);
            s[0x0C..0x0E].copy_from_slice(&tam.to_le_bytes());
            s[0x15..0x17].copy_from_slice(&mhz.to_le_bytes());
            s.extend([b'A', 0, 0]);
            s
        };
        let t = [modulo(16384, 3200), modulo(0, 0)].concat();
        let mut f = Ficha::default();
        memoria_smbios(&t, &mut f);
        assert_eq!((f.slots, f.mem_mhz, f.formato), (Some((1, 2)), Some(3200), Some("DIMM")));
        // tabela cortada não estoura
        memoria_smbios(&t[..20], &mut f);
    }

    /// Só leitura: compare com o Gerenciador de Tarefas.
    #[test]
    #[ignore]
    fn aparelhos_ao_vivo() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED) };
        println!("{:#?}", ficha(0));
        let mut m = Amostrador::novo();
        m.amostra(0.0, 3.0, None);
        std::thread::sleep(std::time::Duration::from_secs(1));
        let t = std::time::Instant::now();
        let a = m.amostra(1.0, 3.0, Some(50));
        println!("amostra em {:?}", t.elapsed());
        println!("{:#?}\n{:#?}\n{:#?}\n{:#?}\n{:#?}", a.discos, a.redes, a.gpus, a.bateria, a.composicao);
        let mut p: Vec<_> = a.gpu_por_pid.iter().filter(|p| *p.1 > 0.0).collect();
        p.sort_by(|a, b| b.1.total_cmp(a.1));
        println!("GPU por processo: {p:?}; CPU {:.2} GHz", a.cpu_ghz);
    }
}
