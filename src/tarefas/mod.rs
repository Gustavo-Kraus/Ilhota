//! Gerenciador de tarefas da Ilhota. Cada aba é um arquivo em `paginas/`; o que fala com
//! o sistema tem um arquivo por sistema (`*_linux.rs`), com os mesmos nomes.

pub mod ajustes;
pub mod base;
pub mod casca;
#[cfg_attr(target_os = "linux", path = "coleta_linux.rs")]
pub mod coleta;
pub mod gravacao;
#[cfg_attr(target_os = "linux", path = "janela_linux.rs")]
pub mod janela;
pub mod leitura;
#[cfg_attr(target_os = "linux", path = "monitor_linux.rs")]
pub mod monitor;
pub mod pagina;
mod paginas;
pub mod tipos;
