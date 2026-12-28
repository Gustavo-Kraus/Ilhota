//! Bateria dos aparelhos sem fio (mouse, fone, controle), pelo UPower. Filho de `battery.rs`.

use super::{kind_of, Batteries, Dev, Kind, WM_BATTERY};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use zbus::blocking::Connection;
use zbus::zvariant::OwnedObjectPath;

const UP: &str = "org.freedesktop.UPower";

impl Batteries {
    pub fn new(hwnd: isize) -> Batteries {
        Batteries { list: Arc::new(Mutex::new(Vec::new())), hwnd, pedidos: Default::default(), aplicado: Default::default() }
    }

    /// Lê de novo numa thread, depois de `delay_ms` (o aparelho demora a informar logo que conecta).
    pub fn refresh(&self, delay_ms: u64) {
        let s = self.clone();
        let n = self.pedidos.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = std::thread::Builder::new().name("baterias".into()).spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            let Some(novo) = ler() else { return };
            let mut l = s.list.lock().unwrap();
            // a leitura mais antiga que chega depois não vale
            if s.aplicado.fetch_max(n, Ordering::Relaxed) > n || *l == novo {
                return;
            }
            *l = novo;
            drop(l);
            crate::platform::post(s.hwnd, WM_BATTERY, 0, 0);
        });
    }
}

fn ler() -> Option<Vec<Dev>> {
    let c = Connection::system().ok()?;
    let mut out: Vec<Dev> = Vec::new();
    let lista: Vec<OwnedObjectPath> = crate::sys::proxy(&c, UP, "/org/freedesktop/UPower", UP).and_then(|p| p.call("EnumerateDevices", &())).unwrap_or_default();
    for d in lista {
        let Ok(p) = crate::sys::proxy(&c, UP, d.as_str(), "org.freedesktop.UPower.Device") else { continue };
        // PowerSupply = alimenta o PC (bateria do notebook, tomada)
        if p.get_property("PowerSupply").unwrap_or(true) || !p.get_property("IsPresent").unwrap_or(false) {
            continue;
        }
        let nome: String = p.get_property("Model").unwrap_or_default();
        let pct = p.get_property::<f64>("Percentage").unwrap_or(0.0).round() as u8;
        let kind = match p.get_property::<u32>("Type").unwrap_or(0) {
            5 => Kind::Mouse,
            6 => Kind::Keyboard,
            12 => Kind::Gamepad,
            17 | 19 => Kind::Headset,
            _ => kind_of(&nome),
        };
        if !nome.is_empty() {
            out.push(Dev { name: nome, pct, kind });
        }
    }
    for (name, pct) in crate::sys::baterias_bt(&c) {
        if !out.iter().any(|d| d.name == name) {
            out.push(Dev { kind: kind_of(&name), name, pct });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Some(out)
}

#[cfg(test)]
#[test]
#[ignore]
fn vivo() {
    println!("{:?}", ler());
}
