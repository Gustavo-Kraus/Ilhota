//! O nosso explorador no lugar do Windows para escolher arquivos: percebe o
//! diálogo Abrir/Salvar de outro programa, abre uma janela em modo de escolha e
//! devolve o caminho ao campo de nome do diálogo. Também troca a janela do
//! "Mostrar na pasta". Fechar a nossa janela deixa o diálogo como estava.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use windows::core::{Interface, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{Folder2, IShellFolderViewDual, IShellWindows, IWebBrowser2, ShellWindows};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::*;

/// Opção `own_file_dialog`.
pub static ON: AtomicBool = AtomicBool::new(false);

/// De quanto em quanto a janela de escolha confere se o diálogo ainda existe.
pub(super) const T_PICK: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Tipo {
    Abrir,
    Salvar,
    Pasta,
}

#[derive(Clone, Copy)]
pub(super) struct Pick {
    pub tipo: Tipo,
    dialogo: isize,
    /// Campo "Nome:" do diálogo e o botão de confirmar.
    campo: isize,
    ok: isize,
}

struct Dialogo {
    pick: Pick,
    pasta: Option<PathBuf>,
    nome: String,
    titulo: String,
}

/// O que escrever no campo "Nome:" do diálogo. `None`: falta escolher algo.
fn escolha(tipo: Tipo, pasta: Option<&Path>, nome: &str, arquivos: &[PathBuf], pastas: &[PathBuf]) -> Option<String> {
    let txt = |p: &Path| p.to_string_lossy().to_string();
    match tipo {
        Tipo::Pasta => match pastas {
            [uma] => Some(txt(uma)),
            _ => pasta.map(txt),
        },
        Tipo::Salvar => {
            let nome = nome.trim();
            (!nome.is_empty()).then(|| pasta.map(|p| txt(&p.join(nome)))).flatten()
        }
        Tipo::Abrir => match arquivos {
            [] => None,
            [um] => Some(txt(um)),
            varios => Some(varios.iter().map(|p| format!("\"{}\"", txt(p))).collect::<Vec<_>>().join(" ")),
        },
    }
}

/// A pasta escrita na barra de endereço do diálogo ("Endereço: C:\x").
fn pasta_do_endereco(t: &str) -> Option<PathBuf> {
    let p = t.split_once(": ").map_or(t, |x| x.1).trim();
    // só caminho completo: "Downloads" ou "Bibliotecas" não dizem onde ficam
    (p.contains(":\\") || p.starts_with("\\\\")).then(|| PathBuf::from(p))
}

// ---------- detectar ----------

thread_local! {
    /// Janelas que apareceram e esperam ficar prontas: (timer, janela, tentativas).
    static ESPERA: RefCell<Vec<(usize, isize, u8)>> = const { RefCell::new(Vec::new()) };
    /// Diálogos já atendidos (cancelar a nossa janela não a reabre).
    static VISTOS: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
}

/// A ilha avisa toda janela de outro processo que aparece.
pub fn janela_apareceu(h: HWND, classe: &str) {
    if ON.load(Ordering::Relaxed) && (classe == "#32770" || classe == "CabinetWClass") {
        esperar(h.0 as isize, 0);
    }
}

fn esperar(janela: isize, tentativas: u8) {
    let id = unsafe { SetTimer(HWND::default(), 0, 150, Some(pronta)) };
    if id != 0 {
        ESPERA.with(|e| e.borrow_mut().push((id, janela, tentativas)));
    }
}

unsafe extern "system" fn pronta(_: HWND, _: u32, id: usize, _: u32) {
    let _ = KillTimer(HWND::default(), id);
    let item = ESPERA.with(|e| {
        let mut e = e.borrow_mut();
        e.iter().position(|x| x.0 == id).map(|i| e.remove(i))
    });
    let Some((_, janela, tentativas)) = item else { return };
    let h = HWND(janela as _);
    if !IsWindow(h).as_bool() || !IsWindowVisible(h).as_bool() {
        return;
    }
    let atendida = if classe(h) == "CabinetWClass" { trocar_explorer(h) } else { atender(h) };
    if !atendida && tentativas < 5 {
        esperar(janela, tentativas + 1);
    }
}

