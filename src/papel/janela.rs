//! Janela da galeria: thread própria (uma prévia travada não congela a ilha), prévia ao vivo num
//! processo `--papel-previa` numa janela filha, miniaturas geradas em segundo plano e cópias fora da interface.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, FileOpenDialog, IFileOpenDialog, FOS_ALLOWMULTISELECT, FOS_FORCEFILESYSTEM, HDROP, SIGDN_FILESYSPATH};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::desenho::{self, Cartao, Ctl, Novo, Previa, Vista};
use super::guarda;
use super::modelo::{Estado, Tipo};
use super::{acervo, camada, catalogo, motor, steam};
use crate::render::{Color, Renderer};
use crate::tarefas::base::{Id, Ui};

const WM_MOUSELEAVE: u32 = 0x02A3;
/// Uma thread de trabalho deixou algo em `Janela::chegou`.
const WM_CHEGOU: u32 = WM_APP + 1;
/// `abrir` com a galeria já aberta.
const WM_FRENTE: u32 = WM_APP + 2;
const LARGURA: f32 = 1120.0;
const ALTURA: f32 = 720.0;
const MIN_L: f32 = 980.0;
const MIN_A: f32 = 640.0;
const TIQUE_MS: u32 = 200;
/// Quanto esperar pelo primeiro quadro da prévia.
const PRAZO_PREVIA: Duration = Duration::from_secs(16);
const PRAZO_FOTO: Duration = Duration::from_secs(20);

/// 0 = fechada, -1 = abrindo, senão o `HWND`.
static ABERTA: AtomicIsize = AtomicIsize::new(0);

enum Chegou {
    Foto(String),
    Somados(Vec<Result<String, String>>),
    Steam(Vec<steam::DaSteam>),
    Catalogo(Result<Vec<catalogo::Item>, String>),
    /// Porcentagem do download.
    Progresso(u64),
    Baixado(Result<String, String>),
}

struct Viva {
    id: String,
    processo: Child,
    desde: Instant,
}

impl Drop for Viva {
    fn drop(&mut self) {
        // só o processo que esta janela abriu, pelo identificador dele
        guarda::matar(&mut self.processo);
    }
}

struct Janela {
    hwnd: HWND,
    /// Janela filha onde o motor desenha a prévia.
    palco: HWND,
    ui: Ui,
    v: Vista,
    previa: Option<Viva>,
    /// Papel cuja prévia já falhou (não insistir a cada tique).
    previa_falhou: String,
    /// Tiques em que ainda se manda a prévia reler o estado.
    reler: u8,
    /// Controle deslizante sendo arrastado, e a barra de rolagem.
    arrasto: Option<Id>,
    gravado: Instant,
    apertado: Option<Id>,
    fotos: Sender<String>,
    pedidas: BTreeSet<String>,
    avisar: Sender<Chegou>,
    chegou: Receiver<Chegou>,
    copiando: bool,
    pedindo_catalogo: bool,
    cancelar: Arc<AtomicBool>,
    aviso_ate: Instant,
}

thread_local! {
    static JANELA: RefCell<Option<Rc<RefCell<Janela>>>> = const { RefCell::new(None) };
}

fn com<R>(f: impl FnOnce(&mut Janela) -> R) -> Option<R> {
    let rc = JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.clone()))?;
    let mut g = rc.try_borrow_mut().ok()?;
    Some(f(&mut g))
}

fn acordar(hwnd: isize, msg: u32) {
    unsafe {
        let _ = PostMessageW(HWND(hwnd as _), msg, WPARAM(0), LPARAM(0));
    }
}

/// Tira a foto de um papel num processo à parte (um efeito ruim não derruba a galeria).
fn fotografar(id: &str) -> bool {
    let destino = acervo::miniatura(id);
    let meio = destino.with_extension("novo.png");
    if destino.parent().is_none_or(|p| std::fs::create_dir_all(p).is_err()) {
        return false;
    }
    let Ok(mut c) = std::env::current_exe().and_then(|exe| Command::new(exe).arg("--papel-foto").arg(id).arg(&meio).spawn()) else { return false };
    guarda::no_job(&c);
    let ate = Instant::now() + PRAZO_FOTO;
    let ok = loop {
        match c.try_wait() {
            Ok(Some(s)) => break s.success(),
            Ok(None) if Instant::now() < ate => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                guarda::matar(&mut c);
                break false;
            }
        }
    };
    let ok = ok && std::fs::rename(&meio, &destino).is_ok();
    if !ok {
        let _ = std::fs::remove_file(&meio);
    }
    ok
}

/// Aplica um papel nos monitores escolhidos.
fn aplicar_em(e: &mut Estado, id: &str, monitores: &[String]) {
    e.ligado = true;
    for m in monitores {
        e.monitores.insert(m.clone(), id.to_string());
    }
    e.geral.pausado = false;
    e.problemas.remove(id);
}

