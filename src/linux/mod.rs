//! O que muda no Linux (KDE Plasma / Wayland).
//!
//! A ilha é o mesmo app do Windows (`win_app.rs`) numa superfície `layer-shell` (`ilha.rs`),
//! desenhada com o mesmo `ui::draw` via tiny-skia. As janelas (explorador, dock, páginas…)
//! usam o kit de `janelas.rs`. O resto daqui conversa com o sistema: D-Bus, PipeWire, /proc.

pub mod atalhos;
pub mod bandeja;
pub mod capturas;
pub mod clip;
pub mod energia;
pub mod fps;
pub mod ilha;
pub mod inotify;
pub mod install;
pub mod janelas;
pub mod menu;
pub mod mpris;
pub mod ocr;
pub mod pastas;
pub mod pergunta;
pub mod plasma;
pub mod ponte;
pub mod privacidade;
pub mod programas;
pub mod quadros;
pub mod segredos;
pub mod som;
pub mod stats;
pub mod terminal;
pub mod w32;

pub fn main() {
    // As telas do lançador e as sombras têm uns 4 MB cada. Sem isto a glibc passa a guardá-las
    // no meio da memória miúda depois do primeiro uso, e ela não encolhe mais (até 40 MB a mais).
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 1 << 20);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 1 << 20);
    }
    let args: Vec<String> = std::env::args().collect();
    match crate::inicio::comandos(&args) {
        Ok(true) => return,
        Ok(false) => {}
        Err(e) => {
            eprintln!("Ilhota: {e}");
            std::process::exit(1);
        }
    }
    // janelas avulsas, sem a ilha
    let cor = || crate::ui::Theme::from(&crate::config::load().0).accent;
    match args.get(1).map(|s| s.as_str()) {
        Some("--conexoes") => {
            crate::conexoes::janela::abrir(cor());
            return janelas::esperar();
        }
        Some("--remoto") => return crate::conexoes::conectar::rodar_pc(args.get(2).map_or("", |s| s.as_str())),
        Some("--explorer") => {
            let pasta = args.get(2).map(|p| std::path::absolute(p).unwrap_or_else(|_| p.into())).or_else(|| std::env::var_os("HOME").map(Into::into)).unwrap_or_else(|| "/".into());
            crate::explorer::set_defaults(true, cor());
            crate::explorer::open_at(cor(), &pasta, None);
            return janelas::esperar();
        }
        Some("--tarefas") => return crate::tarefas::janela::rodar(),
        Some("--paginas") => {
            crate::paginas::janela::abrir(crate::paginas::cores::Pal::do_config(&crate::config::load().0));
            return janelas::esperar();
        }
        Some("--dock") => return crate::dock_win::sozinha(crate::config::load().0),
        Some("--icones") => {
            if let Err(e) = icones(args.get(2).map(|s| s.as_str()).unwrap_or("icones.png")) {
                eprintln!("{e}");
            }
            return;
        }
        Some("--install") => {
            if let Err(e) = install::install() {
                eprintln!("Ilhota: não deu para instalar: {e}");
                std::process::exit(1);
            }
            return;
        }
        Some("--uninstall") => return install::uninstall(),
        _ => {}
    }
    if !install::claim_single_instance() {
        if crate::queda::reaberta() {
            crate::log("QUEDA: a Ilhota velha não saiu; não reabri");
        }
        eprintln!("Ilhota já está aberta.");
        return;
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        eprintln!("Ilhota: não achei o Wayland. Rode dentro de uma sessão Plasma (Wayland).");
        std::process::exit(1);
    }
    crate::queda::marcar_ilha();
    install::sinais();
    ilha::rodar();
    crate::queda::saindo();
}

/// `--icones arquivo.png`: todos os ícones numa folha, para conferir o desenho.
pub fn icones(arquivo: &str) -> Result<(), String> {
    use crate::render::{Align, Rect, Renderer};
    let todos: Vec<char> = (0xE700..=0xF7FFu32).filter_map(char::from_u32).filter(|c| crate::icones::svg(*c).is_some()).collect();
    let (c, col) = (76.0, 14);
    let mut r = Renderer::new((c * col as f32) as i32, (c * todos.len().div_ceil(col) as f32) as i32, 1.0, "")?;
    r.fill([0.1, 0.1, 0.12, 1.0]);
    for (i, g) in todos.iter().enumerate() {
        let q = Rect::new((i % col) as f32 * c, (i / col) as f32 * c, c, c);
        r.icon(*g, Rect::new(q.x, q.y + 4.0, 50.0, 48.0), 32.0, [1.0; 4]);
        r.icon(*g, Rect::new(q.x + 48.0, q.y + 4.0, 20.0, 48.0), 13.0, [1.0; 4]);
        r.text(&format!("{:X}", *g as u32), Rect::new(q.x, q.y + 54.0, c, 16.0), 10.0, [0.6, 0.6, 0.6, 1.0], Align::Center, false);
    }
    r.save_png(arquivo)
}
