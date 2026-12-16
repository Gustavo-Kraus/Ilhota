//! Opções do gerenciador em `<config>/tarefas/ajustes.json`. Toda mudança passa
//! por `mudar` (lê, muda, grava), para a janela e o monitor não se sobrescreverem.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const INTERVALOS: [(u64, &str); 4] = [(500, "0,5 s"), (1000, "1 s"), (2000, "2 s"), (5000, "5 s")];
pub const RETENCOES: [u16; 4] = [1, 7, 14, 30];
pub const OPACIDADES: [u8; 4] = [40, 60, 80, 100];

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Ajustes {
    pub intervalo_ms: u64,
    /// Índice em `paginas::ABAS`.
    pub pagina_inicial: usize,
    pub sempre_no_topo: bool,
    /// Processos: 0 apps, 1 árvore, 2 lista.
    pub visao: u8,
    pub ocultar_sistema: bool,
    pub painel: bool,
    pub gravar: bool,
    pub retencao_dias: u16,
    pub monitor: bool,
    /// Em %.
    pub monitor_opacidade: u8,
    pub monitor_travado: bool,
    pub monitor_pos: Option<(i32, i32)>,
}

impl Default for Ajustes {
    fn default() -> Self {
        Ajustes { intervalo_ms: 1000, pagina_inicial: 0, sempre_no_topo: false, visao: 0, ocultar_sistema: false, painel: true, gravar: true, retencao_dias: 30, monitor: false, monitor_opacidade: 100, monitor_travado: false, monitor_pos: None }
    }
}

impl Ajustes {
    /// Valor fora do que a tela oferece (arquivo editado à mão) volta ao padrão.
    fn corrigir(mut self) -> Self {
        let p = Ajustes::default();
        if !INTERVALOS.iter().any(|i| i.0 == self.intervalo_ms) {
            self.intervalo_ms = p.intervalo_ms;
        }
        if self.pagina_inicial >= super::paginas::ABAS.len() {
            self.pagina_inicial = p.pagina_inicial;
        }
        if self.visao > 2 {
            self.visao = p.visao;
        }
        if !RETENCOES.contains(&self.retencao_dias) {
            self.retencao_dias = p.retencao_dias;
        }
        self.monitor_opacidade = self.monitor_opacidade.clamp(OPACIDADES[0], 100);
        self
    }
}

/// Pasta dos dados do gerenciador.
pub fn pasta() -> PathBuf {
    crate::platform::config_dir().join("tarefas")
}

/// Sem arquivo ou com arquivo estragado: o padrão.
pub fn ler(pasta: &Path) -> Ajustes {
    std::fs::read(pasta.join("ajustes.json")).ok().and_then(|b| serde_json::from_slice::<Ajustes>(&b).ok()).unwrap_or_default().corrigir()
}

pub fn mudar(pasta: &Path, f: impl FnOnce(&mut Ajustes)) -> Ajustes {
    let mut a = ler(pasta);
    f(&mut a);
    let a = a.corrigir();
    let tmp = pasta.join("ajustes.json.tmp");
    let gravou = std::fs::create_dir_all(pasta).and_then(|_| std::fs::write(&tmp, serde_json::to_vec_pretty(&a).unwrap_or_default())).and_then(|_| std::fs::rename(&tmp, pasta.join("ajustes.json")));
    if let Err(e) = gravou {
        crate::log(&format!("tarefas: os ajustes não foram salvos: {e}"));
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn salva_le_e_corrige() {
        let p = std::env::temp_dir().join(format!("ilhota-ajustes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        assert_eq!(ler(&p), Ajustes::default());
        mudar(&p, |a| (a.visao, a.intervalo_ms, a.painel) = (1, 2000, false));
        let a = ler(&p);
        assert_eq!((a.visao, a.intervalo_ms, a.painel), (1, 2000, false));
        std::fs::write(p.join("ajustes.json"), br#"{"intervalo_ms":7,"pagina_inicial":99,"retencao_dias":9999,"visao":9}"#).unwrap();
        assert_eq!(ler(&p), Ajustes::default());
        std::fs::write(p.join("ajustes.json"), b"{\"visao\":").unwrap();
        assert_eq!(ler(&p), Ajustes::default());
        let _ = std::fs::remove_dir_all(&p);
    }
}
