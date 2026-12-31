//! FPS de jogos: no Linux só com uma camada dentro do jogo (MangoHud), então a faixa mostra
//! CPU, GPU, memória, temperatura e ping, sem FPS.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    AccessDenied,
    SemSuporte,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub fps: f32,
    pub low1: Option<f32>,
    pub frames: Vec<f32>,
}

impl Error {
    /// Aqui nunca há FPS: não é um problema para avisar.
    pub fn aviso(self) -> Option<String> {
        None
    }
}

pub struct Fps;

impl Fps {
    pub fn start() -> Result<Fps, Error> {
        Err(Error::SemSuporte)
    }
    pub fn stats(&self, _: u32, _: usize) -> Option<Stats> {
        None
    }
}

pub fn request_permission() {}