impl Janela {
    fn invalidar(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn avisar(&mut self, texto: impl Into<String>) {
        self.v.aviso = Some(texto.into());
        self.aviso_ate = Instant::now() + Duration::from_secs(8);
        self.invalidar();
    }

    /// Lê de novo a lista de instalados e pede as miniaturas que faltam.
    fn listar(&mut self) {
        self.v.papeis = acervo::instalados()
            .into_iter()
            .map(|papel| {
                let falta = !papel.arquivo.to_string_lossy().starts_with("embutido:") && !papel.arquivo.is_file();
                Cartao { papel, falta }
            })
            .collect();
        for c in &self.v.papeis {
            let id = c.papel.id.clone();
            let k = desenho::chave(&id);
            if c.falta || self.ui.r.tem_bitmap(&k) || self.ui.r.add_arquivo(&k, &acervo::miniatura(&id)).is_some() {
                continue;
            }
            if self.pedidas.insert(id.clone()) {
                let _ = self.fotos.send(id);
            }
        }
        if self.v.atual().is_none() {
            let em_uso = self.v.estado.monitores.values().next();
            self.v.sel = self.v.papeis.iter().find(|c| Some(&c.papel.id) == em_uso).or(self.v.papeis.first()).map(|c| c.papel.id.clone()).unwrap_or_default();
        }
    }

    fn escolher(&mut self, id: String) {
        if self.v.sel != id {
            self.v.sel = id;
            self.v.lado.pos = 0.0;
            self.previa_falhou.clear();
        }
    }

    /// Abre, troca ou fecha a prévia e põe a janela dela no lugar.
    fn cuidar_da_previa(&mut self) {
        let area = self.v.area_previa;
        let quer = (area.w > 0.0 && !unsafe { IsIconic(self.hwnd) }.as_bool()).then(|| self.v.sel.clone()).filter(|id| !id.is_empty());
        if self.previa.as_ref().map(|p| &p.id) != quer.as_ref() {
            self.parar_previa();
        }
        let antes = self.v.previa;
        match &quer {
            Some(id) if self.previa.is_none() && *id != self.previa_falhou => {
                unsafe {
                    let _ = MoveWindow(self.palco, area.x as i32, area.y as i32, area.w as i32, area.h as i32, false);
                }
                let filho = std::env::current_exe().and_then(|exe| Command::new(exe).arg("--papel-previa").arg((self.palco.0 as isize).to_string()).arg(id).spawn());
                match filho {
                    Ok(processo) => {
                        guarda::no_job(&processo);
                        self.previa = Some(Viva { id: id.clone(), processo, desde: Instant::now() });
                    }
                    Err(e) => {
                        crate::log(&format!("papel: a prévia não abriu ({e})"));
                        self.previa_falhou = id.clone();
                    }
                }
                self.v.previa = Previa::Carregando;
            }
            _ => {}
        }
        if let Some(p) = &mut self.previa {
            // o motor só mostra a janela dele depois do primeiro quadro (e a esconde se o papel falhar)
            let mostrando = unsafe { FindWindowExW(self.palco, None, None, None).is_ok_and(|h| GetWindowLongW(h, GWL_STYLE) as u32 & WS_VISIBLE.0 != 0) };
            let morreu = !matches!(p.processo.try_wait(), Ok(None));
            if morreu || (!mostrando && p.desde.elapsed() > PRAZO_PREVIA) {
                self.previa_falhou = p.id.clone();
                self.parar_previa();
                self.v.previa = Previa::Falhou;
            } else {
                self.v.previa = if mostrando { Previa::Viva } else { Previa::Carregando };
                unsafe {
                    let _ = SetWindowPos(self.palco, HWND_TOP, area.x as i32, area.y as i32, area.w as i32, area.h as i32, SWP_NOACTIVATE);
                    if mostrando != IsWindowVisible(self.palco).as_bool() {
                        let _ = ShowWindow(self.palco, if mostrando { SW_SHOWNA } else { SW_HIDE });
                    }
                }
            }
        } else if quer.as_ref().is_some_and(|id| *id == self.previa_falhou) {
            self.v.previa = Previa::Falhou;
        }
        if antes != self.v.previa {
            self.invalidar();
        }
    }

    fn parar_previa(&mut self) {
        unsafe {
            let _ = ShowWindow(self.palco, SW_HIDE);
        }
        // antes de qualquer `DestroyWindow`: o motor sai do palco
        self.previa = None;
    }

    fn mandar_reler(&self) {
        let Some(p) = &self.previa else { return };
        let mut h = HWND::default();
        unsafe {
            while let Ok(prox) = FindWindowExW(None, h, w!("IlhotaPapelPrevia"), None) {
                h = prox;
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                if pid == p.processo.id() {
                    let _ = PostMessageW(h, motor::WM_RELER, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    /// Muda o estado (a ilha grava e avisa o motor) e atualiza a tela.
    fn mudar(&mut self, f: impl FnOnce(&mut Estado)) {
        let mut feito = None;
        guarda::mudar(|e| {
            f(e);
            feito = Some(e.clone());
        });
        if let Some(e) = feito {
            self.v.estado = e;
        }
        self.v.situacao = guarda::situacao();
        self.reler = 3;
        self.mandar_reler();
        self.invalidar();
    }

    fn controle(&mut self, ctl: Ctl, novo: Novo) {
        let papel = self.v.atual().map(|c| c.papel.clone());
        self.mudar(|e| desenho::mexer(e, papel.as_ref(), ctl, novo));
    }

    /// Valor da barra `i` para o mouse em `x`.
    fn arrastar_barra(&mut self, i: usize, x: f32, soltou: bool) {
        let Some((r, _)) = self.ui.hits.iter().rev().find(|(_, id)| *id == Id::Item(i as u16 * 32)).copied() else { return };
        let ls = desenho::linhas(&self.v);
        let Some(l) = ls.get(i) else { return };
        let desenho::Forma::Barra { min, max, passo, .. } = l.forma else { return };
        let f = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
        let v = (((min + f * (max - min)) / passo).round() * passo).clamp(min, max);
        let ctl = l.ctl;
        if soltou || self.gravado.elapsed() > Duration::from_millis(90) {
            self.gravado = Instant::now();
            self.controle(ctl, Novo::Num(v));
        } else {
            // só na tela, até a próxima gravação
            let papel = self.v.atual().map(|c| c.papel.clone());
            desenho::mexer(&mut self.v.estado, papel.as_ref(), ctl, Novo::Num(v));
            self.invalidar();
        }
    }

    fn passo(&mut self, i: usize, dir: i32) {
        let ls = desenho::linhas(&self.v);
        if let Some(l) = ls.get(i) {
            let (ctl, novo) = (l.ctl, desenho::passo(l, dir));
            self.controle(ctl, novo);
        }
    }

    fn aplicar(&mut self) {
        let Some(c) = self.v.atual() else { return };
        if c.falta {
            return self.avisar("O arquivo deste papel não foi encontrado.");
        }
        let id = c.papel.id.clone();
        let todos: Vec<String> = camada::monitores().into_iter().map(|(m, _)| m).collect();
        let onde = match self.v.monitor {
            None => todos,
            Some(i) => match todos.get(i) {
                Some(m) => vec![m.clone()],
                None => {
                    self.v.monitor = None;
                    return self.avisar("Esse monitor não está mais ligado. Confira a escolha e aplique de novo.");
                }
            },
        };
        self.mudar(|e| aplicar_em(e, &id, &onde));
    }

    fn tique(&mut self) {
        if self.arrasto.is_none() {
            let (estado, situacao) = (guarda::estado(), guarda::situacao());
            if estado != self.v.estado || situacao != self.v.situacao {
                (self.v.estado, self.v.situacao) = (estado, situacao);
                self.invalidar();
            }
        }
        if self.v.aviso.is_some() && !self.copiando && Instant::now() > self.aviso_ate {
            self.v.aviso = None;
            self.invalidar();
        }
        self.cuidar_da_previa();
        if self.reler > 0 {
            self.reler -= 1;
            self.mandar_reler();
        }
    }

    /// Respostas das threads; devolve as falhas de uma cópia, para mostrar fora do empréstimo.
    fn receber(&mut self) -> Vec<String> {
        let mut falhas = Vec::new();
        while let Ok(c) = self.chegou.try_recv() {
            match c {
                Chegou::Foto(id) => {
                    self.ui.r.add_arquivo(&desenho::chave(&id), &acervo::miniatura(&id));
                }
                Chegou::Somados(r) => {
                    self.copiando = false;
                    let (bons, ruins): (Vec<_>, Vec<_>) = r.into_iter().partition(Result::is_ok);
                    falhas.extend(ruins.into_iter().filter_map(Result::err));
                    let bons: Vec<String> = bons.into_iter().flatten().collect();
                    (self.v.aviso, self.v.na_steam) = (None, false);
                    if let Some(id) = bons.last() {
                        self.v.busca.clear();
                        self.v.aba = 0;
                        self.listar();
                        self.escolher(id.clone());
                        self.v.foco = Some(Id::Linha(0));
                        self.v.seguir = true;
                        self.avisar(if bons.len() == 1 { "Adicionado. Aperte Enter ou clique em Aplicar para usar.".to_string() } else { format!("{} papéis adicionados.", bons.len()) });
                    }
                }
                Chegou::Steam(s) => self.v.steam = s,
                Chegou::Catalogo(r) => {
                    self.pedindo_catalogo = false;
                    self.v.catalogo = Some(r);
                }
                Chegou::Progresso(p) => {
                    if let Some(b) = &mut self.v.baixando {
                        b.1 = p;
                    }
                }
                Chegou::Baixado(r) => {
                    self.v.baixando = None;
                    match r {
                        Ok(id) => {
                            let _ = std::fs::remove_file(acervo::miniatura(&id));
                            self.listar();
                            self.avisar("Instalado. Ele está na aba Instalados.");
                        }
                        Err(_) if self.cancelar.load(Ordering::SeqCst) => self.avisar("Download cancelado."),
                        Err(e) => self.avisar(format!("Não consegui instalar: {e}")),
                    }
                }
            }
        }
        self.invalidar();
        falhas
    }

    /// Abre a aba do catálogo e, se ainda não há lista, carrega fora da interface.
    fn ver_catalogo(&mut self) {
        if self.pedindo_catalogo || matches!(self.v.catalogo, Some(Ok(_))) {
            return;
        }
        (self.pedindo_catalogo, self.v.catalogo) = (true, None);
        let (avisar, hwnd) = (self.avisar.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || {
            let _ = avisar.send(Chegou::Catalogo(catalogo::carregar()));
            acordar(hwnd, WM_CHEGOU);
        });
    }

    fn baixar(&mut self, n: usize) {
        if self.v.baixando.is_some() {
            return self.avisar("Espere o download anterior terminar.");
        }
        let Some(item) = self.v.catalogo.as_ref().and_then(|c| c.as_ref().ok()).and_then(|c| c.get(n)).cloned() else { return };
        self.v.baixando = Some((item.id.clone(), 0));
        self.cancelar = Default::default();
        let (avisar, hwnd, cancelar) = (self.avisar.clone(), self.hwnd.0 as isize, self.cancelar.clone());
        std::thread::spawn(move || {
            let mut visto = 0;
            let r = catalogo::instalar(&item, &mut |feito, _| {
                let p = feito * 100 / item.bytes.max(1);
                if p != visto {
                    visto = p;
                    let _ = avisar.send(Chegou::Progresso(p));
                    acordar(hwnd, WM_CHEGOU);
                }
                !cancelar.load(Ordering::SeqCst)
            });
            let _ = avisar.send(Chegou::Baixado(r.map(|p| p.id)));
            acordar(hwnd, WM_CHEGOU);
        });
    }

    fn trazer(&mut self, n: usize) {
        let Some(p) = self.v.steam.get(n).and_then(steam::papel_de) else { return };
        if let Err(e) = acervo::trazer(&p) {
            return self.avisar(e);
        }
        self.v.na_steam = false;
        self.v.busca.clear();
        self.listar();
        self.escolher(p.id);
        (self.v.foco, self.v.seguir) = (Some(Id::Linha(0)), true);
        self.avisar("Trazido. Aperte Enter ou clique em Aplicar para usar.");
    }

    /// Copia os arquivos numa thread (um vídeo pode ter mais de 1 GB).
    fn somar(&mut self, arquivos: Vec<PathBuf>) {
        if self.copiando {
            return self.avisar("Espere a cópia anterior terminar.");
        }
        self.copiando = true;
        self.v.config = false;
        self.avisar(if arquivos.len() == 1 { "Copiando o arquivo…" } else { "Copiando os arquivos…" });
        let (avisar, hwnd) = (self.avisar.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let r = arquivos
                .iter()
                .map(|a| {
                    // um pânico não pode deixar `copiando` preso para sempre
                    let r = std::panic::catch_unwind(|| acervo::adicionar(a)).unwrap_or_else(|_| Err("falha inesperada".into()));
                    r.map(|p| p.id).map_err(|e| format!("{}: {e}", a.file_name().unwrap_or_default().to_string_lossy()))
                })
                .collect();
            let _ = avisar.send(Chegou::Somados(r));
            acordar(hwnd, WM_CHEGOU);
        });
    }
}

fn mensagem(hwnd: HWND, texto: &str, estilo: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(hwnd, &HSTRING::from(texto), w!("Papéis de parede"), estilo) }
}

fn escolher_arquivos(dono: HWND) -> Vec<PathBuf> {
    let abrir = || -> windows::core::Result<Vec<PathBuf>> {
        unsafe {
            let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dlg.SetOptions(dlg.GetOptions()? | FOS_FORCEFILESYSTEM | FOS_ALLOWMULTISELECT)?;
            dlg.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Vídeos, imagens e efeitos"), pszSpec: w!("*.mp4;*.m4v;*.webm;*.gif;*.png;*.jpg;*.jpeg;*.hlsl") }])?;
            dlg.Show(dono)?;
            let itens = dlg.GetResults()?;
            let mut v = Vec::new();
            for i in 0..itens.GetCount()? {
                let p = itens.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                v.extend(p.to_string().ok().map(PathBuf::from));
                CoTaskMemFree(Some(p.0 as *const _));
            }
            Ok(v)
        }
    };
    abrir().unwrap_or_default()
}

/// Pergunta sobre os efeitos (rodam na placa de vídeo) e manda copiar. Chamar fora do empréstimo.
fn adicionar(hwnd: HWND, mut arquivos: Vec<PathBuf>) {
    let efeito = |a: &PathBuf| acervo::tipo_de(a) == Some(Tipo::Efeito);
    if arquivos.iter().any(efeito) && mensagem(hwnd, "Este efeito roda direto na placa de vídeo. Use só arquivos em que você confia.\n\nAdicionar mesmo assim?", MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) != IDYES {
        arquivos.retain(|a| !efeito(a));
    }
    if !arquivos.is_empty() {
        com(|j| j.somar(arquivos));
    }
}

fn remover(hwnd: HWND) {
    let Some(Some((id, titulo, origem))) = com(|j| j.v.atual().filter(|c| !acervo::embutido(&c.papel.id)).map(|c| (c.papel.id.clone(), c.papel.titulo.clone(), c.papel.origem.clone()))) else { return };
    let resto = if origem.starts_with("steam:") { "O papel sai da lista; o vídeo continua na pasta da Steam." } else { "A cópia guardada pela Ilhota vai para a Lixeira. Seu arquivo original não é tocado." };
    if mensagem(hwnd, &format!("Remover “{titulo}”?\n\n{resto}"), MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2) != IDYES {
        return;
    }
    com(|j| {
        j.parar_previa();
        // sem escolhido a prévia não volta (a Lixeira roda um laço de mensagens) e segura o arquivo
        j.v.sel.clear();
        j.mudar(|e| {
            e.monitores.retain(|_, p| *p != id);
            e.problemas.remove(&id);
        });
    });
    // o motor leva um instante para soltar o arquivo
    std::thread::sleep(Duration::from_millis(600));
    let r = acervo::remover(&id).or_else(|_| {
        std::thread::sleep(Duration::from_millis(1500));
        acervo::remover(&id)
    });
    com(|j| {
        // os ajustes só se vão junto com o papel
        if r.is_ok() {
            j.mudar(|e| {
                e.ajustes.remove(&id);
            });
        }
        j.ui.r.remove_image(&desenho::chave(&id));
        j.pedidas.remove(&id);
        j.listar();
        if let Err(e) = r {
            j.avisar(format!("Não consegui remover: {e}"));
        }
        j.invalidar();
    });
}

fn menu_monitor(hwnd: HWND) {
    let total = camada::monitores().len();
    let Some((atual, rc)) = com(|j| (j.v.monitor, j.ui.hits.iter().find(|(_, id)| *id == Id::Botao(desenho::MONITOR)).map(|(r, _)| *r).unwrap_or_default())) else { return };
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        for k in 0..=total {
            let texto = if k == 0 { "Todos os monitores".to_string() } else { format!("Monitor {k}") };
            let marcado = if atual.map_or(0, |i| i + 1) == k { MF_CHECKED } else { MF_STRING };
            let _ = AppendMenuW(m, marcado, k + 1, &HSTRING::from(texto));
        }
        // em cima do botão, para quem veio pelo teclado também
        let mut pt = POINT { x: rc.x as i32, y: rc.y as i32 };
        let _ = ClientToScreen(hwnd, &mut pt);
        let cmd = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_LEFTBUTTON | TPM_BOTTOMALIGN).0, pt.x, pt.y, hwnd, None).0 as usize;
        let _ = DestroyMenu(m);
        if cmd > 0 {
            com(|j| {
                j.v.monitor = cmd.checked_sub(2);
                j.invalidar();
            });
        }
    }
}

/// Um botão, uma aba, um controle: o mesmo caminho para mouse e teclado. Chamar fora do empréstimo.
fn acionar(hwnd: HWND, id: Id) {
    match id {
        Id::Botao(desenho::ADICIONAR) => adicionar(hwnd, escolher_arquivos(hwnd)),
        Id::Botao(desenho::REMOVER) => remover(hwnd),
        Id::Botao(desenho::MONITOR) => menu_monitor(hwnd),
        Id::Minimizar => unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        },
        Id::Fechar => acordar(hwnd.0 as isize, WM_CLOSE),
        _ => {
            com(|j| {
                match id {
                    Id::Aba(i) => {
                        (j.v.aba, j.v.config, j.v.na_steam) = (i, false, false);
                        j.v.grade.pos = 0.0;
                        if i == 1 {
                            j.ver_catalogo();
                        }
                    }
                    Id::Botao(desenho::STEAM) => {
                        (j.v.na_steam, j.v.buscando, j.v.foco) = (true, false, None);
                        j.v.grade.pos = 0.0;
                    }
                    Id::Botao(desenho::CANCELAR) => j.cancelar.store(true, Ordering::SeqCst),
                    Id::Botao(n) if n >= desenho::DA_LISTA => {
                        let n = (n - desenho::DA_LISTA) as usize;
                        if j.v.na_steam { j.trazer(n) } else { j.baixar(n) }
                    }
                    Id::Busca => j.v.buscando = true,
                    Id::Botao(desenho::CONFIG) => j.v.config = !j.v.config,
                    Id::Botao(desenho::VOLTAR) => {
                        if !std::mem::take(&mut j.v.config) {
                            j.v.na_steam = false;
                        }
                    }
                    Id::Botao(desenho::APLICAR) => j.aplicar(),
                    Id::Botao(desenho::RESTAURAR) => {
                        let sel = j.v.sel.clone();
                        j.mudar(|e| {
                            e.ajustes.remove(&sel);
                        });
                    }
                    Id::Botao(desenho::PAUSAR) => j.mudar(|e| e.geral.pausado = !e.geral.pausado),
                    Id::Botao(desenho::MUDO) => j.mudar(|e| e.geral.mudo = !e.geral.mudo),
                    // ligar sem nenhum papel escolhido não mostraria nada
                    Id::Botao(desenho::LIGAR) if !j.v.estado.ligado && j.v.estado.monitores.is_empty() => j.aplicar(),
                    Id::Botao(desenho::LIGAR) => j.mudar(|e| {
                        e.ligado = !e.ligado;
                        e.geral.pausado = false;
                    }),
                    Id::Botao(desenho::TENTAR) => {
                        guarda::tentar_de_novo();
                        (j.v.estado, j.v.situacao) = (guarda::estado(), guarda::situacao());
                        j.reler = 3;
                        j.mandar_reler();
                    }
                    Id::Alterna(i) => j.passo(i as usize, 1),
                    Id::Item(n) => match n % 32 {
                        desenho::ANTERIOR => j.passo((n / 32) as usize, -1),
                        desenho::PROXIMO => j.passo((n / 32) as usize, 1),
                        p if p >= desenho::AMOSTRA => {
                            let ls = desenho::linhas(&j.v);
                            if let Some((ctl, desenho::Forma::Cor { cores, .. })) = ls.get((n / 32) as usize).map(|l| (l.ctl, &l.forma)) {
                                if let Some(c) = cores.get((p - desenho::AMOSTRA) as usize) {
                                    j.controle(ctl, Novo::Cor(*c));
                                }
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
                j.invalidar();
            });
        }
    }
}

fn clique(hwnd: HWND, x: f32, y: f32, duplo: bool) {
    let Some(agir) = com(|j| {
        let id = j.ui.id_em(x, y);
        j.v.buscando = id == Some(Id::Busca);
        // o clique tira o anel do teclado, mas as setas continuam dali
        j.v.foco = None;
        j.apertado = id;
        j.invalidar();
        match id {
            Some(Id::Linha(i)) => {
                if let Some(papel) = j.v.papeis.get(i).map(|c| c.papel.id.clone()) {
                    j.escolher(papel);
                    if duplo {
                        j.aplicar();
                    }
                }
                None
            }
            Some(Id::Item(n)) if n % 32 == desenho::TRILHO => {
                j.arrasto = id;
                j.arrastar_barra((n / 32) as usize, x, false);
                unsafe {
                    SetCapture(hwnd);
                }
                None
            }
            Some(Id::Barra(n)) => {
                j.arrasto = id;
                if n == 0 { j.v.grade.arrastar(y) } else { j.v.lado.arrastar(y) }
                unsafe {
                    SetCapture(hwnd);
                }
                None
            }
            // os da janela agem ao soltar
            Some(Id::Minimizar | Id::Fechar | Id::Coluna(_)) => None,
            outro => outro,
        }
    })
    .flatten() else {
        return;
    };
    acionar(hwnd, agir);
}

/// O foco anda pelos controles na ordem em que foram desenhados; a grade é uma parada só.
fn proximo_foco(hits: &[(crate::render::Rect, Id)], atual: Option<Id>, volta: bool) -> Option<Id> {
    let mut paradas: Vec<Id> = Vec::new();
    for (_, id) in hits {
        let id = match id {
            Id::Linha(_) => Id::Linha(0),
            Id::Aba(_) | Id::Botao(_) | Id::Coluna(_) | Id::Busca => *id,
            _ => continue,
        };
        if !paradas.contains(&id) {
            paradas.push(id);
        }
    }
    let n = paradas.len();
    if n == 0 {
        return None;
    }
    let i = atual.and_then(|a| paradas.iter().position(|p| *p == a));
    Some(paradas[match (i, volta) {
        (Some(i), false) => (i + 1) % n,
        (Some(i), true) => (i + n - 1) % n,
        (None, false) => 0,
        (None, true) => n - 1,
    }])
}

/// Setas na grade: devolve a nova posição entre `n` cartões.
fn andar(i: usize, n: usize, colunas: usize, vk: VIRTUAL_KEY) -> usize {
    let d: isize = match vk {
        VK_LEFT => -1,
        VK_RIGHT => 1,
        VK_UP => -(colunas as isize),
        VK_DOWN => colunas as isize,
        VK_HOME => -(n as isize),
        _ => n as isize,
    };
    (i as isize + d).clamp(0, n.saturating_sub(1) as isize) as usize
}

fn tecla(hwnd: HWND, vk: VIRTUAL_KEY) {
    let apertada = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    let (ctrl, shift) = (apertada(VK_CONTROL), apertada(VK_SHIFT));
    let Some(agir) = com(|j| {
        j.invalidar();
        match vk {
            VK_ESCAPE => {
                if !j.v.busca.is_empty() {
                    j.v.busca.clear();
                } else if std::mem::take(&mut j.v.buscando) {
                } else if std::mem::take(&mut j.v.config) || std::mem::take(&mut j.v.na_steam) {
                    j.v.foco = None;
                } else {
                    return Some(Id::Fechar);
                }
                None
            }
            VIRTUAL_KEY(0x46) if ctrl => {
                (j.v.config, j.v.na_steam, j.v.aba, j.v.buscando, j.v.foco) = (false, false, 0, true, Some(Id::Busca));
                None
            }
            VK_TAB => {
                j.v.foco = proximo_foco(&j.ui.hits, j.v.foco, shift);
                j.v.buscando = j.v.foco == Some(Id::Busca);
                j.v.seguir = true;
                None
            }
            VK_RETURN | VK_SPACE if !(j.v.buscando && vk == VK_SPACE) => match j.v.foco {
                Some(Id::Coluna(i)) => {
                    j.passo(i, 1);
                    None
                }
                // Enter ou Espaço na grade (ou sem foco) aplica
                None | Some(Id::Linha(_) | Id::Busca) if j.v.na_grade() => Some(Id::Botao(desenho::APLICAR)),
                f => f,
            },
            VK_DELETE if j.v.na_grade() && !j.v.buscando => Some(Id::Botao(desenho::REMOVER)),
            VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END => {
                if let Some(Id::Coluna(i)) = j.v.foco {
                    match vk {
                        VK_LEFT => j.passo(i, -1),
                        VK_RIGHT => j.passo(i, 1),
                        _ => {
                            let n = desenho::linhas(&j.v).len();
                            j.v.foco = Some(Id::Coluna(andar(i, n, 1, vk)));
                            j.v.seguir = true;
                        }
                    }
                } else if j.v.na_grade() {
                    let lista = j.v.visiveis();
                    if !lista.is_empty() {
                        let i = lista.iter().position(|&i| j.v.papeis[i].papel.id == j.v.sel);
                        let n = i.map_or(0, |i| andar(i, lista.len(), j.v.colunas, vk));
                        let id = j.v.papeis[lista[n]].papel.id.clone();
                        j.escolher(id);
                        (j.v.foco, j.v.buscando, j.v.seguir) = (Some(Id::Linha(0)), false, true);
                    }
                }
                None
            }
            _ => None,
        }
    })
    .flatten() else {
        return;
    };
    acionar(hwnd, agir);
}

/// Mostra a galeria; abre a thread dela se ainda não existe.
pub fn abrir(_accent: Color) {
    match ABERTA.compare_exchange(0, -1, Ordering::SeqCst, Ordering::SeqCst) {
        Ok(_) => {
            if std::thread::Builder::new().name("papel-galeria".into()).spawn(executar).is_err() {
                ABERTA.store(0, Ordering::SeqCst);
            }
        }
        // só posta: uma galeria travada não pode segurar a ilha
        Err(h) if h > 0 => acordar(h, WM_FRENTE),
        Err(_) => {}
    }
}

/// `--papeis`: só a galeria, sem a ilha (e sem o mutex dela), para testar.
pub fn rodar() {
    if std::env::var_os("ILHOTA_DIR").is_none() {
        crate::log("papel: --papeis é só para testes e exige ILHOTA_DIR");
        return;
    }
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    ABERTA.store(-1, Ordering::SeqCst);
    executar();
    guarda::encerrar(); // sem a ilha: fecha o motor que esta janela abriu e grava o que falta
}

fn executar() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    if let Err(e) = criar() {
        crate::log(&format!("papel: a galeria não abriu: {e:?}"));
    } else {
        let mut msg = MSG::default();
        unsafe {
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
    ABERTA.store(0, Ordering::SeqCst);
}

fn criar() -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let ico = crate::icon::hicon(GetSystemMetrics(SM_CXICON).max(32));
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("IlhotaPapeis"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: ico.unwrap_or_default(),
            ..Default::default()
        };
        if RegisterClassW(&wc) == 0 {
            if let Some(i) = ico {
                let _ = DestroyIcon(i);
            }
        }
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST), &mut mi);
        let work = mi.rcWork;
        let dpi = windows::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0;
        let (w, h) = (((LARGURA * dpi) as i32).min(work.right - work.left), ((ALTURA * dpi) as i32).min(work.bottom - work.top));
        let (x, y) = (work.left + (work.right - work.left - w) / 2, work.top + (work.bottom - work.top - h) / 2);
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, w!("IlhotaPapeis"), w!("Papéis de parede · Ilhota"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h, None, None, hinst, None)?;
        let escuro = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &escuro as *const _ as _, 4);
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let palco = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_CHILD | WS_CLIPCHILDREN, 0, 0, 16, 9, hwnd, None, hinst, None)?;
        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let r = match Renderer::new((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1), s, "Segoe UI Variable Text") {
            Ok(r) => r,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };

