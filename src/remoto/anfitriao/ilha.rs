//! Lado da ilha: abre, vigia e fecha o processo `--anfitriao` e guarda o que ele avisa.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{aparelhos, arquivo, Aviso, Pedido};
use crate::papel::guarda::{depois_da_queda, matar, no_job};

/// Para a ilha. `wParam`: 0 = há avisos na fila; 1 = abrir o menu de aparelhos.
pub const WM_REMOTO: u32 = WM_APP + 81;

struct Ilha {
    filho: Option<(Child, ChildStdin)>,
    ligado: bool,
    vendo: Option<String>,
    fila: VecDeque<Aviso>,
    quedas: Vec<u64>,
    hwnd: isize,
}

static ILHA: Mutex<Ilha> = Mutex::new(Ilha { filho: None, ligado: false, vendo: None, fila: VecDeque::new(), quedas: Vec::new(), hwnd: 0 });

fn ilha() -> MutexGuard<'static, Ilha> {
    ILHA.lock().unwrap_or_else(|e| e.into_inner())
}

/// Deixa o processo de acordo com a opção `remote_host`. Pode chamar à vontade.
pub fn aplicar(hwnd: isize, ligado: bool) {
    let mut g = ilha();
    g.hwnd = hwnd;
    if g.ligado == ligado {
        return;
    }
    g.ligado = ligado;
    g.quedas.clear();
    if ligado {
        abrir(&mut g);
    } else if let Some(f) = g.filho.take() {
        // a sessão acabou junto: sem aviso de queda
        g.vendo = None;
        drop(g);
        std::thread::spawn(move || fechar(f));
    }
}

/// Ao sair da ilha: espera pouco, e o job derruba o que sobrar.
pub fn encerrar() {
    let mut g = ilha();
    g.ligado = false;
    let f = g.filho.take();
    drop(g);
    if let Some(f) = f {
        fechar(f);
    }
}

