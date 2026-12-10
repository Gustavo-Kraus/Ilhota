//! Ícones e miniaturas em segundo plano. O shell pode levar segundos por arquivo
//! (instaladores, atalhos, vídeos, nuvem); a janela pede, desenha um "carregando"
//! no lugar e recebe o resultado por mensagem, sem travar.

use std::collections::{HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{DeleteObject, HBITMAP};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, HICON, WM_APP};

use super::shell;

/// A resposta chegou: `LPARAM` é um `Box<Resposta>`.
pub const WM_ICONE: u32 = WM_APP + 56;

pub enum Pedido {
    /// `real`: lê o ícone do próprio arquivo (exe, atalho...), não só da extensão.
    /// `ext`: extensão do arquivo, para guardar o nome do tipo (`None` em pastas).
    Icone { path: PathBuf, is_dir: bool, real: bool, ext: Option<String> },
    /// `so_cache`: usa só a miniatura que já existe (arquivo na nuvem: não baixa).
    Miniatura { path: PathBuf, tam: i32, so_cache: bool },
}

pub struct Resposta {
    pub chave: String,
    pub ger: u64,
    pub icone: Option<HICON>,
    pub bitmap: Option<HBITMAP>,
    /// (extensão, nome do tipo: "Aplicativo", "Imagem PNG"...), quando veio junto com o ícone.
    pub tipo: Option<(String, String)>,
}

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
struct Filas {
    icones: VecDeque<(u64, String, Pedido)>,
    miniaturas: VecDeque<(u64, String, Pedido)>,
    fim: bool,
}

impl Filas {
    fn proximo(&mut self) -> Option<(u64, String, Pedido)> {
        self.icones.pop_front().or_else(|| self.miniaturas.pop_back())
    }
}

pub struct Carregador {
    filas: Arc<(Mutex<Filas>, Condvar)>,
    ger: Arc<AtomicU64>,
    pendentes: HashSet<String>,
}

impl Carregador {
    pub fn new(hwnd: HWND) -> Carregador {
        let filas: Arc<(Mutex<Filas>, Condvar)> = Arc::default();
        let ger = Arc::new(AtomicU64::new(0));
        let (f, g, h) = (filas.clone(), ger.clone(), hwnd.0 as isize);
        let _ = std::thread::Builder::new().name("explorer-icones".into()).spawn(move || trabalhar(f, g, h));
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
        cv.notify_one();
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

fn trabalhar(filas: Arc<(Mutex<Filas>, Condvar)>, ger: Arc<AtomicU64>, hwnd: isize) {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    let (m, cv) = &*filas;
    loop {
        let (g, chave, p) = {
            let mut f = m.lock().unwrap();
            loop {
                if f.fim {
                    unsafe {
                        windows::Win32::System::Com::CoUninitialize();
                    }
                    return;
                }
                if let Some(x) = f.proximo() {
                    break x;
                }
                f = cv.wait(f).unwrap();
            }
        };
        if g != ger.load(Ordering::Relaxed) {
            continue; // trocou de pasta enquanto esperava
        }
        let r = match p {
            Pedido::Icone { path, is_dir, real, ext } => {
                let (icone, tipo) = shell::icon_and_type(&path, is_dir, real);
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icones_antes_das_miniaturas() {
        let mut f = Filas::default();
        let mini = |n: &str| (0, n.to_string(), Pedido::Miniatura { path: PathBuf::new(), tam: 1, so_cache: true });
        let ico = |n: &str| (0, n.to_string(), Pedido::Icone { path: PathBuf::new(), is_dir: false, real: false, ext: None });
        f.miniaturas.push_back(mini("m1"));
        f.miniaturas.push_back(mini("m2"));
        f.icones.push_back(ico("i1"));
        let ordem: Vec<String> = std::iter::from_fn(|| f.proximo().map(|x| x.1)).collect();
        // miniatura mais recente primeiro: é a que está na tela agora
        assert_eq!(ordem, ["i1", "m2", "m1"]);
    }
}
