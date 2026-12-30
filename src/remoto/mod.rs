//! PC remoto, de Ilhota para Ilhota. O desenho todo está em `docs/remoto.md`.
//! Aqui fica o que os dois lados usam: cifra, mensagens, canal confiável e montagem do vídeo.
#![allow(dead_code)] // sai quando o visitante (Linux) e o anfitrião (Windows) usarem

#[cfg(windows)]
pub mod anfitriao;
pub mod cifra;
pub mod cliente;
pub mod confiavel;
pub mod enlace;
pub mod mensagens;
pub mod servidor;
#[cfg(target_os = "linux")]
pub mod vaapi;
pub mod video;
#[cfg(target_os = "linux")]
pub mod visitante;

pub const PORTA: u16 = 47810;
/// Maior pacote UDP: passa inteiro em qualquer rede, inclusive VPN.
pub const PACOTE: usize = 1200;
