//! Ícones e miniaturas em segundo plano. O shell pode levar segundos por arquivo
//! (instaladores, atalhos, vídeos, nuvem); a janela pede, desenha um "carregando"
//! no lugar e recebe o resultado por mensagem, sem travar.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

#[cfg(windows)]
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
#[cfg(windows)]
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
#[cfg(windows)]
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, HICON, WM_APP};

#[cfg(target_os = "linux")]
pub use super::icones_linux::Resposta;
#[cfg(windows)]
use super::shell;

/// A resposta chegou: `LPARAM` é um `Box<Resposta>`.
#[cfg(windows)]
pub const WM_ICONE: u32 = WM_APP + 56;

pub enum Pedido {
    /// `real`: lê o ícone do próprio arquivo (exe, atalho...), não só da extensão.
    /// `ext`: extensão do arquivo, para guardar o nome do tipo (`None` em pastas).
    Icone {
        path: PathBuf,
        is_dir: bool,
        #[cfg(windows)]
        real: bool,
        ext: Option<String>,
        /// Tamanho em pixels.
        #[cfg(target_os = "linux")]
        px: u32,
    },
    /// `so_cache`: usa só a miniatura que já existe (arquivo na nuvem: não baixa).
    Miniatura { path: PathBuf, tam: i32, so_cache: bool },
}

#[cfg(windows)]
pub struct Resposta {
    pub chave: String,
    pub ger: u64,
    pub icone: Option<HICON>,
    pub bitmap: Option<HBITMAP>,
    /// (extensão, nome do tipo: "Aplicativo", "Imagem PNG"...), quando veio junto com o ícone.
    pub tipo: Option<(String, String)>,
}

#[cfg(windows)]
impl Resposta {
    /// Solta os handles do Windows que ninguém usou.
    pub fn descartar(self) {
        if let Some(h) = self.icone {
            shell::destroy_icon(h);
        }
        if let Some(b) = self.bitmap {
            unsafe {
                let _ = DeleteObject(b);
            }
        }
    }
}

/// Ícones primeiro (aparecem logo); miniaturas depois, a mais recente na frente.
#[derive(Default)]
pub(super) struct Filas {
    icones: VecDeque<(u64, String, Pedido)>,
    miniaturas: VecDeque<(u64, String, Pedido)>,
    fim: bool,
}

impl Filas {
    fn proximo(&mut self) -> Option<(u64, String, Pedido)> {
        self.icones.pop_front().or_else(|| self.miniaturas.pop_back())
    }
}

pub(super) type Fila = Arc<(Mutex<Filas>, Condvar)>;

pub struct Carregador {
    filas: Fila,
    ger: Arc<AtomicU64>,
    pendentes: HashSet<String>,
}

impl Carregador {
    #[cfg(windows)]
    pub fn new(hwnd: HWND) -> Carregador {
        let h = hwnd.0 as isize;
        Self::com(move |f, g| {
            // a miniatura de um vídeo leva segundos: os ícones têm uma thread só deles
            let (f2, g2) = (f.clone(), g.clone());
            let _ = std::thread::Builder::new().name("explorer-icones-2".into()).spawn(move || trabalhar(f2, g2, h, true));
            trabalhar(f, g, h, false)
        })
    }

    /// Com o corpo da thread que atende os pedidos.
    pub(super) fn com(corpo: impl FnOnce(Fila, Arc<AtomicU64>) + Send + 'static) -> Carregador {
        let filas: Fila = Arc::default();
        let ger = Arc::new(AtomicU64::new(0));
        let (f, g) = (filas.clone(), ger.clone());
        let _ = std::thread::Builder::new().name("explorer-icones".into()).spawn(move || corpo(f, g));
        Carregador { filas, ger, pendentes: HashSet::new() }
    }

    /// Pede uma imagem (uma vez por chave enquanto não chega).
    pub fn pedir(&mut self, chave: &str, p: Pedido) {
        if !self.pendentes.insert(chave.to_string()) {
            return;
        }
        let ger = self.ger.load(Ordering::Relaxed);
        let (m, cv) = &*self.filas;
        let mut f = m.lock().unwrap();
        match p {
            Pedido::Icone { .. } => f.icones.push_back((ger, chave.to_string(), p)),
            Pedido::Miniatura { .. } => f.miniaturas.push_back((ger, chave.to_string(), p)),
        }
        cv.notify_all(); // há uma thread só de ícones: acordar uma podia ser a errada
    }

