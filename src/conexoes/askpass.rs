//! Modo askpass: o `ssh.exe` chama `ilhota.exe "<pergunta>"` e lê a resposta da saída padrão.
//! A resposta (senha, frase) nunca é logada.

use super::Auth;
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
    // o token vem do ambiente: só alfanumérico, senão o nome do arquivo sairia da pasta.
    // Sem contador: 0 não entrega segredo, e a pergunta vai para o usuário.
    if token.is_empty() || token.len() > 64 || !token.chars().all(|c| c.is_ascii_alphanumeric()) {
        return 0;
    }
    let arq = dir.join(format!("ilhota-ssh-{token}.n"));
    // a varredura da pasta temporária só quando o contador é novo (não a cada pergunta de senha)
    if !arq.exists() {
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
    }
    let n = std::fs::read_to_string(&arq).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0) + 1;
    let _ = std::fs::write(&arq, n.to_string());
    n
}

/// O segredo do cofre só vale para a pergunta que combina com a autenticação:
/// senha com `Senha`, frase da chave com `Chave`. Qualquer outra combinação não entrega nada.
pub fn segredo_para(p: &Pergunta, auth: Option<Auth>, do_cofre: Option<String>) -> Option<String> {
    match (p, auth) {
        (Pergunta::Senha, Some(Auth::Senha)) | (Pergunta::Frase, Some(Auth::Chave)) => do_cofre.filter(|s| !s.is_empty()),
        _ => None,
    }
}

/// Senha/frase: o segredo salvo na primeira tentativa; sem ele (ou nas demais), pergunta
/// ao usuário numa caixa com máscara. As outras perguntas sempre vão ao usuário.
pub fn resposta(
    p: Pergunta,
    n: u32,
    segredo: Option<&str>,
    perguntar: &dyn Fn(Pergunta, &str) -> Option<String>,
    prompt: &str,
) -> Option<String> {
    match p {
        Pergunta::Senha | Pergunta::Frase => match segredo {
            Some(s) if n == 1 => Some(s.to_string()),
            _ => perguntar(p, prompt),
        },
        Pergunta::ChaveServidor | Pergunta::Outra => perguntar(p, prompt),
    }
}

