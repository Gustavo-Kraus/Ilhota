//! Janela das Páginas no Linux: entrega os eventos para `logica.rs` e mostra menus e avisos.

use super::armazem;
use super::cores::Pal;
use super::desenho::{ALTURA, LARGURA, LARGURA_MIN};
use super::logica::{nome_png, Aberta, Clique, Comando, Doc, Estado};
use super::modelo::Tipo as TipoPagina;
use super::quadro::e_extensao_de_imagem;
use super::quadro_gesto::{Cursor as CursorQuadro, Mods};
use crate::linux::janelas::{self, Botao, Conteudo, Cursor, Cx, Evento, Janela, Opcoes, Tipo};
use crate::linux::menu::{escolher_tipo, salvar_arquivo, Confirma, Item, Menu, Resposta};
use crate::linux::terminal;
use crate::render::Renderer;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CHAVE: &str = "paginas";

const T_GRAVAR: u32 = 1;
const T_PISCA: u32 = 2;
/// Escrevendo sem parar, grava mesmo assim a cada tanto.
const GRAVAR_NO_MAXIMO: Duration = Duration::from_secs(3);
/// Depois disto sem ninguém mexer o cursor fica aceso e parado: 0 % de CPU.
const PISCA_POR: Duration = Duration::from_secs(10);

const A_DIALOGO: u32 = 1;
const A_SALVAR: u32 = 2;
const A_TEMA: u32 = 3;

const C_FECHAR: u32 = 1;
const C_SUBSTITUIR: u32 = 2;

/// Resposta do seletor de arquivos, que roda noutra thread: a página que pediu e o caminho.
static ESCOLHIDO: Mutex<Option<(String, bool, Option<PathBuf>)>> = Mutex::new(None);
/// O tema novo, à espera da thread das janelas.
static TEMA: Mutex<Option<Pal>> = Mutex::new(None);
/// Quem está esperando em `salvar_tudo`.
static SALVO: Mutex<Option<Sender<()>>> = Mutex::new(None);

struct Tela {
    e: Estado,
    menu: Option<Menu>,
    confirma: Option<Confirma>,
    /// Um seletor de arquivos por vez.
    escolhendo: bool,
    /// O PNG que já existe, à espera do "Substituir".
    destino: Option<PathBuf>,
    /// Meio ciclo da piscada; 0 = cursor sempre aceso.
    pisca_ms: u32,
    mexeu: Instant,
    /// Desde quando há mudança esperando para ser gravada.
    pendente: Option<Instant>,
    /// Fechar mesmo sem ter gravado.
    desistiu: bool,
    _trava: Option<std::fs::File>,
}

/// Só um programa por vez mexe nas páginas: dois gravariam um por cima do outro.
fn travar() -> Result<Option<std::fs::File>, ()> {
    let arq = crate::config::dir().join("paginas.trava");
    let _ = std::fs::create_dir_all(crate::config::dir());
    // sem poder criar o arquivo, abre sem trava: a gravação vai avisar do disco
    let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(arq) else { return Ok(None) };
    if unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(());
    }
    Ok(Some(f))
}

/// Mostra a janela; abre se ainda não existe.
pub fn abrir(pal: Pal) {
    let trava = if janelas::aberta(CHAVE) { Ok(None) } else { travar() };
    let Ok(trava) = trava else {
        crate::log("paginas: já estão abertas em outra Ilhota");
        return;
    };
    salvar_ao_ser_encerrado();
    let o = Opcoes { chave: CHAVE.into(), titulo: "Páginas · Ilhota".into(), largura: LARGURA as u32, altura: ALTURA as u32, min: (LARGURA_MIN as u32, 400), tipo: Tipo::Normal, fonte: String::new() };
    janelas::abrir(o, move |cx| {
        // as medidas de texto e as imagens moram neste; a tela é sempre a da janela
        let mut r = Renderer::new(1, 1, cx.s, "").expect("1x1 sempre cabe");
        (r.width, r.height) = (cx.w as i32, cx.h as i32);
        let ciclo = terminal::kde("kdeglobals", "KDE", "CursorBlinkRate").and_then(|v| v.parse().ok()).unwrap_or(1000u32);
        Box::new(Tela {
            e: Estado::novo(Doc::novo(armazem::pasta(), r), pal),
            menu: None,
            confirma: None,
            escolhendo: false,
            destino: None,
            pisca_ms: ciclo / 2,
            mexeu: Instant::now(),
            pendente: None,
            desistiu: false,
            _trava: trava,
        })
    });
}