    pub fn pendente(&self, chave: &str) -> bool {
        self.pendentes.contains(chave)
    }

    pub fn ocupado(&self) -> bool {
        !self.pendentes.is_empty()
    }

    /// Trocou de pasta: o que ainda não começou fica para trás.
    pub fn nova_geracao(&mut self) {
        self.ger.fetch_add(1, Ordering::Relaxed);
        self.pendentes.clear();
        let mut f = self.filas.0.lock().unwrap();
        f.icones.clear();
        f.miniaturas.clear();
    }

    /// A resposta chegou. `false`: é de uma geração antiga (descarte).
    pub fn chegou(&mut self, r: &Resposta) -> bool {
        if r.ger != self.ger.load(Ordering::Relaxed) {
            return false;
        }
        self.pendentes.remove(&r.chave);
        true
    }
}

impl Drop for Carregador {
    fn drop(&mut self) {
        let (m, cv) = &*self.filas;
        m.lock().unwrap().fim = true;
        cv.notify_all();
    }
}

/// Espera o próximo pedido da pasta atual; `None` = a janela fechou.
pub(super) fn proximo(filas: &Fila, ger: &AtomicU64, so_icones: bool) -> Option<(u64, String, Pedido)> {
    let (m, cv) = &**filas;
    let mut f = m.lock().unwrap();
    loop {
        if f.fim {
            return None;
        }
        match if so_icones { f.icones.pop_front() } else { f.proximo() } {
            // trocou de pasta enquanto esperava
            Some(x) if x.0 != ger.load(Ordering::Relaxed) => {}
            Some(x) => return Some(x),
            None => f = cv.wait(f).unwrap(),
        }
    }
}

#[cfg(windows)]
fn trabalhar(filas: Fila, ger: Arc<AtomicU64>, hwnd: isize, so_icones: bool) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    while let Some((g, chave, p)) = proximo(&filas, &ger, so_icones) {
        let r = match p {
            Pedido::Icone { path, is_dir, real, ext } => {
                // o SHGetFileInfo falha à toa com duas threads nele ao mesmo tempo, e o ícone
                // que falha não é pedido de novo: um por vez, e tenta mais duas (a janela e a
                // dock também o chamam)
                static VEZ: Mutex<()> = Mutex::new(());
                let (icone, tipo) = {
                    let _vez = VEZ.lock().unwrap();
                    let mut r = shell::icon_and_type(&path, is_dir, real);
                    for _ in 0..2 {
                        if r.0.is_some() {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(15));
                        r = shell::icon_and_type(&path, is_dir, real);
                    }
                    r
                };
                let tipo = ext.filter(|_| !tipo.is_empty()).map(|e| (e, tipo));
                Resposta { chave, ger: g, icone, bitmap: None, tipo }
            }
            Pedido::Miniatura { path, tam, so_cache } => {
                Resposta { chave, ger: g, icone: None, bitmap: shell::thumbnail(&path, tam, so_cache), tipo: None }
            }
        };
        let b = Box::into_raw(Box::new(r));
        unsafe {
            if PostMessageW(HWND(hwnd as _), WM_ICONE, WPARAM(0), LPARAM(b as isize)).is_err() {
                Box::from_raw(b).descartar(); // a janela fechou
            }
        }
    }
    unsafe {
        windows::Win32::System::Com::CoUninitialize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icones_antes_das_miniaturas() {
        let mut f = Filas::default();
        let mini = |n: &str| (0, n.to_string(), Pedido::Miniatura { path: PathBuf::new(), tam: 1, so_cache: true });
        let ico = |n: &str| (0, n.to_string(), Pedido::Icone {
            path: PathBuf::new(),
            is_dir: false,
            #[cfg(windows)]
            real: false,
            ext: None,
            #[cfg(target_os = "linux")]
            px: 1,
        });
        f.miniaturas.push_back(mini("m1"));
        f.miniaturas.push_back(mini("m2"));
        f.icones.push_back(ico("i1"));
        let ordem: Vec<String> = std::iter::from_fn(|| f.proximo().map(|x| x.1)).collect();
        // miniatura mais recente primeiro: é a que está na tela agora
        assert_eq!(ordem, ["i1", "m2", "m1"]);
    }
}
