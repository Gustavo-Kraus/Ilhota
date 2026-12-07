//! Gerenciador de conexões SSH.
// Partes só serão usadas pelas próximas tarefas (cofre, comando, UI).
#![allow(dead_code)]

pub mod askpass;
pub mod cofre;
pub mod conectar;
pub mod desenho;
#[cfg(windows)]
pub mod janela;
pub mod modelo;

#[allow(unused_imports)]
pub use cofre::*;
#[allow(unused_imports)]
pub use modelo::*;
