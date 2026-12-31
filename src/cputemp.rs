//! Temperatura do processador para a faixa do modo jogo.
//!
//! Windows: não há leitura direta sem driver de administrador. Vale o Core Temp, se estiver
//! aberto (memória compartilhada dele); senão, a zona térmica que o próprio PC informa ao
//! Windows (comum em notebook, rara em PC de mesa). Sem nenhum dos dois, não aparece.
//! Linux: o sensor do processador em /sys/class/hwmon.

/// A mais quente das leituras que fazem sentido. Zona térmica de enfeite fica parada em ~27 °C.
fn maior(graus: impl Iterator<Item = f64>) -> Option<u32> {
    graus.filter(|c| (30.0..120.0).contains(c)).max_by(f64::total_cmp).map(|c| c.round() as u32)
}

#[cfg(windows)]
mod imp {
    use super::maior;
    use crate::stats::Contador;
    use windows::core::w;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Memory::{MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ};

    /// `CORE_TEMP_SHARED_DATA`: carga [u32; 256], TjMax [u32; 128], núcleos, processadores,
    /// temperaturas [f32; 256], quatro f32, nome [100], Fahrenheit?, distância até o TjMax?
    const TAM: usize = 2686;

    pub(super) fn core_temp(d: &[u8; TAM]) -> Option<u32> {
        let u = |i: usize| u32::from_le_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]);
        let (nucleos, cpus) = (u(1536) as usize, (u(1540) as usize).max(1));
        let (fahrenheit, distancia) = (d[2684] != 0, d[2685] != 0);
        maior((0..nucleos.saturating_mul(cpus).min(256)).map(|i| {
            let mut t = f32::from_bits(u(1544 + i * 4)) as f64;
            if distancia {
                // um TjMax por processador; na distância ele vem na mesma unidade da leitura
                t = u(1024 + (i / nucleos).min(127) * 4) as f64 - t;
            }
            if fahrenheit { (t - 32.0) / 1.8 } else { t }
        }))
    }

    /// Abre a cada leitura: um identificador guardado manteria viva a última leitura de um
    /// Core Temp já fechado.
    fn ler_core_temp() -> Option<u32> {
        unsafe {
            let h = OpenFileMappingW(FILE_MAP_READ.0, false, w!("CoreTempMappingObject")).ok()?;
            let v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, TAM);
            let t = (!v.Value.is_null()).then(|| std::ptr::read_volatile(v.Value as *const [u8; TAM]));
            if t.is_some() {
                let _ = UnmapViewOfFile(v);
            }
            let _ = CloseHandle(h);
            core_temp(&t?)
        }
    }

    pub struct Cpu(Option<Contador>);

    impl Cpu {
        pub fn open() -> Cpu {
            Cpu(Contador::open_path(w!("\\Thermal Zone Information(*)\\High Precision Temperature")))
        }

        /// °C do processador.
        pub fn temp(&self) -> Option<u32> {
            // o contador vem em décimos de kelvin
            ler_core_temp().or_else(|| maior(self.0.as_ref()?.valores()?.into_iter().map(|v| v / 10.0 - 273.15)))
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::maior;
    use std::path::{Path, PathBuf};

    pub struct Cpu(Option<PathBuf>);

    /// `temp1_input` do sensor do processador: Tctl nos AMD, o chip inteiro nos Intel.
    pub(super) fn sensor(raiz: &Path) -> Option<PathBuf> {
        let nome = |p: &Path| std::fs::read_to_string(p.join("name")).unwrap_or_default();
        std::fs::read_dir(raiz).ok()?.flatten().map(|e| e.path()).find(|p| matches!(nome(p).trim(), "k10temp" | "zenpower" | "coretemp" | "cpu_thermal")).map(|p| p.join("temp1_input"))
    }

    impl Cpu {
        pub fn open() -> Cpu {
            Cpu(sensor("/sys/class/hwmon".as_ref()))
        }

        /// °C do processador.
        pub fn temp(&self) -> Option<u32> {
            let t: f64 = std::fs::read_to_string(self.0.as_ref()?).ok()?.trim().parse().ok()?;
            maior(std::iter::once(t / 1000.0))
        }
    }
}

pub use imp::Cpu;

#[cfg(test)]
mod tests {
    #[test]
    fn descarta_leitura_sem_sentido() {
        assert_eq!(super::maior([27.8, 61.4, 58.0].into_iter()), Some(61));
        assert_eq!(super::maior([27.8, 0.0, 250.0, f64::NAN].into_iter()), None);
    }

    #[cfg(windows)]
    #[test]
    fn le_o_formato_do_core_temp() {
        let mut d = [0u8; 2686];
        let poe = |d: &mut [u8; 2686], i: usize, v: u32| d[i..i + 4].copy_from_slice(&v.to_le_bytes());
        assert_eq!(super::imp::core_temp(&d), None);
        poe(&mut d, 1024, 95); // TjMax
        poe(&mut d, 1536, 2);
        poe(&mut d, 1540, 1);
        poe(&mut d, 1544, 61.0f32.to_bits());
        poe(&mut d, 1548, 68.0f32.to_bits());
        // fora dos 2 núcleos: não conta
        poe(&mut d, 1552, 99.0f32.to_bits());
        assert_eq!(super::imp::core_temp(&d), Some(68));
        d[2685] = 1; // distância até o TjMax: a menor é a mais quente
        assert_eq!(super::imp::core_temp(&d), Some(34));
        d[2685] = 0;
        d[2684] = 1;
        poe(&mut d, 1544, 140.0f32.to_bits());
        poe(&mut d, 1548, 158.0f32.to_bits());
        assert_eq!(super::imp::core_temp(&d), Some(70));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn acha_o_sensor_do_processador() {
        let d = std::env::temp_dir().join(format!("ilhota-cputemp-{}", std::process::id()));
        for (p, nome) in [("hwmon0", "nvme\n"), ("hwmon1", "k10temp\n")] {
            std::fs::create_dir_all(d.join(p)).unwrap();
            std::fs::write(d.join(p).join("name"), nome).unwrap();
        }
        assert_eq!(super::imp::sensor(&d), Some(d.join("hwmon1/temp1_input")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    #[ignore]
    fn ao_vivo() {
        println!("processador: {:?} °C", super::Cpu::open().temp());
    }
}