unsafe fn classe(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = GetClassNameW(h, &mut b) as usize;
    String::from_utf16_lossy(&b[..n])
}

unsafe fn texto(h: HWND) -> String {
    let mut b = [0u16; 1024];
    let mut n = 0usize;
    SendMessageTimeoutW(h, WM_GETTEXT, WPARAM(b.len()), LPARAM(b.as_mut_ptr() as isize), SMTO_ABORTIFHUNG, 500, Some(&mut n));
    String::from_utf16_lossy(&b[..n.min(b.len())])
}

unsafe extern "system" fn juntar(h: HWND, lp: LPARAM) -> BOOL {
    (*(lp.0 as *mut Vec<HWND>)).push(h);
    true.into()
}

/// É um diálogo de arquivo? Os campos, se for.
unsafe fn ler(h: HWND) -> Option<Dialogo> {
    let mut filhos: Vec<HWND> = Vec::new();
    let _ = EnumChildWindows(h, Some(juntar), LPARAM(&mut filhos as *mut _ as isize));
    if !filhos.iter().any(|&f| classe(f) == "DUIViewWndClassName") {
        return None; // caixa de mensagem ou outro diálogo
    }
    let ok = GetDlgItem(h, 1).ok()?;
    let (mut campo, mut tipo, mut pasta) = (None, Tipo::Abrir, None);
    for &f in &filhos {
        let (c, id) = (classe(f), GetDlgCtrlID(f));
        match (c.as_str(), id) {
            ("Edit", 1148) => (campo, tipo) = (Some(f), Tipo::Abrir),
            ("Edit", 1152) => (campo, tipo) = (Some(f), Tipo::Pasta),
            // o "Salvar como" novo: Edit dentro de um ComboBox dentro do FloatNotifySink
            ("Edit", 1001) if GetParent(f).and_then(|c| GetParent(c)).is_ok_and(|a| classe(a) == "FloatNotifySink") => (campo, tipo) = (Some(f), Tipo::Salvar),
            ("ToolbarWindow32", 1001) => pasta = pasta_do_endereco(&texto(f)),
            _ => {}
        }
    }
    let campo = campo?;
    Some(Dialogo {
        pick: Pick { tipo, dialogo: h.0 as isize, campo: campo.0 as isize, ok: ok.0 as isize },
        pasta: pasta.filter(|p| p.is_dir()),
        nome: if tipo == Tipo::Salvar { texto(campo) } else { String::new() },
        titulo: texto(h),
    })
}

unsafe fn elevado(processo: HANDLE) -> Option<bool> {
    let mut token = HANDLE::default();
    OpenProcessToken(processo, TOKEN_QUERY, &mut token).ok()?;
    let mut e = TOKEN_ELEVATION::default();
    let mut n = 0u32;
    let r = GetTokenInformation(token, TokenElevation, Some(&mut e as *mut _ as _), std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut n);
    let _ = CloseHandle(token);
    r.ok().map(|_| e.TokenIsElevated != 0)
}

/// Programa como administrador e nós não: o Windows bloquearia a resposta.
unsafe fn fora_do_alcance(h: HWND) -> bool {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, Some(&mut pid));
    let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return true };
    let deles = elevado(p);
    let _ = CloseHandle(p);
    deles.unwrap_or(true) && !elevado(GetCurrentProcess()).unwrap_or(false)
}

/// Diálogo pronto: abre a janela de escolha. `false`: ainda não é (ou nunca será).
unsafe fn atender(h: HWND) -> bool {
    let visto = VISTOS.with(|v| {
        let mut v = v.borrow_mut();
        v.retain(|&d| IsWindow(HWND(d as _)).as_bool());
        v.contains(&(h.0 as isize))
    });
    if visto {
        return true;
    }
    let Some(d) = ler(h) else { return false };
    VISTOS.with(|v| v.borrow_mut().push(h.0 as isize));
    if !fora_do_alcance(h) {
        abrir(d);
    }
    true
}

