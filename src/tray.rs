//! Ícone na bandeja com menu: editar configuração, recarregar, sair.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::*;

pub const WM_TRAY: u32 = WM_APP + 2;
pub const CMD_EDIT: usize = 10;
pub const CMD_FOLDER: usize = 11;
pub const CMD_RELOAD: usize = 12;
pub const CMD_QUIT: usize = 13;
pub const CMD_CAL_CONNECT: usize = 14;
pub const CMD_CAL_DISCONNECT: usize = 15;
pub const CMD_SETTINGS: usize = 16;
pub const CMD_EXPLORER: usize = 17;
pub const CMD_UPDATE: usize = 18;
pub const CMD_CHECK_UPDATE: usize = 19;
pub const CMD_PROFILE_NORMAL: usize = 20;
pub const CMD_PROFILE_WORK: usize = 21;
pub const CMD_PROFILE_GAME: usize = 22;
pub const CMD_CAPTURE: usize = 23;
pub const CMD_CONNECTIONS: usize = 24;
pub const CMD_PAPEIS: usize = 25;

thread_local! {
    static ICON: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

/// Ícone da Ilhota no tamanho da bandeja (criado uma vez).
pub fn icon() -> HICON {
    ICON.with(|c| {
        if c.get() == 0 {
            let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16);
            let h = crate::icon::hicon(size).unwrap_or_else(|| unsafe { LoadIconW(None, IDI_APPLICATION).unwrap_or_default() });
            c.set(h.0 as isize);
        }
        HICON(c.get() as _)
    })
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon(),
        ..Default::default()
    };
    for (i, ch) in "Ilhota".encode_utf16().enumerate() {
        nid.szTip[i] = ch;
    }
    nid
}

pub fn add(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_ADD, &data(hwnd));
    }
}

pub fn remove(hwnd: HWND) {
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
    }
}

/// Mostra o menu e devolve o comando escolhido (0 = nenhum).
/// `update`: `None` = sem atualizador (cópia de desenvolvimento); `Some(None)` =
/// procurar; `Some(Some(v))` = versão v baixada.
pub fn menu(hwnd: HWND, calendar_connected: bool, update: Option<Option<&str>>, profile: &str) -> usize {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return 0 };
        let item = |id: usize, text: PCWSTR| {
            let _ = AppendMenuW(m, MF_STRING, id, text);
        };
        item(CMD_EXPLORER, w!("Explorador de arquivos"));
        item(CMD_CONNECTIONS, w!("Conexões…"));
        item(CMD_PAPEIS, w!("Papéis de parede…"));
        item(CMD_SETTINGS, w!("Configurações…"));
        item(CMD_EDIT, w!("Editar arquivo de configuração"));
        item(CMD_FOLDER, w!("Abrir pasta da configuração"));
        item(CMD_RELOAD, w!("Recarregar"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        for (id, key, text) in [(CMD_PROFILE_NORMAL, "normal", w!("Perfil Normal")), (CMD_PROFILE_WORK, "trabalho", w!("Perfil Trabalho")), (CMD_PROFILE_GAME, "jogo", w!("Perfil Jogo"))] {
            let flags = if profile == key { MF_STRING | MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(m, flags, id, text);
        }
        item(CMD_CAPTURE, w!("Capturar a tela"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        if calendar_connected {
            item(CMD_CAL_DISCONNECT, w!("Desconectar Google Agenda"));
        } else {
            item(CMD_CAL_CONNECT, w!("Conectar Google Agenda"));
        }
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        match update {
            Some(Some(v)) => item(CMD_UPDATE, PCWSTR(windows::core::HSTRING::from(format!("Atualizar para a versão {v}")).as_ptr())),
            Some(None) => item(CMD_CHECK_UPDATE, w!("Procurar atualização")),
            None => {}
        }
        item(CMD_QUIT, w!("Sair"));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, 0, hwnd, None);
        let _ = DestroyMenu(m);
        cmd.0 as usize
    }
}