/// Gancho de teste (`ILHOTA_SSH_TESTE_RESPOSTA`): só vale `no` e só para a chave do servidor;
/// nunca responde `yes` nem entrega texto a outras perguntas.
pub fn resposta_de_teste(p: &Pergunta, valor: Option<&str>) -> Option<String> {
    match (p, valor) {
        (Pergunta::ChaveServidor, Some("no")) => Some("no".into()),
        _ => None,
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
    segredo: &dyn Fn(&Pergunta) -> Option<String>,
    perguntar: &dyn Fn(Pergunta, &str) -> Option<String>,
) -> Option<String> {
    let p = classificar(prompt);
    let (n, seg) = if matches!(p, Pergunta::Senha | Pergunta::Frase) {
        let n = tentativa(token, dir);
        (n, if n == 1 { segredo(&p) } else { None })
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
    #[cfg(target_os = "linux")]
    let segredo = || {
        use super::Cofre;
        super::SistemaCofre.ler(&id)
    };
    let conexao = super::carregar().into_iter().find(|c| c.id == id);
    let auth = conexao.as_ref().map(|c| c.auth);
    let host_conexao = conexao.map(|c| c.host);
    // o cofre só é lido quando a pergunta combina com a autenticação (senão nem toca no segredo)
    let segredo = |p: &Pergunta| {
        let combina = matches!((p, auth), (Pergunta::Senha, Some(Auth::Senha)) | (Pergunta::Frase, Some(Auth::Chave)));
        segredo_para(p, auth, if combina { segredo() } else { None })
    };
    let perguntar = |p: Pergunta, prompt: &str| -> Option<String> {
        if let Some(r) = resposta_de_teste(&p, std::env::var("ILHOTA_SSH_TESTE_RESPOSTA").ok().as_deref()) {
            return Some(r);
        }
        {
            if p == Pergunta::ChaveServidor {
                let host = host_do_prompt(prompt).map(str::to_string).or_else(|| host_conexao.clone()).unwrap_or_default();
                let msg = format!(
                    "Primeira conexão com {host}.\nImpressão digital: {}.\nConfiar e conectar?",
                    impressao(prompt).unwrap_or("(não informada)")
                );
                return if win::sim_nao(&msg) { Some("yes".into()) } else { Some("no".into()) };
            }
            win::pedir_texto(prompt, matches!(p, Pergunta::Senha | Pergunta::Frase))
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

#[cfg(target_os = "linux")]
mod win {
    use crate::linux::pergunta::perguntar;

    pub fn sim_nao(msg: &str) -> bool {
        perguntar("Chave do servidor", msg, None, "Confiar").is_some()
    }

    pub fn pedir_texto(prompt: &str, mascarar: bool) -> Option<String> {
        perguntar("Conexão SSH", prompt, Some(mascarar), "OK")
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
                        b.fill(0);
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

    /// Janelinha modal com o prompt, um campo de texto, OK e Cancelar.
    /// Com `mascarar` o campo mostra bolinhas (senha/frase); sem, mostra o texto (códigos 2FA etc.).
    pub fn pedir_texto(prompt: &str, mascarar: bool) -> Option<String> {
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
                filho(
                    w!("EDIT"),
                    &vazio,
                    WS_BORDER | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32 | if mascarar { ES_PASSWORD as u32 } else { 0 }),
                    12, 78, 425, 24, ID_EDIT,
                ),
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
        let ninguem = |_: Pergunta, _: &str| -> Option<String> { panic!("não deveria perguntar") };
        assert_eq!(resposta(Pergunta::Senha, 1, Some("x"), &ninguem, ""), Some("x".into()));
        assert_eq!(resposta(Pergunta::Senha, 2, Some("x"), &nada, ""), None);
    }

    #[test]
    fn sem_segredo_pergunta_ao_usuario() {
        let digitou = |p: Pergunta, _: &str| if matches!(p, Pergunta::Senha | Pergunta::Frase) { Some("digitada".to_string()) } else { None };
        assert_eq!(resposta(Pergunta::Senha, 1, None, &digitou, "p: ").as_deref(), Some("digitada"));
        assert_eq!(resposta(Pergunta::Frase, 1, None, &digitou, "p: ").as_deref(), Some("digitada"));
        // cancelou a caixa: nada vai ao ssh
        assert_eq!(resposta(Pergunta::Senha, 1, None, &nada, "p: "), None);
    }

    #[test]
    fn segredo_so_com_autenticacao_que_combina() {
        let s = || Some("cofre".to_string());
        assert_eq!(segredo_para(&Pergunta::Senha, Some(Auth::Senha), s()).as_deref(), Some("cofre"));
        assert_eq!(segredo_para(&Pergunta::Frase, Some(Auth::Chave), s()).as_deref(), Some("cofre"));
        assert_eq!(segredo_para(&Pergunta::Senha, Some(Auth::Chave), s()), None);
        assert_eq!(segredo_para(&Pergunta::Senha, Some(Auth::Nenhuma), s()), None);
        assert_eq!(segredo_para(&Pergunta::Frase, Some(Auth::Senha), s()), None);
        assert_eq!(segredo_para(&Pergunta::Frase, Some(Auth::Nenhuma), s()), None);
        assert_eq!(segredo_para(&Pergunta::Senha, None, s()), None, "conexão desconhecida");
        assert_eq!(segredo_para(&Pergunta::Senha, Some(Auth::Senha), None), None);
    }

    #[test]
    fn gancho_de_teste_so_aceita_no() {
        let ck = Pergunta::ChaveServidor;
        assert_eq!(resposta_de_teste(&ck, Some("no")).as_deref(), Some("no"));
        assert_eq!(resposta_de_teste(&ck, Some("yes")), None);
        assert_eq!(resposta_de_teste(&ck, Some("qualquer")), None);
        assert_eq!(resposta_de_teste(&ck, None), None);
        assert_eq!(resposta_de_teste(&Pergunta::Senha, Some("no")), None);
        assert_eq!(resposta_de_teste(&Pergunta::Outra, Some("no")), None);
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
        let seg = |_: &Pergunta| Some("segredo".to_string());
        let chave = "Are you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(responder(chave, "tf", &tmp, &seg, &sim), Some("yes".into()));
        assert_eq!(responder("u@h's password: ", "tf", &tmp, &seg, &sim), Some("segredo".into()));
        assert_eq!(responder("u@h's password: ", "tf", &tmp, &seg, &|_, _| None), None);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn token_com_separador_nao_escreve_fora_da_pasta() {
        let tmp = std::env::temp_dir().join(format!("ilhota-askpass-tok-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        assert_eq!(tentativa("..\\..\\x", &tmp), 0);
        assert_eq!(tentativa("", &tmp), 0);
        assert_eq!(tentativa("abc123", &tmp), 1);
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