unsafe fn abrir(d: Dialogo) {
    let antes = LAST_PATH.lock().unwrap().clone();
    *LAST_PATH.lock().unwrap() = d.pasta.clone().or_else(|| antes.clone());
    let accent = *ACCENT.lock().unwrap();
    let criada = create(accent);
    *LAST_PATH.lock().unwrap() = antes;
    if let Err(e) = criada {
        crate::log(&format!("seletor não abriu: {e:?}"));
        return;
    }
    // create() deixa a janela nova como a da frente
    let Some(hwnd) = with_exp(|x| {
        x.pick = Some(d.pick);
        x.pick_name = d.nome.clone();
        x.resized();
        x.hwnd
    }) else {
        return;
    };
    let _ = SetWindowTextW(hwnd, &HSTRING::from(format!("{} · Ilhota", d.titulo)));
    let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    SetTimer(hwnd, T_PICK, 500, None);
    focar(hwnd);
}

/// Quem está na frente é o outro programa: sem anexar a entrada, o Windows não deixa roubar o foco.
unsafe fn focar(hwnd: HWND) {
    let outro = GetWindowThreadProcessId(GetForegroundWindow(), None);
    let eu = GetCurrentThreadId();
    let anexou = outro != 0 && outro != eu && AttachThreadInput(eu, outro, true).as_bool();
    let _ = SetForegroundWindow(hwnd);
    if anexou {
        let _ = AttachThreadInput(eu, outro, false);
    }
}

// ---------- "Mostrar na pasta" ----------

/// Pasta de verdade e arquivo selecionado de uma janela do Explorador.
unsafe fn pasta_da_janela(h: HWND) -> windows::core::Result<Option<(PathBuf, Option<PathBuf>)>> {
    let janelas: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
    for i in 0..janelas.Count()? {
        let Ok(d) = janelas.Item(&windows::core::VARIANT::from(i)) else { continue };
        let Ok(b) = d.cast::<IWebBrowser2>() else { continue };
        if b.HWND().map(|x| x.0) != Ok(h.0 as isize) {
            continue;
        }
        let vista: IShellFolderViewDual = b.Document()?.cast()?;
        let pasta = PathBuf::from(vista.Folder()?.cast::<Folder2>()?.Self_()?.Path()?.to_string());
        let sel = match vista.SelectedItems() {
            Ok(s) if s.Count().unwrap_or(0) > 0 => vista.FocusedItem().and_then(|f| f.Path()).ok().map(|p| PathBuf::from(p.to_string())),
            _ => None,
        };
        // Painel de Controle, Lixeira, Início...: não são pastas do disco
        return Ok(pasta.is_dir().then_some((pasta, sel)));
    }
    Ok(None)
}

unsafe fn trocar_explorer(h: HWND) -> bool {
    let Ok(Some((pasta, sel))) = pasta_da_janela(h) else { return false };
    let accent = *ACCENT.lock().unwrap();
    open_at(accent, &pasta, sel.as_deref());
    if let Some(nosso) = front_hwnd() {
        focar(nosso);
        let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0));
    }
    true
}

// ---------- modo de escolha ----------

