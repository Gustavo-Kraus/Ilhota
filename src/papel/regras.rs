//! O que fazer com o papel em cada situação, e a leitura das janelas.

use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, GWL_EXSTYLE, GWL_STYLE, WS_CAPTION,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use super::modelo::{Acao, Regras};
use crate::dock_win::{center_in, covers_monitor};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Situacao {
    pub foco: bool,
    pub maximizado: bool,
    pub tela_cheia: bool,
    pub audio: bool,
    pub tela_apagada: bool,
    pub bateria: bool,
}

/// Entre as regras que valem agora, a que gasta menos.
pub fn decidir(r: &Regras, s: &Situacao) -> Acao {
    [(s.foco, r.foco), (s.maximizado, r.maximizado), (s.tela_cheia, r.tela_cheia), (s.audio, r.audio), (s.tela_apagada, r.tela_apagada), (s.bateria, r.bateria)]
        .into_iter()
        .filter_map(|(vale, acao)| vale.then_some(acao))
        .max()
        .unwrap_or(Acao::Continuar)
}

/// Uma janela de outro programa, visível na área de trabalho.
struct Janela {
    rect: RECT,
    maximizada: bool,
    barra_de_titulo: bool,
    foco: bool,
}

/// A parte da situação que vem das janelas, para um monitor.
fn situacao_de(janelas: &[Janela], (_, mon): (isize, RECT)) -> Situacao {
    Situacao {
        foco: janelas.iter().any(|j| j.foco),
        // pelo centro: a borda invisível da maximizada passa 8 px para o monitor vizinho
        maximizado: janelas.iter().any(|j| j.maximizada && center_in(&j.rect, &mon)),
        // maximizada com a barra do Windows escondida cobre a tela, mas tem barra de título (como em `win_app/jogo.rs`)
        tela_cheia: janelas.iter().any(|j| !j.barra_de_titulo && covers_monitor(&j.rect, &mon)),
        ..Default::default()
    }
}

struct Busca<'a> {
    monitores: &'a [(isize, RECT)],
    frente: HWND,
    achadas: Vec<Janela>,
}

unsafe extern "system" fn cada(h: HWND, lp: LPARAM) -> BOOL {
    let b = &mut *(lp.0 as *mut Busca);
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    // TRANSPARENT: sobreposições que deixam o clique passar cobrem a tela sem esconder nada
    if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0) != 0 {
        return true.into();
    }
    let mut oculta = 0u32;
    let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut oculta as *mut u32 as *mut _, 4);
    let mut rect = RECT::default();
    if oculta != 0 || GetWindowRect(h, &mut rect).is_err() {
        return true.into();
    }
    let (maximizada, foco) = (IsZoomed(h).as_bool(), h == b.frente);
    // as que não mudam nada saem antes da consulta cara ao processo
    if !maximizada && !foco && !b.monitores.iter().any(|(_, m)| covers_monitor(&rect, m)) {
        return true.into();
    }
    let mut classe = [0u16; 32];
    let n = GetClassNameW(h, &mut classe);
    if ["Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd"].contains(&String::from_utf16_lossy(&classe[..n.max(0) as usize]).as_str()) {
        return true.into();
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    if !crate::audio::e_da_ilhota(pid) {
        let barra_de_titulo = GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        b.achadas.push(Janela { rect, maximizada, barra_de_titulo, foco });
    }
    true.into()
}

/// A situação de cada monitor (`HMONITOR`, área), na mesma ordem. `com_audio`: só vale a pena
/// olhar o som se a regra de áudio não for "continuar"; quem chama já iniciou o COM.
/// `tela_apagada` sai sempre `false`: só se sabe por mensagem, o motor completa.
pub fn observar(monitores: &[(isize, RECT)], com_audio: bool) -> Vec<Situacao> {
    let mut b = Busca { monitores, frente: unsafe { GetForegroundWindow() }, achadas: Vec::new() };
    unsafe {
        let _ = EnumWindows(Some(cada), LPARAM(&mut b as *mut Busca as isize));
    }
    let audio = com_audio && crate::audio::outro_app_tocando();
    let bateria = crate::stats::na_bateria();
    monitores.iter().map(|&m| Situacao { audio, bateria, ..situacao_de(&b.achadas, m) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MON1: (isize, RECT) = (1, RECT { left: 0, top: 0, right: 1920, bottom: 1080 });
    const MON2: (isize, RECT) = (2, RECT { left: 1920, top: 0, right: 3840, bottom: 1080 });

    #[test]
    fn padroes_da_spec() {
        use Acao::*;
        let r = Regras::default();
        assert_eq!((r.foco, r.maximizado, r.tela_cheia, r.audio, r.tela_apagada, r.bateria), (Continuar, Pausar, Pausar, Continuar, Parar, Pausar));
    }

    #[test]
    fn vence_a_que_gasta_menos() {
        let r = Regras { bateria: Acao::Parar, ..Default::default() };
        assert_eq!(decidir(&r, &Situacao { maximizado: true, bateria: true, ..Default::default() }), Acao::Parar);
    }

    #[test]
    fn nada_acontece_continua() {
        assert_eq!(decidir(&Regras::default(), &Situacao::default()), Acao::Continuar);
    }

    #[test]
    fn maximizada_so_vale_no_monitor_dela() {
        // maximizada no monitor 1: a borda invisível passa 8 px para o 2
        let j = [Janela { rect: RECT { left: -8, top: -8, right: 1928, bottom: 1048 }, maximizada: true, barra_de_titulo: true, foco: true }];
        let (a, b) = (situacao_de(&j, MON1), situacao_de(&j, MON2));
        assert!(a.maximizado && !a.tela_cheia);
        assert!(!b.maximizado && !b.tela_cheia);
        assert!(a.foco && b.foco, "foco vale para todos os monitores");
        let cheia = [Janela { rect: MON2.1, maximizada: false, barra_de_titulo: false, foco: false }];
        assert!(situacao_de(&cheia, MON2).tela_cheia && !situacao_de(&cheia, MON1).tela_cheia);
    }

    #[test]
    fn maximizada_com_barra_escondida_nao_e_tela_cheia() {
        let de = |barra_de_titulo| situacao_de(&[Janela { rect: RECT { left: -8, top: -8, right: 1928, bottom: 1088 }, maximizada: true, barra_de_titulo, foco: false }], MON1);
        assert!(de(true).maximizado && !de(true).tela_cheia);
        assert!(de(false).tela_cheia);
    }

    #[test]
    #[ignore = "olha as janelas e o som de verdade (só leitura)"]
    fn observar_ao_vivo() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        for com_audio in [false, true] {
            let inicio = std::time::Instant::now();
            let mut s = Vec::new();
            for _ in 0..20 {
                s = observar(&[MON1, MON2], com_audio);
            }
            assert_eq!(s.len(), 2);
            println!("com_audio={com_audio}: {:?} por chamada, {s:?}", inicio.elapsed() / 20);
        }
    }
}
