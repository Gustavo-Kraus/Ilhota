#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![cfg_attr(not(windows), allow(dead_code, unused_imports, unused_variables, unused_mut))]
//! Ilhota — notch / ilha dinâmica leve para Windows e Linux (KDE Plasma).
//!
//! Os módulos comuns (desenho da ilha, rostinho, atividades, lançador, celular...)
//! servem aos dois; o app do Windows está em `win_app.rs` e o do Linux em `linux/`.
//!
//! Regra de ouro do consumo: nada de loop de render. A janela só redesenha quando
//! um evento muda o estado; os timers de animação existem só enquanto algo se move.

mod activity;
mod api;
mod claude;
mod bateria;
mod battery;
mod compose;
mod confete;
mod config;
mod conexoes;
mod countdown;
mod discord;
mod extensoes;
mod dock;
mod ask;
mod face;
mod football;
mod quotes;
mod queda;
mod home;
mod gcal;
mod cputemp;
mod gputemp;
mod http;
#[cfg(target_os = "linux")]
mod icones;
mod launcher;
mod launcher_painel;
mod launcher_sys;
mod lyrics;
mod media;
mod netspeed;
mod notes;
mod obs;
mod phone;
mod remoto;
mod ping;
#[allow(dead_code)]
mod platform;
mod render;
mod settings;
mod tema;
mod tour;
mod stats;
mod tarefas;
mod sys;
mod ui;
mod update;
mod weather;

mod paginas;
mod games;
mod github;
mod icon;
mod layouts;
mod saidas;
mod shelf;
mod spotify;
mod transfer;
mod explorer;

#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod corsair;
#[cfg(windows)]
mod dock_win;
#[cfg(target_os = "linux")]
#[path = "dock_linux/mod.rs"]
mod dock_win;
#[cfg(windows)]
mod fps;
#[cfg(windows)]
mod frames;
#[cfg(windows)]
mod papel;
#[cfg(windows)]
mod install;
#[cfg(windows)]
mod ocr;
#[cfg(windows)]
mod privacy;
#[cfg(windows)]
mod tray;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux::{bandeja as tray, capturas as capture, fps, install, ocr, privacidade as privacy, quadros as frames, som as audio};

include!("win_app.rs");

#[cfg(target_os = "linux")]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if queda::comecar(&args) {
        return;
    }
    // askpass do ssh: a saída padrão é o cano por onde a resposta volta
    if std::env::var_os("ILHOTA_SSH_ID").is_some() && args.len() == 2 {
        std::process::exit(conexoes::askpass::rodar(&args[1]));
    }
    linux::main();
}

/// Registro simples em ilhota.log na pasta da configuração (a versão final não tem console).
pub(crate) fn log(msg: &str) {
    log_arquivo(msg);
    eprintln!("{msg}");
}

/// Só a linha no arquivo, sem console (o gancho de queda não pode entrar em pânico no `eprintln!`).
pub(crate) fn log_arquivo(msg: &str) {
    use std::io::Write;
    let t = platform::local_time();
    let path = config::dir().join("ilhota.log");
    // não deixa crescer sem limite
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 512 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{:02}/{:02} {:02}:{:02}:{:02}  {msg}", t.wDay, t.wMonth, t.wHour, t.wMinute, t.wSecond);
    }
}

/// Digitação num campo simples: backspace, Ctrl+V e caracteres.
fn edit_char(text: &mut String, caret: &mut usize, ch: u32) {
    // emoji chega no WM_CHAR em duas metades (UTF-16): guarda a alta até a baixa chegar
    thread_local!(static ALTA: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) });
    let ch = match ch {
        0xD800..=0xDBFF => return ALTA.set(Some(ch)),
        0xDC00..=0xDFFF => match ALTA.take() {
            Some(h) => 0x10000 + ((h - 0xD800) << 10) + (ch - 0xDC00),
            None => return,
        },
        c => {
            ALTA.set(None);
            c
        }
    };
    let mut v: Vec<char> = text.chars().collect();
    match ch {
        0x08 => {
            if *caret > 0 {
                v.remove(*caret - 1);
                *caret -= 1;
            }
        }
        0x16 => {
            if let Some(p) = clipboard_text() {
                for c in p.chars().filter(|c| !c.is_control()) {
                    if v.len() >= 300 {
                        break;
                    }
                    v.insert(*caret, c);
                    *caret += 1;
                }
            }
        }
        c if c >= 0x20 => {
            if let Some(c) = char::from_u32(c) {
                if v.len() < 300 {
                    v.insert(*caret, c);
                    *caret += 1;
                }
            }
        }
        _ => {}
    }
    *text = v.into_iter().collect();
}

#[cfg(target_os = "linux")]
fn clipboard_text() -> Option<String> {
    linux::clip::texto()
}

/// Falso se não deu.
#[cfg(target_os = "linux")]
fn set_clipboard(text: &str) -> bool {
    linux::clip::copiar(text)
}

#[cfg(test)]
mod testes_digitacao {
    #[test]
    fn emoji_em_duas_metades() {
        let (mut t, mut c) = (String::from("oi"), 2);
        super::edit_char(&mut t, &mut c, 0xD83D);
        super::edit_char(&mut t, &mut c, 0xDE00);
        assert_eq!((t.as_str(), c), ("oi😀", 3));
        super::edit_char(&mut t, &mut c, 0xDE00); // metade baixa solta: ignora
        assert_eq!(t, "oi😀");
    }
}
