//! Velocidade da rede (soma das placas físicas), medida só com a ilha aberta.

use std::time::Instant;

#[derive(Default)]
pub struct Meter {
    last: Option<(u64, u64, Instant)>,
    /// Última leitura (bytes/s baixando, enviando), suavizada.
    pub rate: Option<(f64, f64)>,
}

impl Meter {
    /// Lê os contadores; a primeira chamada só guarda a base.
    pub fn sample(&mut self) {
        let Some((rx, tx)) = totals() else {
            self.rate = None;
            return;
        };
        let now = Instant::now();
        if let Some((lrx, ltx, at)) = self.last {
            let dt = now.duration_since(at).as_secs_f64();
            if dt > 0.2 {
                let d = rx.saturating_sub(lrx) as f64 / dt;
                let u = tx.saturating_sub(ltx) as f64 / dt;
                self.rate = Some(match self.rate {
                    Some((od, ou)) => (od * 0.3 + d * 0.7, ou * 0.3 + u * 0.7),
                    None => (d, u),
                });
            }
        }
        self.last = Some((rx, tx, now));
    }

    /// Ilha fechou: a próxima abertura recomeça do zero.
    pub fn reset(&mut self) {
        self.last = None;
        self.rate = None;
    }
}

#[cfg(windows)]
fn totals() -> Option<(u64, u64)> {
    use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
    unsafe {
        let mut table: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
        if GetIfTable2(&mut table).is_err() || table.is_null() {
            return None;
        }
        let n = (*table).NumEntries as usize;
        let rows = std::slice::from_raw_parts((*table).Table.as_ptr(), n);
        let (mut rx, mut tx) = (0u64, 0u64);
        for r in rows {
            // bits: 0 = placa física, 1 = filtro (cópia da mesma placa), 2 = conector
            let flags = r.InterfaceAndOperStatusFlags._bitfield;
            let hardware = flags & 1 != 0;
            let filter = flags & 2 != 0;
            if hardware && !filter && r.OperStatus.0 == 1 {
                rx += r.InOctets;
                tx += r.OutOctets;
            }
        }
        FreeMibTable(table as *const _);
        Some((rx, tx))
    }
}

#[cfg(not(windows))]
fn totals() -> Option<(u64, u64)> {
    // /proc/net/dev: interface: rx_bytes ... (8 campos) tx_bytes
    let t = std::fs::read_to_string("/proc/net/dev").ok()?;
    let (mut rx, mut tx) = (0u64, 0u64);
    for line in t.lines().skip(2) {
        let Some((name, rest)) = line.split_once(':') else { continue };
        let name = name.trim();
        if name == "lo" || name.starts_with("veth") || name.starts_with("docker") || name.starts_with("br-") {
            continue;
        }
        let f: Vec<u64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        if f.len() >= 9 {
            rx += f[0];
            tx += f[8];
        }
    }
    Some((rx, tx))
}

#[cfg(test)]
mod live {
    #[test]
    #[ignore]
    fn now() {
        let mut m = super::Meter::default();
        m.sample();
        std::thread::sleep(std::time::Duration::from_secs(1));
        m.sample();
        println!("totais = {:?} · taxa = {:?}", super::totals(), m.rate);
    }
}
