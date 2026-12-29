//! Bateria do notebook pelo UPower, que já guarda 7 dias de carga e consumo: nada é gravado aqui.

use crate::bateria::{Dados, Estado};
use std::sync::{Arc, Mutex};
use zbus::blocking::Connection;
use zbus::zvariant::OwnedObjectPath;

const UP: &str = "org.freedesktop.UPower";

static ULTIMO: Mutex<Option<Arc<Dados>>> = Mutex::new(None);

pub fn ultimo() -> Option<Arc<Dados>> {
    ULTIMO.lock().unwrap().clone()
}

/// Lê numa thread e chama `depois` quando houver dados novos.
pub fn atualizar(depois: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().name("energia".into()).spawn(move || {
        if let Some(d) = ler() {
            *ULTIMO.lock().unwrap() = Some(Arc::new(d));
            depois();
        }
    });
}

/// Passou tempo bastante para o UPower ter anotado algo novo.
pub fn velho() -> bool {
    ultimo().is_some_and(|d| crate::tarefas::gravacao::agora() - d.agora >= 15)
}

/// A ilha repinta: o mesmo aviso de quando a energia muda.
pub fn repintar_ilha() {
    crate::platform::post(0, 0x0218, 0x000A, 0);
}

fn ler() -> Option<Dados> {
    let c = Connection::system().ok()?;
    let lista: Vec<OwnedObjectPath> = crate::sys::proxy(&c, UP, "/org/freedesktop/UPower", UP).ok()?.call("EnumerateDevices", &()).ok()?;
    // Type 2 = bateria; PowerSupply = alimenta o PC (mouse e fone não)
    let p = lista.iter().filter_map(|d| crate::sys::proxy(&c, UP, d.as_str(), "org.freedesktop.UPower.Device").ok()).find(|p| {
        p.get_property::<u32>("Type").unwrap_or(0) == 2 && p.get_property("PowerSupply").unwrap_or(false) && p.get_property("IsPresent").unwrap_or(false)
    })?;
    let f = |k: &str| p.get_property::<f64>(k).unwrap_or(0.0) as f32;
    // estado 0 = marca de quando o UPower abriu, sem leitura
    let historico = |qual: &str| -> Vec<(i64, f32)> {
        let v: Vec<(u32, f64, u32)> = p.call("GetHistory", &(qual, 7 * 86400u32, 50_000u32)).unwrap_or_default();
        let mut v: Vec<(i64, f32)> = v.into_iter().filter(|x| x.2 != 0).map(|x| (x.0 as i64, x.1 as f32)).collect();
        v.sort_by_key(|x| x.0);
        v
    };
    let estado = match p.get_property::<u32>("State").unwrap_or(0) {
        1 => Estado::Carregando,
        2 | 3 | 6 => Estado::Usando,
        _ => Estado::Parada,
    };
    let (energia, cheia_wh) = (f("Energy"), f("EnergyFull"));
    Some(Dados {
        agora: crate::tarefas::gravacao::agora(),
        fuso: crate::tarefas::gravacao::fuso(),
        pct: if energia > 0.0 && cheia_wh > 0.0 { (energia / cheia_wh * 100.0).min(100.0) } else { f("Percentage") },
        watts: f("EnergyRate"),
        falta_s: p.get_property(if estado == Estado::Carregando { "TimeToFull" } else { "TimeToEmpty" }).unwrap_or(0),
        estado,
        cheia_wh,
        nova_wh: f("EnergyFullDesign"),
        ciclos: p.get_property("ChargeCycles").unwrap_or(0),
        limite: p.get_property("ChargeThresholdEnabled").unwrap_or(false).then(|| p.get_property("ChargeEndThreshold").unwrap_or(100)),
        carga: historico("charge"),
        potencia: historico("rate"),
    })
}

#[cfg(test)]
#[test]
#[ignore]
fn vivo() {
    let t = std::time::Instant::now();
    let d = ler().expect("sem bateria");
    println!("{:?}: {} · {} pontos de carga, {} de consumo · {:?}", t.elapsed(), crate::bateria::frase(&d), d.carga.len(), d.potencia.len(), (d.pct, d.estado, d.falta_s, d.ciclos, d.limite));
}