/// O tema da ilha mudou: a janela aberta acompanha.
pub fn mudar_tema(pal: Pal) {
    if janelas::aberta(CHAVE) {
        *TEMA.lock().unwrap() = Some(pal);
        janelas::avisar(CHAVE, A_TEMA, 0, 0);
    }
}

/// Grava o que estiver pendente antes de o programa sair. Não chamar da thread das janelas.
pub fn salvar_tudo() {
    if !janelas::aberta(CHAVE) {
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    *SALVO.lock().unwrap() = Some(tx);
    janelas::avisar(CHAVE, A_SALVAR, 0, 0);
    let _ = rx.recv_timeout(Duration::from_secs(2));
}

/// Fim da sessão e atualização mandam SIGTERM: grava e só então deixa o sinal agir.
fn salvar_ao_ser_encerrado() {
    static CANO: std::sync::OnceLock<Option<std::io::PipeWriter>> = std::sync::OnceLock::new();
    extern "C" fn chegou(_: libc::c_int) {
        if let Some(Some(w)) = CANO.get() {
            unsafe { libc::write(w.as_raw_fd(), [0u8].as_ptr().cast(), 1) };
        }
    }
    CANO.get_or_init(|| {
        let (mut r, w) = std::io::pipe().ok()?;
        std::thread::Builder::new().name("encerrar".into()).stack_size(128 * 1024).spawn(move || {
            if std::io::Read::read_exact(&mut r, &mut [0]).is_ok() {
                salvar_tudo();
                unsafe {
                    libc::signal(libc::SIGTERM, libc::SIG_DFL);
                    libc::kill(libc::getpid(), libc::SIGTERM);
                }
            }
        }).ok()?;
        Some(w)
    });
    if matches!(CANO.get(), Some(Some(_))) {
        unsafe { libc::signal(libc::SIGTERM, chegou as extern "C" fn(libc::c_int) as libc::sighandler_t) };
    }
}

/// O endereço http(s) em volta do char `car`.
fn link_em(texto: &str, car: usize) -> Option<&str> {
    let b = texto.char_indices().nth(car).map_or(texto.len(), |(i, _)| i);
    let ini = texto[..b].rfind(char::is_whitespace).map_or(0, |i| i + texto[i..].chars().next().map_or(1, char::len_utf8));
    let fim = texto[b..].find(char::is_whitespace).map_or(texto.len(), |i| b + i);
    let palavra = &texto[ini..fim];
    let i = palavra.find("https://").or_else(|| palavra.find("http://"))?;
    // a pontuação da frase não é do endereço; o parêntese que ele mesmo abriu, é
    let mut l = &palavra[i..];
    while let Some(c) = l.chars().last() {
        let do_link = c == ')' && l.matches('(').count() >= l.matches(')').count();
        if do_link || !matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '}' | '"' | '\'' | '>') {
            break;
        }
        l = &l[..l.len() - c.len_utf8()];
    }
    (l.split_once("://")?.1.len() > 1).then_some(l)
}

fn mods(cx: &Cx) -> Mods {
    Mods { shift: cx.mods.shift, ctrl: cx.mods.ctrl, alt: cx.mods.alt }
}

impl Tela {
    fn avisar(&mut self, m: &str) {
        let mut c = m.chars();
        let m: String = c.next().into_iter().flat_map(char::to_uppercase).chain(c).collect();
        self.confirma = Some(Confirma::aviso("Páginas", &m));
        self.e.sujo = true;
    }

    fn comando(&mut self, c: Comando, cx: &mut Cx) {
        match c {
            Comando::Colar => cx.colar(),
            Comando::Copiar | Comando::Recortar => {
                let t = self.e.d.texto_selecionado();
                // só apaga o recorte se ele foi mesmo para a área de transferência
                if !t.is_empty() && crate::set_clipboard(&t) && c == Comando::Recortar {
                    let editou = self.e.d.executar(Comando::ApagarAtras);
                    self.e.mudou(editou);
                }
            }
            _ => {
                let editou = self.e.d.executar(c);
                self.e.mudou(editou);
            }
        }
    }

