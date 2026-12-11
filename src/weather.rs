//! Clima pelo Open-Meteo (grátis, sem conta). Só o nome da cidade (ou as
//! coordenadas) sai do PC. Atualiza a cada 30 min numa thread que dorme.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::platform::WM_APP;

use crate::http;

pub const WM_WEATHER: u32 = WM_APP + 30;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Weather {
    pub place: String,
    pub temp: f32,
    pub code: i32,
    pub is_day: bool,
    pub max: f32,
    pub min: f32,
    /// Minutos até a chuva começar (próximas 2 h, de 15 em 15 min); 0 = chovendo.
    pub rain_in: Option<u32>,
    pub feels: Option<f32>,
    pub humidity: Option<u32>,
    /// km/h.
    pub wind: Option<f32>,
    /// Chance de chuva hoje (%).
    pub rain_prob: Option<u32>,
    pub uv: Option<f32>,
    /// "HH:MM".
    pub sunrise: String,
    pub sunset: String,
    /// Os próximos dias (sem hoje).
    pub days: Vec<Day>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Day {
    /// 0 = domingo.
    pub weekday: u8,
    pub code: i32,
    pub max: f32,
    pub min: f32,
    pub rain_prob: Option<u32>,
}

impl Weather {
    pub fn describe(&self) -> &'static str {
        describe(self.code)
    }
}

pub fn describe(code: i32) -> &'static str {
    match code {
        0 => "Céu limpo",
        1 => "Quase limpo",
        2 => "Parcialmente nublado",
        3 => "Nublado",
        45 | 48 => "Neblina",
        51..=57 => "Garoa",
        61..=67 => "Chuva",
        71..=77 | 85 | 86 => "Neve",
        80..=82 => "Pancadas de chuva",
        95..=99 => "Tempestade",
        _ => "",
    }
}

#[derive(Clone)]
pub struct WeatherHandle {
    tx: Sender<String>,
    pub state: Arc<Mutex<Option<Weather>>>,
}