impl Explorer {
    /// Rótulo do botão de confirmar.
    pub(super) fn pick_botao(tipo: Tipo) -> &'static str {
        match tipo {
            Tipo::Abrir => "Abrir",
            Tipo::Salvar => "Salvar",
            Tipo::Pasta => "Selecionar pasta",
        }
    }

    /// Salvando: clicar num arquivo copia o nome dele.
    pub(super) fn pick_seguir(&mut self) {
        if !self.pick.is_some_and(|p| p.tipo == Tipo::Salvar) {
            return;
        }
        if let Some(n) = self.focused().filter(|e| !e.is_dir).and_then(|e| e.path.file_name()) {
            self.pick_name = n.to_string_lossy().to_string();
        }
    }

    /// Escreve a escolha no diálogo, confirma e fecha a nossa janela.
    pub(super) fn pick_confirmar(&mut self) {
        let Some(p) = self.pick else { return };
        let (mut arquivos, mut pastas) = (Vec::new(), Vec::new());
        for e in self.multi.iter().filter_map(|&i| self.view.get(i)).map(|&k| &self.all[k]) {
            if fs::is_shell(&e.path) {
                continue;
            }
            if e.is_dir { &mut pastas } else { &mut arquivos }.push(e.path.clone());
        }
        // Enter numa pasta com "Abrir": entra nela
        if p.tipo == Tipo::Abrir && arquivos.is_empty() && pastas.len() == 1 {
            self.navigate(pastas.pop(), true);
            return;
        }
        let pasta = self.path.as_deref().filter(|p| !fs::is_shell(p));
        let Some(valor) = escolha(p.tipo, pasta, &self.pick_name, &arquivos, &pastas) else {
            self.error = Some(if p.tipo == Tipo::Salvar { "Escolha uma pasta e um nome".into() } else { "Escolha um arquivo".into() });
            self.invalidate();
            return;
        };
        self.pick_enviar(p, &valor);
    }

    pub(super) fn pick_enviar(&mut self, p: Pick, valor: &str) {
        unsafe {
            let (dlg, campo) = (HWND(p.dialogo as _), HWND(p.campo as _));
            let v = HSTRING::from(valor);
            let mut r = 0usize;
            let foi = IsWindow(campo).as_bool() && SendMessageTimeoutW(campo, WM_SETTEXT, WPARAM(0), LPARAM(v.as_ptr() as isize), SMTO_ABORTIFHUNG, 1000, Some(&mut r)).0 != 0;
            if !foi {
                self.error = Some("O programa não aceitou: use a janela dele".into());
                self.invalidate();
                return;
            }
            let _ = SetForegroundWindow(dlg);
            let _ = PostMessageW(dlg, WM_COMMAND, WPARAM(1), LPARAM(p.ok));
            let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    /// O diálogo fechou por outro caminho: a janela de escolha não serve mais.
    pub(super) fn pick_conferir(&mut self) {
        let Some(p) = self.pick else { return };
        unsafe {
            if IsWindow(HWND(p.dialogo as _)).as_bool() {
                SetTimer(self.hwnd, T_PICK, 500, None);
            } else {
                let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub(super) fn pick_cancelar(&mut self) {
        unsafe {
            if let Some(p) = self.pick {
                let _ = SetForegroundWindow(HWND(p.dialogo as _));
            }
            let _ = PostMessageW(self.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_que_vai_para_o_campo_nome() {
        let p = Path::new("C:\\d");
        let a = [PathBuf::from("C:\\d\\a.txt"), PathBuf::from("C:\\d\\b c.txt")];
        assert_eq!(escolha(Tipo::Salvar, Some(p), " x.zip ", &[], &[]).as_deref(), Some("C:\\d\\x.zip"));
        assert_eq!(escolha(Tipo::Salvar, Some(p), "", &a, &[]), None);
        assert_eq!(escolha(Tipo::Salvar, None, "x.zip", &[], &[]), None);
        assert_eq!(escolha(Tipo::Abrir, Some(p), "", &a[..1], &[]).as_deref(), Some("C:\\d\\a.txt"));
        assert_eq!(escolha(Tipo::Abrir, Some(p), "", &a, &[]).as_deref(), Some("\"C:\\d\\a.txt\" \"C:\\d\\b c.txt\""));
        assert_eq!(escolha(Tipo::Abrir, Some(p), "", &[], &[]), None);
        assert_eq!(escolha(Tipo::Pasta, Some(p), "", &[], &[]).as_deref(), Some("C:\\d"));
    }

    #[test]
    fn pasta_da_barra_de_endereco() {
        assert_eq!(pasta_do_endereco("Endereço: C:\\Windows"), Some(PathBuf::from("C:\\Windows")));
        assert_eq!(pasta_do_endereco("Address: \\\\nas\\x"), Some(PathBuf::from("\\\\nas\\x")));
        assert_eq!(pasta_do_endereco("Endereço: Downloads"), None);
    }
}
