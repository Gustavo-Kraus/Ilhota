//! Modo askpass: o `ssh.exe` chama `ilhota.exe "<pergunta>"` e lê a resposta da saída padrão.
//! A resposta (senha, frase) nunca é logada.

use std::path::Path;

#[derive(Debug, PartialEq)]
pub enum Pergunta {
    Senha,
    Frase,
    ChaveServidor,
    Outra,
}

pub fn classificar(p: &str) -> Pergunta {
    let m = p.to_lowercase();
    // chave de servidor primeiro: o nome do host pode conter "password"/"senha"
    if m.contains("yes") && m.contains("no") && (m.contains("fingerprint") || m.contains("continue connecting")) {
        Pergunta::ChaveServidor
    } else if m.contains("passphrase") {
        Pergunta::Frase
    } else if m.contains("password") || m.contains("senha") {
        Pergunta::Senha
    } else {
        Pergunta::Outra
    }
}

/// Incrementa e devolve o contador de tentativas do token; limpa contadores com mais de 1 dia.
pub fn tentativa(token: &str, dir: &Path) -> u32 {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let nome = e.file_name().to_string_lossy().into_owned();
            if nome.starts_with("ilhota-ssh-") && nome.ends_with(".n") {
                let velho = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .map_or(false, |d| d.as_secs() > 86_400);
                if velho {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
    }
    let arq = dir.join(format!("ilhota-ssh-{token}.n"));
    let n = std::fs::read_to_string(&arq).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0) + 1;
    let _ = std::fs::write(&arq, n.to_string());
    n
}

pub fn resposta(
    p: Pergunta,
    n: u32,
    segredo: Option<&str>,
    perguntar: &dyn Fn(Pergunta, &str) -> Option<String>,
    prompt: &str,
) -> Option<String> {
    match p {
        Pergunta::Senha | Pergunta::Frase => if n == 1 { segredo.map(str::to_string) } else { None },
        Pergunta::ChaveServidor | Pergunta::Outra => perguntar(p, prompt),
    }
}

/// `SHA256:...` do texto do OpenSSH, sem o ponto final.
fn impressao(prompt: &str) -> Option<&str> {
    let i = prompt.find("SHA256:")?;
    let r = &prompt[i..];
    let f = r.find(char::is_whitespace).unwrap_or(r.len());
    Some(r[..f].trim_end_matches('.'))
}

/// `host (ip)` da linha "The authenticity of host '...'".
fn host_do_prompt(prompt: &str) -> Option<&str> {
    let i = prompt.find("host '")? + 6;
    let r = &prompt[i..];
    Some(&r[..r.find('\'')?])
}

/// Só Senha/Frase gastam tentativa; as outras perguntas não mexem no contador.
pub fn responder(
    prompt: &str,
    token: &str,
    dir: &Path,
    segredo: &dyn Fn() -> Option<String>,
    perguntar: &dyn Fn(Pergunta, &str) -> Option<String>,
) -> Option<String> {
    let p = classificar(prompt);
    let (n, seg) = if matches!(p, Pergunta::Senha | Pergunta::Frase) {
        let n = tentativa(token, dir);
        (n, if n == 1 { segredo() } else { None })
    } else {
        (0, None)
    };
    resposta(p, n, seg.as_deref(), perguntar, prompt)
}