/// Fechar a entrada é o pedido para sair (solta as teclas e avisa o visitante).
fn fechar((mut f, entrada): (Child, ChildStdin)) {
    drop(entrada);
    for _ in 0..20 {
        if !matches!(f.try_wait(), Ok(None)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    matar(&mut f);
}

fn abrir(g: &mut Ilha) {
    const SEM_JANELA: u32 = 0x0800_0000;
    let r = std::env::current_exe().and_then(|exe| Command::new(exe).arg("--anfitriao").creation_flags(SEM_JANELA).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn());
    let mut f = match r {
        Ok(f) => f,
        Err(e) => {
            g.fila.push_back(Aviso::Erro(format!("não abriu: {e}")));
            return acordar(g.hwnd, 0);
        }
    };
    no_job(&f);
    let (Some(entrada), Some(saida)) = (f.stdin.take(), f.stdout.take()) else { return matar(&mut f) };
    let pid = f.id();
    g.filho = Some((f, entrada));
    std::thread::spawn(move || {
        for l in BufReader::new(saida).lines().map_while(Result::ok) {
            if let Ok(a) = serde_json::from_str::<Aviso>(&l) {
                let mut g = ilha();
                match &a {
                    Aviso::Comecou(n) => g.vendo = Some(n.clone()),
                    Aviso::Acabou => g.vendo = None,
                    _ => {}
                }
                g.fila.push_back(a);
                acordar(g.hwnd, 0);
            }
        }
        acabou(pid);
    });
}

/// O processo saiu. Se não fomos nós, reabre uma vez por minuto (código 1 = ele mesmo desistiu).
fn acabou(pid: u32) {
    let mut g = ilha();
    if g.filho.as_ref().map(|f| f.0.id()) != Some(pid) {
        return;
    }
    let codigo = g.filho.take().and_then(|(mut f, _)| f.wait().ok()).and_then(|s| s.code());
    if g.vendo.take().is_some() {
        g.fila.push_back(Aviso::Acabou);
    }
    let agora = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() } / 1000;
    let (quedas, reabrir) = depois_da_queda(&g.quedas, agora);
    g.quedas = quedas;
    crate::log(&format!("remoto: o anfitrião saiu (código {codigo:?})"));
    if g.ligado && codigo != Some(1) {
        if reabrir {
            abrir(&mut g);
        } else {
            g.fila.push_back(Aviso::Erro("parou duas vezes em um minuto. Desligue e ligue de novo nas Configurações.".into()));
        }
    }
    acordar(g.hwnd, 0);
}

fn acordar(hwnd: isize, o_que: usize) {
    unsafe {
        let _ = PostMessageW(HWND(hwnd as _), WM_REMOTO, WPARAM(o_que), LPARAM(0));
    }
}

fn pedir(p: Pedido) -> bool {
    let mut g = ilha();
    let Some((_, e)) = &mut g.filho else { return false };
    writeln!(e, "{}", serde_json::to_string(&p).unwrap_or_default()).is_ok()
}

/// Pede um código novo; ele chega como `Aviso::Codigo`. `false` = o acesso não está ligado.
pub fn parear() -> bool {
    pedir(Pedido::Parear)
}

/// Quem está usando este PC agora.
pub fn vendo() -> Option<String> {
    ilha().vendo.clone()
}

/// Próximo aviso para mostrar: (título, texto). O código abre uma caixa própria, que fica na tela.
pub fn aviso() -> Option<(String, String)> {
    loop {
        let a = ilha().fila.pop_front()?;
        return Some(match a {
            Aviso::Codigo(c) => {
                std::thread::spawn(move || {
                    let t = format!("Código para parear:\n\n{c}\n\nDigite na Ilhota do outro computador. Vale por 2 minutos e uma vez só.\nQuem usar este código vai poder ver e controlar este PC.");
                    unsafe { MessageBoxW(None, &HSTRING::from(t), w!("Acesso remoto"), MB_OK | MB_ICONINFORMATION | MB_TOPMOST | MB_SETFOREGROUND) };
                });
                continue;
            }
            Aviso::Pareou(n) => ("Aparelho pareado".into(), format!("{n} já pode acessar este PC")),
            Aviso::Comecou(n) => ("Acesso remoto ligado".into(), format!("{n} está vendo e controlando este PC")),
            Aviso::Acabou => ("Acesso remoto encerrado".into(), "Ninguém está vendo este PC".into()),
            Aviso::Erro(e) => ("Acesso remoto".into(), e),
        });
    }
}

/// O botão das Configurações: o menu abre depois, fora do `&mut App`.
pub fn pedir_menu(hwnd: isize) {
    acordar(hwnd, 1);
}

/// Desconectar quem está vendo e remover aparelhos.
pub fn menu(hwnd: HWND) {
    let (l, vendo) = (aparelhos(&arquivo()), vendo());
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        if let Some(n) = &vendo {
            let _ = AppendMenuW(m, MF_STRING, 1, &HSTRING::from(format!("Desconectar {n}")));
            let _ = AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null());
        }
        if l.is_empty() {
            let _ = AppendMenuW(m, MF_STRING | MF_GRAYED, 0, w!("Nenhum aparelho pareado"));
        }
        for (i, a) in l.iter().enumerate() {
            let _ = AppendMenuW(m, MF_STRING, 2 + i, &HSTRING::from(format!("Remover {}…", a.nome.replace('&', "&&"))));
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // sem isto o menu não fecha ao clicar fora
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_LEFTBUTTON).0, pt.x, pt.y, hwnd, None).0 as usize;
        let _ = DestroyMenu(m);
        match cmd {
            0 => {}
            1 => drop(pedir(Pedido::Desconectar)),
            n => {
                let Some(a) = l.get(n - 2) else { return };
                let t = format!("Remover {}?\n\nEle não vai mais conseguir acessar este PC. Para voltar, precisa de um código novo.", a.nome);
                if MessageBoxW(None, &HSTRING::from(t), w!("Acesso remoto"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND) == IDYES {
                    if !pedir(Pedido::Esquecer(a.chave.clone())) {
                        let t = format!("{} não foi removido: o acesso remoto está desligado. Ligue nas Configurações e tente de novo.", a.nome);
                        MessageBoxW(None, &HSTRING::from(t), w!("Acesso remoto"), MB_OK | MB_ICONWARNING | MB_TOPMOST | MB_SETFOREGROUND);
                    }
                }
            }
        }
    }
}
