//! Páginas: escrever e guardar texto e desenhos numa janela própria.

pub mod armazem;
pub mod blocos;
pub mod blocos_ui;
#[allow(dead_code)]
pub mod campo;
pub mod cores;
pub mod desenho;
#[cfg(windows)]
pub mod janela;
#[cfg(target_os = "linux")]
#[path = "janela_linux.rs"]
pub mod janela;
pub mod logica;
pub mod menu_blocos;
pub mod modelo;
#[allow(dead_code)] // a tela do desenho ainda vai usar
pub mod quadro;
#[allow(dead_code)]
pub mod quadro_desenho;
#[allow(dead_code)]
pub mod quadro_gesto;

/// Os testes que abrem imagem precisam do COM do Windows na thread deles.
#[cfg(test)]
fn com() {
    #[cfg(windows)]
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
}