impl WeatherHandle {
    pub fn start(hwnd: isize, place: String) -> WeatherHandle {
        let (tx, rx) = channel::<String>();
        let state = Arc::new(Mutex::new(None));
        let st = state.clone();
        let raw = hwnd;
        let _ = std::thread::Builder::new().name("weather".into()).spawn(move || {
            let mut place = place;
            let mut coords: Option<(f64, f64, String)> = None;
            let mut soon = false; // chuva perto: olha de novo em 15 min
            loop {
                if !place.trim().is_empty() {
                    if coords.is_none() {
                        // coordenadas não têm nome: mostra o texto da config
                        coords = locate(&place).map(|(la, lo, n)| (la, lo, if n.is_empty() { place.clone() } else { n }));
                    }
                    if let Some((lat, lon, name)) = &coords {
                        if let Some(w) = forecast(*lat, *lon, name) {
                            soon = w.rain_in.is_some();
                            *st.lock().unwrap() = Some(w);
                            crate::platform::post(raw, WM_WEATHER, 0, 0);
                        }
                    }
                }
                // sem cidade não há o que buscar: espera só por uma config nova
                let wait = if place.trim().is_empty() { Duration::from_secs(u32::MAX as u64) } else if coords.is_none() { Duration::from_secs(300) } else if soon { Duration::from_secs(900) } else { Duration::from_secs(1800) };
                match rx.recv_timeout(wait) {
                    Ok(new) => {
                        if new != place {
                            place = new;
                            coords = None;
                            // sem limpar, a cidade antiga fica na tela se a busca da nova falhar
                            *st.lock().unwrap() = None;
                            crate::platform::post(raw, WM_WEATHER, 0, 0);
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        WeatherHandle { tx, state }
    }

    /// Cidade nova na config (ou a mesma: força atualizar).
    pub fn set_place(&self, place: &str) {
        let _ = self.tx.send(place.to_string());
    }
}

/// "Curitiba" → geocodificação; "-25.43,-49.27" → coordenadas direto.
fn locate(place: &str) -> Option<(f64, f64, String)> {
    if let Some((a, b)) = place.split_once(',') {
        if let (Ok(lat), Ok(lon)) = (a.trim().parse::<f64>(), b.trim().parse::<f64>()) {
            return Some((lat, lon, String::new()));
        }
    }
    let url = format!("https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=pt&format=json", http::encode(place.trim()));
    let r = http::get(&url, &[]).ok()?;
    let j = r.json()?;
    let first = j.get("results")?.get(0)?;
    Some((first.get("latitude")?.as_f64()?, first.get("longitude")?.as_f64()?, first.get("name")?.as_str().unwrap_or("").to_string()))
}

fn forecast(lat: f64, lon: f64, name: &str) -> Option<Weather> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code,is_day&daily=weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max,uv_index_max,sunrise,sunset&minutely_15=precipitation&forecast_minutely_15=8&timezone=auto&forecast_days=6"
    );
    let r = http::get(&url, &[]).ok()?;
    if !r.ok() {
        return None;
    }
    parse(&r.json()?, name)
}

fn parse(j: &serde_json::Value, name: &str) -> Option<Weather> {
    let cur = j.get("current")?;
    let daily = j.get("daily")?;
    let day = |k: &str, i: usize| daily.get(k).and_then(|v| v.get(i));
    let num = |k: &str, i: usize| day(k, i).and_then(|v| v.as_f64()).map(|v| v as f32);
    let hour = |k: &str| day(k, 0).and_then(|v| v.as_str()).and_then(|t| t.split_once('T')).map(|(_, h)| h.to_string()).unwrap_or_default();
    let cur_num = |k: &str| cur.get(k).and_then(|v| v.as_f64()).map(|v| v as f32);
    // um dia sem dado fica de fora, em vez de derrubar a previsão toda
    let days = (1..6)
        .filter_map(|i| {
            Some(Day {
                weekday: weekday(day("time", i)?.as_str()?)?,
                code: day("weather_code", i)?.as_i64()? as i32,
                max: num("temperature_2m_max", i)?,
                min: num("temperature_2m_min", i)?,
                rain_prob: num("precipitation_probability_max", i).map(|v| v as u32),
            })
        })
        .collect();
    Some(Weather {
        place: name.to_string(),
        temp: cur.get("temperature_2m")?.as_f64()? as f32,
        code: cur.get("weather_code")?.as_i64()? as i32,
        is_day: cur.get("is_day").and_then(|v| v.as_i64()).unwrap_or(1) == 1,
        max: num("temperature_2m_max", 0)?,
        min: num("temperature_2m_min", 0)?,
        rain_in: rain_in(j),
        feels: cur_num("apparent_temperature"),
        humidity: cur_num("relative_humidity_2m").map(|v| v as u32),
        wind: cur_num("wind_speed_10m"),
        rain_prob: num("precipitation_probability_max", 0).map(|v| v as u32),
        uv: num("uv_index_max", 0),
        sunrise: hour("sunrise"),
        sunset: hour("sunset"),
        days,
    })
}

/// "2026-12-11" → dia da semana (0 = domingo).
fn weekday(date: &str) -> Option<u8> {
    let mut p = date.split('-').map(|v| v.parse::<i64>().ok());
    let (y, m, d) = (p.next()??, p.next()??, p.next()??);
    // 1970-01-01 foi quinta
    Some((crate::countdown::days_from_civil(y, m, d) + 4).rem_euclid(7) as u8)
}

/// Chuva chegando: primeiro quarto de hora (a partir de agora) com chuva de verdade.
fn rain_in(j: &serde_json::Value) -> Option<u32> {
    let m = j.get("minutely_15")?;
    let times = m.get("time")?.as_array()?;
    let mm = m.get("precipitation")?.as_array()?;
    let now = j.get("current")?.get("time")?.as_str()?;
    // horários locais "2026-12-03T16:15": comparar como texto funciona
    let mut k = 0u32;
    for (t, p) in times.iter().zip(mm) {
        let (Some(t), Some(p)) = (t.as_str(), p.as_f64()) else { continue };
        if slot_end(t).as_str() <= now {
            continue; // quarto de hora que já passou
        }
        if p >= 0.2 {
            return Some(k * 15);
        }
        k += 1;
    }
    None
}

/// Fim do quarto de hora que começa em `t` ("…T16:15" → "…T16:30").
fn slot_end(t: &str) -> String {
    let (day, hm) = t.split_once('T').unwrap_or((t, "00:00"));
    let (h, m) = hm.split_once(':').unwrap_or(("0", "0"));
    let total = h.parse::<u32>().unwrap_or(0) * 60 + m.parse::<u32>().unwrap_or(0) + 15;
    if total >= 24 * 60 {
        return format!("{day}T24:00");
    }
    format!("{day}T{:02}:{:02}", total / 60, total % 60)
}

/// Teste de linha de comando: `ilhota --weather Curitiba`.
pub fn debug(place: &str) {
    match locate(place) {
        Some((lat, lon, name)) => {
            println!("local: {name} ({lat:.3}, {lon:.3})");
            match forecast(lat, lon, &name) {
                Some(w) => println!("agora {:.0}° {} {w:#?}", w.temp, w.describe()),
                None => println!("previsão falhou"),
            }
        }
        None => println!("não achei a cidade"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resp(now: &str, times: &[&str], mm: &[f64]) -> serde_json::Value {
        serde_json::json!({"current": {"time": now}, "minutely_15": {"time": times, "precipitation": mm}})
    }

    #[test]
    fn proximos_dias() {
        let j = serde_json::json!({
            "current": {"temperature_2m": 27.0, "weather_code": 2, "apparent_temperature": 29.4},
            "daily": {
                "time": ["2026-12-11", "2026-12-12", "2026-12-13"],
                "weather_code": [2, 61, null],
                "temperature_2m_max": [28.0, 26.0, 25.0],
                "temperature_2m_min": [20.0, 19.0, 18.0],
                "sunrise": ["2026-12-11T05:11"],
            }
        });
        let w = parse(&j, "X").unwrap();
        assert_eq!((w.max, w.feels, w.sunrise.as_str(), w.uv), (28.0, Some(29.4), "05:11", None));
        // o dia sem código fica de fora; 2026-12-12 é sábado
        assert_eq!(w.days, vec![Day { weekday: 6, code: 61, max: 26.0, min: 19.0, rain_prob: None }]);
        assert_eq!(weekday("2026-12-11"), Some(5));
    }

    #[test]
    fn rain_soon() {
        let t = ["2026-12-03T16:00", "2026-12-03T16:15", "2026-12-03T16:30", "2026-12-03T16:45"];
        assert_eq!(rain_in(&resp("2026-12-03T16:05", &t, &[0.0, 0.0, 0.6, 1.0])), Some(30));
        assert_eq!(rain_in(&resp("2026-12-03T16:05", &t, &[0.4, 0.0, 0.0, 0.0])), Some(0));
        assert_eq!(rain_in(&resp("2026-12-03T16:05", &t, &[0.0, 0.1, 0.0, 0.0])), None);
        // quarto de hora que já passou não conta
        assert_eq!(rain_in(&resp("2026-12-03T16:20", &t, &[0.9, 0.0, 0.5, 0.0])), Some(15));
        assert_eq!(slot_end("2026-12-03T23:45"), "2026-12-03T24:00");
    }
}