    fn colou(&mut self, c: Conteudo) {
        // a resposta pode chegar com um bloco ou uma página na mão
        if self.e.arrastando_item() {
            return;
        }
        let imagens: Vec<&PathBuf> = c.arquivos.iter().filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(e_extensao_de_imagem)).collect();
        if matches!(self.e.d.aberta, Aberta::Desenho { .. }) && !self.e.d.tem_cursor() {
            if !imagens.is_empty() {
                return imagens.into_iter().for_each(|p| self.por_imagem(p));
            }
            if let (Some(png), None) = (&c.png, &c.texto) {
                // pasta só deste usuário, na memória
                let pasta = std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
                let tmp = pasta.join(format!("ilhota-colada-{}.png", std::process::id()));
                match std::fs::write(&tmp, png) {
                    Ok(()) => self.por_imagem(&tmp),
                    Err(e) => self.avisar(&format!("não consegui colar a imagem ({e})")),
                }
                let _ = std::fs::remove_file(&tmp);
                return;
            }
        }
        match c.texto {
            Some(t) => {
                let editou = self.e.d.colar(&t);
                self.e.mudou(editou);
            }
            None if c.png.is_some() || !imagens.is_empty() => self.avisar("imagens só entram nas páginas de desenho."),
            None => {}
        }
    }

    fn por_imagem(&mut self, p: &Path) {
        let r = self.e.d.inserir_imagem(p);
        self.e.mudou(r.is_ok());
        if let Err(m) = r {
            self.avisar(&m);
        }
    }

    /// Abre o seletor do sistema noutra thread; a resposta volta em `A_DIALOGO`.
    fn escolher(&mut self, f: impl FnOnce() -> Option<PathBuf> + Send + 'static, exportar: bool) {
        let id = self.e.id().to_string();
        self.escolhendo = std::thread::Builder::new().name("seletor".into()).spawn(move || {
            let p = f();
            *ESCOLHIDO.lock().unwrap() = Some((id, exportar, p));
            janelas::avisar(CHAVE, A_DIALOGO, 0, 0);
        }).is_ok();
    }

    fn escolheu(&mut self) {
        self.escolhendo = false;
        let Some((id, exportar, Some(p))) = ESCOLHIDO.lock().unwrap().take() else { return };
        // a página pode ter sido trocada enquanto o seletor estava aberto
        if self.e.id() != id {
            return;
        }
        if !exportar {
            return self.por_imagem(&p);
        }
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) {
            return self.exportar(&p);
        }
        let mut com = p.into_os_string();
        com.push(".png");
        let p = PathBuf::from(com);
        if p.exists() {
            // o seletor só perguntou pelo nome sem a extensão
            let nome = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            self.confirma = Some(Confirma::nova(C_SUBSTITUIR, "Substituir arquivo", &format!("\"{nome}\" já existe nessa pasta. Substituir?"), "Substituir", true));
            self.destino = Some(p);
            self.e.sujo = true;
        } else {
            self.exportar(&p);
        }
    }

    // shortcut: exporta na thread das janelas (um desenho enorme segura as outras por um instante)
    fn exportar(&mut self, p: &Path) {
        if let Err(m) = self.e.d.exportar(p) {
            self.avisar(&m);
        }
    }

    fn clicou(&mut self, x: f32, y: f32, m: Mods, duplo: bool) {
        match self.e.apertar(x, y, m, duplo) {
            Clique::Nada | Clique::Capturar => {}
            Clique::Menu => {
                self.menu = Some(Menu::abrir(x, y, vec![Item::novo(1, "Página de texto").icone('\u{E7C3}'), Item::novo(2, "Desenho").icone('\u{E70B}')]));
                self.e.sujo = true;
            }
            Clique::Exportar | Clique::Imagem if self.escolhendo => {}
            Clique::Exportar if self.e.d.a_exportar().is_empty() => self.avisar("Não há nada para exportar."),
            Clique::Exportar => {
                let nome = nome_png(&self.e.d.pagina_aberta().titulo);
                self.escolher(move || salvar_arquivo("Exportar o desenho", &nome, "Imagem PNG", &["*.png"]), true);
            }
            Clique::Imagem => self.escolher(|| escolher_tipo("Escolher a imagem", "Imagens", &["*.[pP][nN][gG]", "*.[jJ][pP][gG]", "*.[jJ][pP][eE][gG]", "*.[bB][mM][pP]"]), false),
        }
    }

    /// Ctrl+clique num endereço do texto.
    fn abrir_link(&mut self, x: f32, y: f32) -> bool {
        let Some((l, car)) = self.e.texto_em(x, y) else { return false };
        let Some(u) = link_em(&l, car) else { return false };
        let mut c = std::process::Command::new("xdg-open");
        c.arg(u);
        if let Err(e) = terminal::soltar(c) {
            self.avisar(&format!("não consegui abrir o endereço ({e})"));
        }
        true
    }

    /// Cumpre o que a lógica pediu.
    fn cumprir(&mut self, cx: &mut Cx) {
        if let Some(m) = self.e.d.aviso.take() {
            self.avisar(&m);
        }
        match self.e.gravar_em.take() {
            Some(Some(ms)) => {
                // a primeira mudança conta o prazo máximo; as seguintes só adiam até ele
                let desde = *self.pendente.get_or_insert_with(Instant::now);
                if desde.elapsed() + Duration::from_millis(ms as u64) < GRAVAR_NO_MAXIMO || ms > 1000 {
                    cx.timer(T_GRAVAR, ms);
                }
            }
            Some(None) => {
                self.pendente = None;
                cx.parar_timer(T_GRAVAR);
            }
            None => {}
        }
        match self.e.pisca.take() {
            Some(true) if self.pisca_ms > 0 => {
                self.mexeu = Instant::now();
                cx.timer(T_PISCA, self.pisca_ms);
            }
            Some(_) => cx.parar_timer(T_PISCA),
            None => {}
        }
        if std::mem::take(&mut self.e.sujo) {
            cx.redesenhar();
        }
    }
}