        // miniaturas: uma de cada vez; a thread acaba quando a janela solta o canal
        let (fotos, pedidos) = channel::<String>();
        let (avisar, chegou) = channel();
        let (respostas, alvo) = (avisar.clone(), hwnd.0 as isize);
        std::thread::spawn(move || {
            for id in pedidos {
                // galeria fechada: o resto da fila não interessa
                if !IsWindow(HWND(alvo as _)).as_bool() {
                    break;
                }
                if fotografar(&id) && respostas.send(Chegou::Foto(id)).is_ok() {
                    acordar(alvo, WM_CHEGOU);
                }
            }
        });

        let agora = Instant::now();
        let v = Vista { estado: guarda::estado(), situacao: guarda::situacao(), ..Default::default() };
        let mut j = Janela { hwnd, palco, ui: Ui::new(r), v, previa: None, previa_falhou: String::new(), reler: 0, arrasto: None, gravado: agora, apertado: None, fotos, pedidas: BTreeSet::new(), avisar, chegou, copiando: false, pedindo_catalogo: false, cancelar: Default::default(), aviso_ate: agora };
        j.listar();
        // procurar na Steam lê muitas pastas: fora da interface
        let (avisar, alvo) = (j.avisar.clone(), hwnd.0 as isize);
        std::thread::spawn(move || {
            let _ = avisar.send(Chegou::Steam(steam::da_steam(&crate::games::steam_libraries())));
            acordar(alvo, WM_CHEGOU);
        });
        JANELA.with(|x| *x.borrow_mut() = Some(Rc::new(RefCell::new(j))));
        ABERTA.store(hwnd.0 as isize, Ordering::SeqCst);
        DragAcceptFiles(hwnd, true);
        SetTimer(hwnd, 1, TIQUE_MS, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    Ok(())
}

fn marcar_hover(id: impl FnOnce(&Janela) -> Option<Id>) {
    com(|j| {
        let a = id(j);
        if a != j.ui.hover {
            j.ui.hover = a;
            j.invalidar();
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    let da_tela = || {
        let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
        let _ = ScreenToClient(hwnd, &mut pt);
        (pt.x as f32, pt.y as f32)
    };
    match msg {
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            com(|j| {
                desenho::desenhar(&mut j.ui, &mut j.v);
                let _ = j.ui.r.present_dc(hdc);
                j.cuidar_da_previa();
            });
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER => {
            com(|j| j.tique());
            return LRESULT(0);
        }
        WM_CHEGOU => {
            let falhas = com(|j| j.receber()).unwrap_or_default();
            if !falhas.is_empty() {
                mensagem(hwnd, &format!("Não entraram:\n\n{}", falhas.join("\n")), MB_OK | MB_ICONWARNING);
            }
            return LRESULT(0);
        }
        WM_FRENTE => {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
            return LRESULT(0);
        }
        WM_DROPFILES => {
            let d = HDROP(wp.0 as _);
            let mut arquivos = Vec::new();
            for i in 0..DragQueryFileW(d, u32::MAX, None) {
                let mut nome = vec![0u16; DragQueryFileW(d, i, None) as usize + 1];
                let n = DragQueryFileW(d, i, Some(&mut nome)) as usize;
                arquivos.push(PathBuf::from(String::from_utf16_lossy(&nome[..n])));
            }
            DragFinish(d);
            let _ = SetForegroundWindow(hwnd);
            adicionar(hwnd, arquivos);
            return LRESULT(0);
        }
        WM_SIZE => {
            com(|j| {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                if wp.0 as u32 == SIZE_MINIMIZED {
                    j.parar_previa();
                } else {
                    let _ = j.ui.r.resize((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
                    j.invalidar();
                }
            });
        }
        WM_NCCALCSIZE if wp.0 != 0 => {
            // sem a barra de título do Windows: a nossa fica no lugar dela
            let params = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
            let top = params.rgrc[0].top;
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            params.rgrc[0].top = top;
            if IsZoomed(hwnd).as_bool() {
                params.rgrc[0].top += borda(hwnd);
            }
            return r;
        }
        WM_NCHITTEST => {
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            if r.0 as u32 != HTCLIENT {
                return r;
            }
            let (x, y) = da_tela();
            if !IsZoomed(hwnd).as_bool() && y < borda(hwnd) as f32 {
                return LRESULT(HTTOP as isize);
            }
            // a faixa do título, fora dos botões, arrasta a janela
            let titulo = com(|j| y < desenho::TITULO_H * j.ui.r.scale && j.ui.id_em(x, y).is_none());
            return if titulo == Some(true) { LRESULT(HTCAPTION as isize) } else { r };
        }
        WM_GETMINMAXINFO => {
            let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
            let mmi = &mut *(lp.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize = POINT { x: (MIN_L * s) as i32, y: (MIN_A * s) as i32 };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            com(|j| {
                j.ui.r.set_scale((GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0));
                j.invalidar();
            });
            return LRESULT(0);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let (x, y) = xy();
            let _ = SetFocus(hwnd);
            clique(hwnd, x, y, msg == WM_LBUTTONDBLCLK);
        }
        WM_LBUTTONUP => {
            let (x, y) = xy();
            match com(|j| {
                let a = j.arrasto.take();
                if let Some(Id::Item(n)) = a {
                    j.arrastar_barra((n / 32) as usize, x, true);
                }
                (a, j.apertado.take().filter(|a| j.ui.id_em(x, y) == Some(*a)))
            }) {
                Some((Some(_), _)) => {
                    let _ = ReleaseCapture();
                }
                Some((None, Some(id @ (Id::Minimizar | Id::Fechar)))) => acionar(hwnd, id),
                _ => {}
            }
        }
        WM_CAPTURECHANGED => {
            com(|j| j.arrasto = None);
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            com(|j| match j.arrasto {
                Some(Id::Item(n)) => j.arrastar_barra((n / 32) as usize, x, false),
                Some(Id::Barra(n)) => {
                    if n == 0 { j.v.grade.arrastar(y) } else { j.v.lado.arrastar(y) }
                    j.invalidar();
                }
                _ => {}
            });
            marcar_hover(|j| j.ui.id_em(x, y));
            let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut tme);
        }
        WM_MOUSELEAVE => marcar_hover(|_| None),
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32;
            let (x, _) = da_tela();
            com(|j| {
                let passo = -d / 120.0 * 70.0 * j.ui.r.scale;
                if j.v.na_grade() && x > j.ui.r.width as f32 - 356.0 * j.ui.r.scale { j.v.lado.rolar(passo) } else { j.v.grade.rolar(passo) }
                j.invalidar();
            });
        }
        WM_CHAR => {
            let ch = wp.0 as u32;
            com(|j| {
                // digitar em qualquer lugar da aba Instalados já procura
                if !j.v.na_grade() || !(ch > 0x20 || j.v.buscando && (ch == 0x20 || ch == 0x08 || ch == 0x16)) {
                    return;
                }
                let mut caret = j.v.busca.chars().count();
                crate::edit_char(&mut j.v.busca, &mut caret, ch);
                j.v.buscando = true;
                j.v.foco = Some(Id::Busca);
                if let Some(&i) = j.v.visiveis().first() {
                    if !j.v.visiveis().iter().any(|&i| j.v.papeis[i].papel.id == j.v.sel) {
                        let id = j.v.papeis[i].papel.id.clone();
                        j.escolher(id);
                    }
                }
                j.v.grade.pos = 0.0;
                j.invalidar();
            });
        }
        WM_KEYDOWN => tecla(hwnd, VIRTUAL_KEY(wp.0 as u16)),
        WM_CLOSE => {
            com(|j| {
                j.cancelar.store(true, Ordering::SeqCst);
                j.parar_previa();
            });
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            let fora = JANELA.with(|j| j.try_borrow_mut().ok().and_then(|mut j| j.take()));
            drop(fora);
            PostQuitMessage(0);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Espessura da borda de redimensionar (em pixels da janela).
unsafe fn borda(hwnd: HWND) -> i32 {
    let dpi = GetDpiForWindow(hwnd);
    windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CYFRAME, dpi) + windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Rect;

    #[test]
    fn foco_e_setas() {
        let r = Rect::default();
        let hits = [(r, Id::Busca), (r, Id::Linha(0)), (r, Id::Linha(1)), (r, Id::Coluna(0)), (r, Id::Alterna(0)), (r, Id::Fechar)];
        assert_eq!(proximo_foco(&hits, None, false), Some(Id::Busca));
        assert_eq!(proximo_foco(&hits, Some(Id::Linha(0)), false), Some(Id::Coluna(0)));
        assert_eq!(proximo_foco(&hits, Some(Id::Busca), true), Some(Id::Coluna(0)));
        assert_eq!((andar(1, 7, 3, VK_DOWN), andar(5, 7, 3, VK_DOWN), andar(0, 7, 3, VK_LEFT), andar(2, 7, 3, VK_END)), (4, 6, 0, 6));
    }

    #[test]
    fn aplicar_liga_o_motor_e_limpa_o_problema() {
        let mut e = Estado::default();
        e.geral.pausado = true;
        e.problemas.insert("neve".into());
        aplicar_em(&mut e, "neve", &["A".into(), "B".into()]);
        assert!(e.ligado && !e.geral.pausado && e.problemas.is_empty());
        assert_eq!(e.monitores.values().filter(|v| *v == "neve").count(), 2);
    }
}
