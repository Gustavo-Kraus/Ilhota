//! Uma página por arquivo. A ordem daqui é a das abas.

mod ajustes;
mod componentes;
mod conexoes;
mod desempenho;
mod historico;
mod inicializacao;
mod processos;
mod servicos;
mod sobre;

use super::pagina::Pagina;

pub const ABAS: [&str; 9] = ["Processos", "Desempenho", "Serviços", "Inicialização", "Conexões", "Histórico", "Componentes", "Ajustes", "Sobre"];
pub const PROCESSOS: usize = 0;
pub const DESEMPENHO: usize = 1;

pub fn todas() -> Vec<Box<dyn Pagina>> {
    vec![
        Box::new(processos::Processos::inicial()),
        Box::<desempenho::Desempenho>::default(),
        Box::<servicos::Servicos>::default(),
        Box::<inicializacao::Inicializacao>::default(),
        Box::<conexoes::Conexoes>::default(),
        Box::<historico::Historico>::default(),
        Box::<componentes::Componentes>::default(),
        Box::<ajustes::Ajustes>::default(),
        Box::<sobre::Sobre>::default(),
    ]
}