impl Janela for Tela {
    fn desenhar(&mut self, r: &mut Renderer, _: &mut Cx) {
        self.e.d.r.troca_tela(r);
        self.e.desenhar();
        self.e.d.r.troca_tela(r);
        if let Some(m) = &mut self.menu {
            m.desenhar(r, self.e.pal.destaque);
        }
        if let Some(c) = &mut self.confirma {
            c.desenhar(r, self.e.pal.destaque);
        }
    }

    fn evento(&mut self, ev: Evento, cx: &mut Cx) {
        let m = mods(cx);
        match ev {
            // estes valem mesmo com um menu ou uma pergunta por cima
            Evento::Tamanho => {
                let r = &mut self.e.d.r;
                r.set_scale(cx.s);
                (r.width, r.height) = (cx.w as i32, cx.h as i32);
                self.e.sujo = true;
            }
            Evento::Timer(T_GRAVAR) => {
                self.e.gravar();
            }
            Evento::Timer(T_PISCA) => {
                if self.mexeu.elapsed() < PISCA_POR || !self.e.d.v.cursor_visivel {
                    self.e.piscar();
                } else {
                    cx.parar_timer(T_PISCA);
                }
            }
            Evento::Foco(f) => {
                if !f {
                    self.menu = None;
                }
                self.e.focar(f);
            }
            Evento::Aviso(A_DIALOGO, ..) => self.escolheu(),
            Evento::Aviso(A_TEMA, ..) => {
                if let Some(p) = TEMA.lock().unwrap().take() {
                    self.e.mudar_tema(p);
                }
            }
            Evento::Aviso(A_SALVAR, ..) => {
                self.e.encerrar();
                if let Some(t) = SALVO.lock().unwrap().take() {
                    let _ = t.send(());
                }
            }
            ev if self.confirma.is_some() => {
                let Some(c) = &mut self.confirma else { return };
                let id = c.id;
                if let Some(sim) = c.evento(&ev, cx) {
                    self.confirma = None;
                    match id {
                        C_FECHAR if sim => {
                            self.desistiu = true;
                            cx.fechar();
                        }
                        C_SUBSTITUIR => {
                            if let Some(p) = self.destino.take().filter(|_| sim) {
                                self.exportar(&p);
                            }
                        }
                        _ => {}
                    }
                }
            }
            ev if self.menu.is_some() => {
                let Some(menu) = &mut self.menu else { return };
                match menu.evento(&ev, cx) {
                    Resposta::Nada => {}
                    Resposta::Fechou => self.menu = None,
                    Resposta::Escolheu(id) => {
                        self.menu = None;
                        self.e.criar_pagina(if id == 1 { TipoPagina::Texto } else { TipoPagina::Desenho });
                    }
                }
            }
            Evento::Mover { x, y } => {
                self.e.mexer(x, y, m);
                self.ponteiro(x, y, cx);
            }
            Evento::Sair => self.e.sair(),
            Evento::Apertar { x, y, botao: Botao::Esq, cliques } => {
                if !(m.ctrl && self.abrir_link(x, y)) {
                    self.clicou(x, y, m, cliques == 2);
                }
                self.ponteiro(x, y, cx);
            }
            Evento::Apertar { x, y, botao: Botao::Dir, .. } => self.e.menu_da_pagina(x, y),
            Evento::Apertar { x, y, botao: Botao::Meio, .. } => {
                self.e.apertar_meio(x, y, m);
                self.ponteiro(x, y, cx);
            }
            Evento::Soltar { x, y, botao: b @ (Botao::Esq | Botao::Meio) } => {
                self.e.soltar(b == Botao::Meio, x, y, m);
                self.ponteiro(x, y, cx);
            }
            Evento::Roda { x, y, dx, dy } => {
                if dy != 0.0 {
                    self.e.roda(x, y, dy, m);
                }
                // o desenho também anda de lado (touchpad)
                if dx != 0.0 && matches!(self.e.d.aberta, Aberta::Desenho { .. }) && !m.ctrl {
                    self.e.roda(x, y, -dx, Mods { shift: true, ..m });
                }
            }
            // 0 = tecla sem código do Windows (Shift, Ctrl, acentos): o texto chega em `Letra`
            Evento::Tecla { vk, .. } if vk != 0 => {
                if let Some(c) = self.e.teclar(vk as u16, m, false) {
                    self.comando(c, cx);
                }
            }
            Evento::TeclaSolta { vk } if vk != 0 => {
                self.e.teclar(vk as u16, m, true);
            }
            Evento::Letra(c) => {
                if !self.e.arrastando_item() && self.e.d.letra(c) {
                    self.e.mudou(true);
                }
            }
            Evento::Colou(c) => self.colou(c),
            _ => {}
        }
        self.cumprir(cx);
    }

