//! Teclado e mouse do visitante → Windows (`SendInput`). As teclas vêm pela posição física (evdev).

use std::collections::BTreeSet;

use windows::Win32::UI::Input::KeyboardAndMouse::*;

use crate::remoto::mensagens::Item;

/// Código do evdev → (scancode, estendida).
fn scan(t: u16) -> Option<(u16, bool)> {
    Some(match t {
        // o evdev copiou os números do teclado do PC até o F12
        1..=83 | 86..=88 => (t, false),
        89 => (0x73, false),  // "/ ?" do ABNT2
        92 => (0x79, false),
        93 => (0x70, false),
        94 => (0x7B, false),
        96 => (0x1C, true),   // Enter do numérico
        97 => (0x1D, true),   // Ctrl direito
        98 => (0x35, true),   // / do numérico
        99 => (0x37, true),   // Print Screen
        100 => (0x38, true),  // AltGr
        102 => (0x47, true),
        103 => (0x48, true),
        104 => (0x49, true),
        105 => (0x4B, true),
        106 => (0x4D, true),
        107 => (0x4F, true),
        108 => (0x50, true),
        109 => (0x51, true),
        110 => (0x52, true),
        111 => (0x53, true),
        113 => (0x20, true),
        114 => (0x2E, true),
        115 => (0x30, true),
        117 => (0x59, false),
        121 => (0x7E, false), // "." do numérico do ABNT2
        124 => (0x7D, false),
        125 => (0x5B, true),
        126 => (0x5C, true),
        127 => (0x5D, true),
        163 => (0x19, true),
        164 => (0x22, true),
        165 => (0x10, true),
        166 => (0x24, true),
        183..=193 => (t - 183 + 0x64, false), // F13 a F23
        194 => (0x76, false),
        _ => return None,
    })
}

const PAUSE: u16 = 119;

fn tecla(t: u16, desce: bool) -> Option<INPUT> {
    let solta = if desce { KEYBD_EVENT_FLAGS(0) } else { KEYEVENTF_KEYUP };
    let ki = if t == PAUSE {
        // o scancode dela é uma sequência; pela tecla virtual vai inteira
        KEYBDINPUT { wVk: VK_PAUSE, dwFlags: solta, ..Default::default() }
    } else {
        let (s, e) = scan(t)?;
        KEYBDINPUT { wScan: s, dwFlags: solta | KEYEVENTF_SCANCODE | if e { KEYEVENTF_EXTENDEDKEY } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() }
    };
    Some(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } })
}

fn mouse(dx: i32, dy: i32, dados: i32, f: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: dados as u32, dwFlags: f, ..Default::default() } } }
}

fn botao(b: u16, desce: bool) -> Option<INPUT> {
    let (d, s, x) = match b {
        0x110 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
        0x111 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
        0x112 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        0x113 | 0x116 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
        0x114 | 0x115 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
        _ => return None,
    };
    Some(mouse(0, 0, x, if desce { d } else { s }))
}

/// Guarda o que está apertado, para soltar tudo quando a sessão acabar.
#[derive(Default)]
pub struct Entrada {
    teclas: BTreeSet<u16>,
    botoes: BTreeSet<u16>,
}

impl Entrada {
    fn traduzir(&mut self, i: &Item) -> Vec<INPUT> {
        let marca = |c: &mut BTreeSet<u16>, x: u16, desce: bool| {
            if desce { c.insert(x) } else { c.remove(&x) };
        };
        match *i {
            Item::Mouse(x, y) => vec![mouse(x.into(), y.into(), 0, MOUSEEVENTF_MOVE)],
            Item::Ponto(x, y) => vec![mouse(x.into(), y.into(), 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE)],
            Item::Roda(x, y) => {
                let mut v = Vec::new();
                if y != 0 {
                    // no Linux, para baixo é positivo
                    v.push(mouse(0, 0, -i32::from(y), MOUSEEVENTF_WHEEL));
                }
                if x != 0 {
                    v.push(mouse(0, 0, x.into(), MOUSEEVENTF_HWHEEL));
                }
                v
            }
            Item::Botao(b, d) => botao(b, d).inspect(|_| marca(&mut self.botoes, b, d)).into_iter().collect(),
            Item::Tecla(t, d) => tecla(t, d).inspect(|_| marca(&mut self.teclas, t, d)).into_iter().collect(),
            // shortcut: controle de jogo fica de fora; o SendInput não imita um, precisa de um driver
            Item::Jogo { .. } | Item::Controle(_) => Vec::new(),
        }
    }

    fn soltura(&mut self) -> Vec<INPUT> {
        let t = std::mem::take(&mut self.teclas).into_iter().filter_map(|t| tecla(t, false));
        t.chain(std::mem::take(&mut self.botoes).into_iter().filter_map(|b| botao(b, false))).collect()
    }

    pub fn fazer(&mut self, i: &Item) {
        enviar(&self.traduzir(i));
    }

    pub fn soltar(&mut self) {
        enviar(&self.soltura());
    }
}

fn enviar(v: &[INPUT]) {
    if !v.is_empty() {
        unsafe { SendInput(v, size_of::<INPUT>() as i32) };
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn k(i: &INPUT) -> (u16, bool, bool) {
        let k = unsafe { i.Anonymous.ki };
        (k.wScan, k.dwFlags.contains(KEYEVENTF_EXTENDEDKEY), k.dwFlags.contains(KEYEVENTF_KEYUP))
    }

    #[test]
    fn teclas_pela_posicao() {
        for (e, s, x) in [(1, 1, false), (30, 0x1E, false), (57, 0x39, false), (86, 0x56, false), (88, 0x58, false), (89, 0x73, false), (100, 0x38, true), (103, 0x48, true), (111, 0x53, true), (125, 0x5B, true), (183, 0x64, false)] {
            assert_eq!(scan(e), Some((s, x)), "{e}");
        }
        assert_eq!((scan(0), scan(240), scan(u16::MAX)), (None, None, None));
    }

    #[test]
    fn solta_tudo_no_fim() {
        let mut e = Entrada::default();
        for i in [Item::Tecla(30, true), Item::Tecla(100, true), Item::Tecla(100, true), Item::Tecla(30, false), Item::Botao(0x110, true)] {
            assert_eq!(e.traduzir(&i).len(), 1);
        }
        let v = e.soltura();
        assert_eq!(v.len(), 2);
        assert_eq!(k(&v[0]), (0x38, true, true));
        assert_eq!(unsafe { v[1].Anonymous.mi.dwFlags }, MOUSEEVENTF_LEFTUP);
        assert!(e.soltura().is_empty());
    }

    #[test]
    fn roda_invertida_na_vertical() {
        let v = Entrada::default().traduzir(&Item::Roda(120, 120));
        let d = |i: &INPUT| unsafe { i.Anonymous.mi.mouseData } as i32;
        assert_eq!((d(&v[0]), d(&v[1])), (-120, 120));
    }
}