pub fn rodar(prompt: &str) -> i32 {
    use std::io::Write;
    let id = std::env::var("ILHOTA_SSH_ID").unwrap_or_default();
    let token = std::env::var("ILHOTA_SSH_TOKEN").unwrap_or_default();
    #[cfg(windows)]
    let segredo = || {
        use super::Cofre;
        super::WinCofre.ler(&id)
    };
    #[cfg(not(windows))]
    let segredo = || -> Option<String> { None };
    let host_conexao = super::carregar().into_iter().find(|c| c.id == id).map(|c| c.host);
    let perguntar = |p: Pergunta, prompt: &str| -> Option<String> {
        if let Ok(r) = std::env::var("ILHOTA_SSH_TESTE_RESPOSTA") {
            return Some(r);
        }
        #[cfg(windows)]
        {
            if p == Pergunta::ChaveServidor {
                let host = host_do_prompt(prompt).map(str::to_string).or_else(|| host_conexao.clone()).unwrap_or_default();
                let msg = format!(
                    "Primeira conexão com {host}.\nImpressão digital: {}.\nConfiar e conectar?",
                    impressao(prompt).unwrap_or("(não informada)")
                );
                return if win::sim_nao(&msg) { Some("yes".into()) } else { Some("no".into()) };
            }
            win::pedir_texto(prompt)
        }
        #[cfg(not(windows))]
        {
            let _ = (p, prompt, &host_conexao);
            None
        }
    };
    match responder(prompt, &token, &std::env::temp_dir(), &segredo, &perguntar) {
        Some(s) => {
            let mut o = std::io::stdout();
            if let Err(e) = o.write_all(s.as_bytes()).and_then(|_| o.write_all(b"
")).and_then(|_| o.flush()) {
                crate::log(&format!("askpass: falha ao escrever na saída padrão ({e})"));
                return 1;
            }
            0
        }
        None => 1,
    }
}

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{GetStockObject, DEFAULT_GUI_FONT, HBRUSH, COLOR_BTNFACE};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    pub fn sim_nao(msg: &str) -> bool {
        unsafe {
            MessageBoxW(
                None,
                &HSTRING::from(msg),
                w!("Ilhota - chave do servidor"),
                MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2 | MB_SETFOREGROUND | MB_TOPMOST,
            ) == IDYES
        }
    }

    thread_local! {
        static RES: RefCell<Option<String>> = const { RefCell::new(None) };
    }
    const ID_EDIT: i32 = 100;

    unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match m {
            WM_COMMAND => match (wp.0 & 0xffff) as i32 {
                1 => {
                    if let Ok(ed) = GetDlgItem(h, ID_EDIT) {
                        let mut b = vec![0u16; GetWindowTextLengthW(ed) as usize + 1];
                        let n = GetWindowTextW(ed, &mut b) as usize;
                        RES.with(|r| *r.borrow_mut() = Some(String::from_utf16_lossy(&b[..n])));
                    }
                    let _ = DestroyWindow(h);
                    LRESULT(0)
                }
                2 => {
                    let _ = DestroyWindow(h);
                    LRESULT(0)
                }
                _ => DefWindowProcW(h, m, wp, lp),
            },
            WM_CLOSE => {
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }

    /// Janelinha modal com o prompt, um campo de texto (sem máscara), OK e Cancelar.
    pub fn pedir_texto(prompt: &str) -> Option<String> {
        RES.with(|r| *r.borrow_mut() = None);
        unsafe {
            let hi: HINSTANCE = GetModuleHandleW(None).ok()?.into();
            let classe = w!("IlhotaAskpass");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(proc_),
                hInstance: hi,
                lpszClassName: classe,
                hCursor: LoadCursorW(None, IDC_ARROW).ok()?,
                hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as _),
                ..Default::default()
            };
            RegisterClassW(&wc);
            let h = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_DLGMODALFRAME,
                classe,
                w!("Ilhota - SSH"),
                WS_CAPTION | WS_SYSMENU | WS_POPUP | WS_VISIBLE,
                300, 250, 460, 190,
                None, None, hi, None,
            )
            .ok()?;
            let filho = |cls: PCWSTR, txt: &HSTRING, estilo: WINDOW_STYLE, x, y, ww, hh, id: i32| {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0), cls, txt, WS_CHILD | WS_VISIBLE | estilo,
                    x, y, ww, hh, h, HMENU(id as isize as _), hi, None,
                )
            };
            let fonte = GetStockObject(DEFAULT_GUI_FONT);
            let txt = HSTRING::from(prompt.trim());
            let vazio = HSTRING::new();
            let ctrls = [
                filho(w!("STATIC"), &txt, WINDOW_STYLE(0), 12, 10, 425, 60, 99),
                filho(w!("EDIT"), &vazio, WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32), 12, 78, 425, 24, ID_EDIT),
                filho(w!("BUTTON"), &HSTRING::from("OK"), WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32), 270, 112, 80, 26, 1),
                filho(w!("BUTTON"), &HSTRING::from("Cancelar"), WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32), 357, 112, 80, 26, 2),
            ];
            for c in ctrls.iter().flatten() {
                SendMessageW(*c, WM_SETFONT, WPARAM(fonte.0 as usize), LPARAM(1));
            }
            let _ = SetForegroundWindow(h);
            if let Ok(ed) = GetDlgItem(h, ID_EDIT) {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(ed);
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if !IsDialogMessageW(h, &msg).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        RES.with(|r| r.borrow_mut().take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifica() {
        assert_eq!(classificar("fafa@14.141.0.10's password: "), Pergunta::Senha);
        assert_eq!(classificar("Enter passphrase for key 'C:\\x\\id_rsa': "), Pergunta::Frase);
        let real = "The authenticity of host 'github.com (140.82.121.4)' can't be established.\r\nED25519 key fingerprint is SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU.\r\nThis key is not known by any other names.\r\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(classificar(real), Pergunta::ChaveServidor);
        assert_eq!(classificar("Please type 'yes', 'no' or the fingerprint: "), Pergunta::ChaveServidor);
        assert_eq!(classificar("Verification code: "), Pergunta::Outra);
        assert_eq!(impressao(real), Some("SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU"));
        assert_eq!(host_do_prompt(real), Some("github.com (140.82.121.4)"));
    }

    fn nada(_: Pergunta, _: &str) -> Option<String> {
        None
    }

    #[test]
    fn senha_so_uma_vez() {
        assert_eq!(resposta(Pergunta::Senha, 1, Some("x"), &nada, ""), Some("x".into()));
        assert_eq!(resposta(Pergunta::Senha, 2, Some("x"), &nada, ""), None);
        assert_eq!(resposta(Pergunta::Frase, 1, None, &nada, ""), None);
    }

    #[test]
    fn chave_servidor_nunca_sozinha() {
        assert_eq!(resposta(Pergunta::ChaveServidor, 1, Some("x"), &nada, ""), None);
    }

    #[test]
    fn senha_especial_intacta() {
        let s = "p@%!&\"ç🙂 x";
        assert_eq!(resposta(Pergunta::Senha, 1, Some(s), &nada, "").as_deref(), Some(s));
    }

    #[test]
    fn chave_depois_senha() {
        let tmp = std::env::temp_dir().join(format!("ilhota-askpass-f-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let sim = |_: Pergunta, _: &str| Some("yes".to_string());
        let seg = || Some("segredo".to_string());
        let chave = "Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(responder(chave, "tf", &tmp, &seg, &sim), Some("yes".into()));
        assert_eq!(responder("u@h's password: ", "tf", &tmp, &seg, &sim), Some("segredo".into()));
        assert_eq!(responder("u@h's password: ", "tf", &tmp, &seg, &sim), None);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn host_com_password_no_nome_e_chave() {
        let p = "The authenticity of host 'password.example.com (1.2.3.4)' can't be established. Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(classificar(p), Pergunta::ChaveServidor);
    }

    #[test]
    fn contador() {
        let tmp = std::env::temp_dir().join(format!("ilhota-askpass-t-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        assert_eq!(tentativa("t1", &tmp), 1);
        assert_eq!(tentativa("t1", &tmp), 2);
        assert_eq!(tentativa("t2", &tmp), 1);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
