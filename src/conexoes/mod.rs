//! Gerenciador de conexões SSH.
pub mod askpass;
pub mod cofre;
pub mod conectar;
pub mod desenho;
#[cfg(windows)]
pub mod janela;
#[cfg(target_os = "linux")]
#[path = "janela_linux.rs"]
pub mod janela;
pub mod logica;
pub mod modelo;

pub use cofre::*;
pub use modelo::*;