    fn fechando(&mut self, cx: &mut Cx) -> bool {
        if self.e.encerrar() || self.desistiu {
            return true;
        }
        self.e.d.aviso = None;
        self.menu = None;
        self.confirma = Some(Confirma::nova(C_FECHAR, "Não consegui gravar a página", "Fechar mesmo assim e perder as últimas mudanças? O motivo está no ilhota.log.", "Fechar", true));
        self.e.sujo = true;
        self.cumprir(cx);
        false
    }
}

impl Tela {
    fn ponteiro(&mut self, x: f32, y: f32, cx: &mut Cx) {
        cx.cursor(match self.e.cursor(x, y) {
            _ if self.menu.is_some() || self.confirma.is_some() => Cursor::Default,
            CursorQuadro::Seta => Cursor::Default,
            CursorQuadro::Texto => Cursor::Text,
            CursorQuadro::Cruz => Cursor::Crosshair,
            CursorQuadro::Mao => Cursor::Pointer,
            CursorQuadro::MaoFechada => Cursor::Grabbing,
            CursorQuadro::Mover => Cursor::Move,
            CursorQuadro::Ns => Cursor::NsResize,
            CursorQuadro::Lo => Cursor::EwResize,
            CursorQuadro::NeSo => Cursor::NeswResize,
            CursorQuadro::NoSe => Cursor::NwseResize,
        });
    }
}

#[cfg(test)]
mod testes {
    use super::link_em;

    #[test]
    fn acha_so_enderecos_http() {
        let t = "é aqui: https://a.com/x?y=1. (http://b.org) file:///etc ftp://c javascript:x https://";
        let em = |s: &str| link_em(t, t[..t.find(s).unwrap()].chars().count() + 1);
        assert_eq!(em("https://a"), Some("https://a.com/x?y=1"));
        assert_eq!(em("(http"), Some("http://b.org"));
        for s in ["aqui", "file", "ftp", "java"] {
            assert_eq!(em(s), None, "{s}");
        }
        assert_eq!(link_em(t, t.chars().count()), None);
        assert_eq!(link_em("", 0), None);
        assert_eq!(link_em("(https://x.org/Ilha_(b)), e", 3), Some("https://x.org/Ilha_(b)"));
    }
}
