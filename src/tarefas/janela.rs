//! Janela do gerenciador de tarefas: barra de título própria com a busca, abas,
//! barra de estado e a execução dos `Efeito`s das páginas. Uma só instância; os
//! dados vêm da thread de `coleta.rs` (que para quando a janela fecha).

use super::ajustes::{self, Ajustes, INTERVALOS};
use super::base::*;
use super::coleta::{Bateria, Coleta, Composicao, Disco, Ficha, Gpu, Proc, Rede, Totais};
use super::gravacao::{self, Gravador};
use super::pagina::{series, Dados, Efeito, ItemMenu, Pagina, AVISAR, WM_PAGINA};
use super::{monitor, paginas};
use crate::render::{Align, Color, Rect, Renderer};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::Ordering;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// Fora do windows-rs (feature de controles que não usamos).
const WM_MOUSELEAVE: u32 = 0x02A3;
/// A thread de coleta avisa que há amostra nova.
const WM_AMOSTRA: u32 = WM_APP + 1;
const LARGURA: f32 = 1280.0;
const ALTURA: f32 = 800.0;
const MIN_L: f32 = 1000.0;
const MIN_A: f32 = 640.0;
const TITULO_H: f32 = 48.0;
const PAGINA_Y: f32 = 87.0;
const STATUS_H: f32 = 31.0;
pub(super) const ICONE: &str = "ilhota:tarefas";

/// Tudo que aparece na janela, sem nada do Windows: o `--snapshot` usa o mesmo.
struct Casca {
    aba: usize,
    paginas: Vec<Box<dyn Pagina>>,
    dados: Dados,
    pausado: bool,
    fixada: bool,
    maximizada: bool,
    /// A busca está com o foco (Ctrl+F ou clique).
    buscando: bool,
}

impl Casca {
    fn nova(dados: Dados) -> Casca {
        Casca { aba: 0, paginas: paginas::todas(), dados, pausado: false, fixada: false, maximizada: false, buscando: false }
    }
}

/// Botões do canto: fixar, minimizar, maximizar, fechar.
fn botoes_janela(w: f32, s: f32) -> [(Rect, Id); 4] {
    let (cw, h) = ((46.0 * s).round(), (32.0 * s).round());
    let at = |k: usize| Rect::new(w - cw * (4 - k) as f32, 0.0, cw, h);
    [(at(0), Id::Fixar), (at(1), Id::Minimizar), (at(2), Id::Maximizar), (at(3), Id::Fechar)]
}

fn area_busca(w: f32, s: f32) -> Rect {
    let largura = (384.0 * s).min(w - 440.0 * s).max(160.0 * s).round();
    Rect::new(((w - largura) / 2.0).round(), (8.0 * s).round(), largura, (32.0 * s).round())
}

fn desenhar(ui: &mut Ui, c: &mut Casca) {
    let (w, h) = (ui.r.width as f32, ui.r.height as f32);
    ui.hits.clear();
    ui.r.begin();
    ui.r.round_rect(Rect::new(0.0, 0.0, w, h), 0.0, cor::FUNDO);
    titulo(ui, c, w);
    abas(ui, c, w);
    let (x, y) = (ui.px(13.0), ui.px(PAGINA_Y));
    let area = Rect::new(x, y, w - 2.0 * x, (h - y - ui.px(STATUS_H)).max(0.0));
    ui.r.push_clip(area);
    c.paginas[c.aba].desenhar(ui, area, &c.dados);
    ui.r.pop_clip();
    estado(ui, c, w, h);
}

fn titulo(ui: &mut Ui, c: &mut Casca, w: f32) {
    let s = ui.r.scale;
    let ic = Rect::new(ui.px(18.0), ui.px(13.0), ui.px(22.0), ui.px(22.0));
    ui.r.draw_image(ICONE, ic, 1.0);
    ui.texto("Gerenciador de tarefas", Rect::new(ui.px(50.0), ui.px(8.0), ui.px(220.0), ui.px(32.0)), 13.5, cor::TEXTO, Align::Left);

    // página sem busca não mostra a caixa
    if c.paginas[c.aba].dica_busca().is_some() {
        let cx = area_busca(w, s);
        ui.moldura(cx, 5.0, cor::CARTAO, cor::BORDA);
        ui.hit(cx, Id::Busca);
        if c.buscando {
            let um = ui.px(2.0);
            ui.r.round_rect(Rect::new(cx.x + um, cx.y + cx.h - um, cx.w - 2.0 * um, um), um / 2.0, cor::DESTAQUE);
        }
        ui.icone('\u{E721}', Rect::new(cx.x + ui.px(10.0), cx.y, ui.px(18.0), cx.h), 13.0, cor::TEXTO2);
        let pag = &mut c.paginas[c.aba];
        let dica = pag.dica_busca();
        let texto = pag.busca().map(|t| t.clone()).unwrap_or_default();
        let tr = Rect::new(cx.x + ui.px(34.0), cx.y, cx.w - ui.px(96.0), cx.h);
        if texto.is_empty() {
            ui.texto(dica.unwrap_or("Pesquisar"), tr, 13.0, cor::TEXTO3, Align::Left);
        } else {
            ui.texto(&texto, tr, 13.0, cor::TEXTO, Align::Left);
        }
        if c.buscando && dica.is_some() {
            let tw = ui.largura(&texto, 13.0).min(tr.w);
            ui.r.round_rect(Rect::new(tr.x + tw, cx.y + ui.px(8.0), ui.px(1.0), cx.h - ui.px(16.0)), 0.0, cor::TEXTO);
        }
        let atalho = Rect::new(cx.x + cx.w - ui.px(52.0), cx.y + ui.px(6.0), ui.px(43.0), cx.h - ui.px(12.0));
        ui.moldura(atalho, 3.0, cor::CARTAO, cor::BORDA);
        ui.texto("Ctrl+F", atalho, 11.0, cor::TEXTO2, Align::Center);
    }

    for (rc, id) in botoes_janela(w, s) {
        if ui.sobre(id) {
            ui.r.round_rect(rc, 0.0, if id == Id::Fechar { [0.77, 0.17, 0.11, 1.0] } else { cor::HOVER_FORTE });
        }
        let glifo = match id {
            Id::Fixar if c.fixada => '\u{E840}',
            Id::Fixar => '\u{E718}',
            Id::Minimizar => '\u{E921}',
            Id::Maximizar if c.maximizada => '\u{E923}',
            Id::Maximizar => '\u{E922}',
            _ => '\u{E8BB}',
        };
        let tam = if id == Id::Fixar { 13.0 } else { 10.0 };
        ui.icone(glifo, rc, tam, if id == Id::Fixar && c.fixada { cor::DESTAQUE } else { cor::TEXTO });
        ui.hit(rc, id);
    }
}

fn abas(ui: &mut Ui, c: &Casca, w: f32) {
    let mut x = ui.px(11.0);
    for (i, nome) in paginas::ABAS.iter().enumerate() {
        let tw = ui.largura(nome, 13.0).ceil() + ui.px(28.0);
        let rc = Rect::new(x, ui.px(49.0), tw, ui.px(31.0));
        let id = Id::Aba(i);
        let marcada = c.aba == i;
        if !marcada && ui.sobre(id) {
            let raio = ui.px(5.0);
            ui.r.round_rect(rc, raio, cor::HOVER);
        }
        if marcada {
            ui.forte(nome, rc, 13.0, cor::TEXTO, Align::Center);
            let (lw, lh) = (ui.px(16.0), ui.px(3.0));
            ui.r.round_rect(Rect::new((x + (tw - lw) / 2.0).round(), ui.px(75.0), lw, lh), lh / 2.0, cor::DESTAQUE);
        } else {
            ui.texto(nome, rc, 13.0, cor::TEXTO2, Align::Center);
        }
        ui.hit(rc, id);
        x += tw;
    }
    let botoes = c.paginas[c.aba].botoes(&c.dados);
    let lado = ui.px(31.0);
    let mut bx = w - ui.px(13.0);
    for b in botoes.iter().rev() {
        let largura = if b.texto.is_empty() { lado } else { ui.largura(b.texto, 13.0).ceil() + ui.px(42.0) };
        bx -= largura;
        ui.botao_icone(Rect::new(bx, ui.px(49.0), largura, lado), b.icone, b.texto, Id::Botao(b.id), b.marcado, b.ativo);
        bx -= ui.px(5.0);
    }
}

fn estado(ui: &mut Ui, c: &Casca, w: f32, h: f32) {
    let t = &c.dados.tot;
    let cy = h - (ui.px(STATUS_H) / 2.0).round();
    let linha = |x: f32, largura: f32, ui: &Ui| Rect::new(x, cy - ui.px(11.0), largura, ui.px(22.0));
    let mut x = ui.px(17.0);
    x += ui.pilula(x, cy, &format!("v{}", c.dados.versao), cor::TEXTO2) + ui.px(20.0);
    // à direita: usuário, pausa e intervalo
    let usuario = if c.dados.admin { "Administrador" } else { "Usuário padrão" };
    let uw = ui.largura(usuario, 12.0).ceil() + ui.px(40.0);
    let ur = linha(w - ui.px(15.0) - uw, uw, ui);
    ui.moldura(ur, 11.0, cor::FUNDO, cor::BORDA);
    ui.icone('\u{EA18}', Rect::new(ur.x + ui.px(9.0), ur.y, ui.px(14.0), ur.h), 12.0, cor::TEXTO2);
    ui.texto(usuario, Rect::new(ur.x + ui.px(28.0), ur.y, ur.w - ui.px(28.0), ur.h), 12.0, cor::TEXTO2, Align::Left);

    let pr = linha(ur.x - ui.px(40.0), ui.px(24.0), ui);
    if ui.sobre(Id::Pausa) || c.pausado {
        let raio = ui.px(4.0);
        ui.r.round_rect(pr, raio, cor::HOVER_FORTE);
    }
    ui.icone(if c.pausado { '\u{E768}' } else { '\u{E769}' }, pr, 11.0, cor::TEXTO2);
    ui.hit(pr, Id::Pausa);

    let intervalo = INTERVALOS.iter().find(|(ms, _)| *ms == c.dados.intervalo_ms).map_or("1 s", |(_, n)| n);
    let rotulo = if c.pausado { "Atualização pausada".to_string() } else { format!("Atualiza a cada {intervalo}") };
    let iw = ui.largura(&rotulo, 12.0).ceil() + ui.px(40.0);
    let ir = linha(pr.x - ui.px(4.0) - iw, iw, ui);
    if ui.sobre(Id::Intervalo) {
        let raio = ui.px(11.0);
        ui.r.round_rect(ir, raio, cor::HOVER);
    }
    ui.r.circle(ir.x + ui.px(11.0), cy, 3.0 * ui.r.scale, if c.pausado { cor::TEXTO3 } else { cor::DESTAQUE });
    ui.texto(&rotulo, Rect::new(ir.x + ui.px(20.0), ir.y, iw, ir.h), 12.0, cor::TEXTO2, Align::Left);
    ui.icone('\u{E70E}', Rect::new(ir.x + ir.w - ui.px(17.0), ir.y, ui.px(12.0), ir.h), 7.0, cor::TEXTO2);
    ui.hit(ir, Id::Intervalo);

    let itens = [
        ("Threads", inteiro(t.threads as u64)),
        ("Identificadores", inteiro(t.identificadores as u64)),
        ("Em cache", bytes(t.em_cache as f64)),
        ("Pool paginado", bytes(t.pool_paginado as f64)),
        ("Tempo ligado", duracao(t.ligado_ha)),
    ];
    for (nome, valor) in itens {
        let (nw, vw) = (ui.largura(nome, 12.0).ceil(), ui.largura(&valor, 12.0).ceil());
        let total = nw + ui.px(5.0) + vw;
        // na janela estreita, o que não cabe fica de fora
        if x + total > ir.x - ui.px(12.0) {
            break;
        }
        let r = linha(x, nw + 2.0, ui);
        ui.texto(nome, r, 12.0, cor::TEXTO3, Align::Left);
        let r = linha(x + nw + ui.px(5.0), vw + 2.0, ui);
        ui.texto(&valor, r, 12.0, cor::TEXTO2, Align::Left);
        x += total + ui.px(20.0);
    }
}

struct Janela {
    hwnd: HWND,
    ui: Ui,
    casca: Casca,
    coleta: Coleta,
    gravador: Gravador,
    /// Barra de rolagem sendo arrastada.
    arrasto: Option<Id>,
    /// Onde o botão do mouse desceu: os botões da janela só agem se soltar no mesmo.
    apertado: Option<Id>,
}

thread_local! {
    static JANELA: RefCell<Option<(isize, Rc<RefCell<Janela>>)>> = const { RefCell::new(None) };
}

fn com<R>(hwnd: HWND, f: impl FnOnce(&mut Janela) -> R) -> Option<R> {
    let rc = JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().filter(|(h, _)| *h == hwnd.0 as isize).map(|(_, e)| e.clone())))?;
    let mut g = rc.try_borrow_mut().ok()?;
    Some(f(&mut g))
}

/// Entrega algo à página da aba atual; devolve (aba, resposta).
fn na_pagina<R>(hwnd: HWND, f: impl FnOnce(&mut dyn Pagina, &Dados) -> R) -> Option<(usize, R)> {
    com(hwnd, |j| {
        let c = &mut j.casca;
        (c.aba, f(c.paginas[c.aba].as_mut(), &c.dados))
    })
}

impl Janela {
    fn invalidar(&self) {
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn receber(&mut self) {
        let Some(a) = self.coleta.ultima.lock().ok().and_then(|mut s| s.take()) else { return };
        for (caminho, h) in a.icones {
            let h = HICON(h as _);
            self.ui.r.add_hicon(&caminho, h);
            crate::explorer::shell::destroy_icon(h);
        }
        let c = &mut self.casca;
        // o histórico continua com a tela pausada ou minimizada
        if c.dados.ajustes.gravar {
            self.gravador.somar(&a.procs, &a.tot);
            self.gravador.talvez_gravar(&gravacao::pasta(), c.dados.ajustes.retencao_dias);
        }
        if c.pausado {
            return;
        }
        c.dados.procs = a.procs;
        c.dados.tot = a.tot;
        c.dados.registrar();
        for p in &mut c.paginas {
            p.amostra(&c.dados);
        }
        // minimizada não redesenha
        if !unsafe { IsIconic(self.hwnd) }.as_bool() {
            self.invalidar();
        }
    }

    /// Leva as opções de `dados.ajustes` para a janela, a coleta e as páginas.
    fn aplicar_ajustes(&mut self) {
        let a = self.casca.dados.ajustes.clone();
        self.casca.dados.intervalo_ms = a.intervalo_ms;
        self.casca.fixada = a.sempre_no_topo;
        self.coleta.intervalo_ms.store(a.intervalo_ms, Ordering::Relaxed);
        for p in &mut self.casca.paginas {
            p.aplicar_ajustes(&a);
        }
    }

    fn ir_para(&mut self, aba: usize) {
        self.casca.aba = aba.min(self.casca.paginas.len() - 1);
        self.casca.buscando = false;
    }

    /// Texto digitado vai para a busca da página (se ela tiver).
    fn caractere(&mut self, ch: u32) {
        if !(ch >= 0x20 || ch == 0x08 || ch == 0x16) {
            return;
        }
        let p = &mut self.casca.paginas[self.casca.aba];
        match p.busca() {
            Some(t) => {
                let mut caret = t.chars().count();
                crate::edit_char(t, &mut caret, ch);
                p.buscou();
            }
            None => p.caractere(ch),
        }
        self.invalidar();
    }

    /// WM_KEYDOWN. `None` = não tratou.
    fn tecla(&mut self, vk: u16) -> Option<Efeito> {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        let n = self.casca.paginas.len();
        let aba = self.casca.aba;
        let p = &mut self.casca.paginas[aba];
        match vk {
            v if ctrl && v == VK_TAB.0 => self.ir_para((aba + if shift { n - 1 } else { 1 }) % n),
            v if ctrl && v == b'F' as u16 => self.casca.buscando = p.dica_busca().is_some(),
            v if v == VK_ESCAPE.0 => {
                let tinha = p.busca().is_some_and(|t| {
                    let tinha = !t.is_empty();
                    t.clear();
                    tinha
                });
                if tinha {
                    p.buscou();
                } else if !std::mem::take(&mut self.casca.buscando) {
                    return p.tecla(vk, ctrl, &self.casca.dados);
                }
            }
            _ => return p.tecla(vk, ctrl, &self.casca.dados),
        }
        Some(Efeito::Nada)
    }
}

/// Menu no ponteiro; devolve o item escolhido. Chamar fora do empréstimo.
fn menu(hwnd: HWND, itens: &[ItemMenu]) -> Option<u32> {
    if itens.is_empty() {
        return None;
    }
    unsafe {
        let _ = UpdateWindow(hwnd);
        let m = CreatePopupMenu().ok()?;
        for (k, i) in itens.iter().enumerate() {
            let mut f = if i.texto.is_empty() { MF_SEPARATOR } else { MF_STRING };
            if i.marcado {
                f |= MF_CHECKED;
            }
            if !i.ativo {
                f |= MF_GRAYED;
            }
            // posição+1: o 0 é "nada escolhido"
            let _ = AppendMenuW(m, f, k + 1, &HSTRING::from(i.texto.as_str()));
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let cmd = TrackPopupMenuEx(m, (TPM_RETURNCMD | TPM_LEFTBUTTON).0, pt.x, pt.y, hwnd, None).0 as usize;
        let _ = DestroyMenu(m);
        itens.get(cmd.checked_sub(1)?).map(|i| i.id)
    }
}

/// Executa o que a página pediu. Menu, pergunta e ação rodam fora do empréstimo
/// (os dois primeiros têm laço de mensagens próprio).
fn aplicar(hwnd: HWND, origem: usize, ef: Efeito) {
    match ef {
        Efeito::Nada => {}
        Efeito::Menu(itens) => {
            if let Some(id) = menu(hwnd, &itens) {
                if let Some(ef) = com(hwnd, |j| j.casca.paginas[origem].escolher(id, &j.casca.dados)) {
                    aplicar(hwnd, origem, ef);
                }
                lembrar(hwnd, origem);
            }
        }
        Efeito::Confirmar { titulo, texto, codigo } => {
            let r = unsafe { MessageBoxW(hwnd, &HSTRING::from(texto), &HSTRING::from(titulo), MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) };
            if r == IDYES {
                if let Some(ef) = com(hwnd, |j| j.casca.paginas[origem].confirmado(codigo, &j.casca.dados)) {
                    aplicar(hwnd, origem, ef);
                }
            }
        }
        Efeito::Executar { codigo, acao } => {
            let erro = acao();
            com(hwnd, |j| j.casca.paginas[origem].concluido(codigo, erro));
        }
        Efeito::Ajustar(f) => ajustar(hwnd, f),
        Efeito::Aba(i) => {
            com(hwnd, |j| j.ir_para(i));
        }
        Efeito::Abrir { aba, item } => {
            com(hwnd, |j| {
                j.ir_para(aba);
                j.casca.paginas[j.casca.aba].receber(item, &j.casca.dados);
            });
        }
        Efeito::SelecionarPid(pid) => {
            com(hwnd, |j| {
                j.ir_para(paginas::PROCESSOS);
                j.casca.paginas[paginas::PROCESSOS].selecionar_pid(pid, &j.casca.dados);
            });
        }
    }
    com(hwnd, |j| j.invalidar());
}

/// Grava a mudança nas opções e aplica na janela.
fn ajustar(hwnd: HWND, f: impl FnOnce(&mut Ajustes)) {
    let a = ajustes::mudar(&ajustes::pasta(), f);
    com(hwnd, |j| {
        let antes = std::mem::replace(&mut j.casca.dados.ajustes, a.clone());
        j.aplicar_ajustes();
        if a.retencao_dias != antes.retencao_dias {
            gravacao::limpar(&gravacao::pasta(), (gravacao::agora() + gravacao::fuso()).div_euclid(86400), a.retencao_dias);
        }
        j.invalidar();
    });
    // fora do empréstimo: os dois mandam mensagens para janelas
    fixar(hwnd, a.sempre_no_topo);
    monitor::aplicar(&a);
}

fn fixar(hwnd: HWND, no_topo: bool) {
    unsafe {
        let _ = SetWindowPos(hwnd, if no_topo { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

/// Depois de um clique: se a página mudou algo que deve continuar assim, grava.
fn lembrar(hwnd: HWND, aba: usize) {
    let Some(Some(novo)) = com(hwnd, |j| {
        let mut a = j.casca.dados.ajustes.clone();
        j.casca.paginas[aba].lembrar(&mut a);
        (a != j.casca.dados.ajustes).then_some(a)
    }) else {
        return;
    };
    ajustar(hwnd, |a| (a.visao, a.ocultar_sistema, a.painel) = (novo.visao, novo.ocultar_sistema, novo.painel));
}

fn clique(hwnd: HWND, x: f32, y: f32, duplo: bool) {
    let Some(id) = com(hwnd, |j| {
        let id = j.ui.id_em(x, y);
        j.casca.buscando = id == Some(Id::Busca) && j.casca.paginas[j.casca.aba].dica_busca().is_some();
        j.apertado = id;
        j.invalidar();
        id
    })
    .flatten() else {
        return;
    };
    match id {
        // os botões da janela agem ao soltar
        Id::Busca | Id::Fixar | Id::Minimizar | Id::Maximizar | Id::Fechar => {}
        Id::Aba(i) => {
            com(hwnd, |j| j.ir_para(i));
        }
        Id::Pausa => {
            com(hwnd, |j| j.casca.pausado = !j.casca.pausado);
        }
        Id::Intervalo => {
            let Some(atual) = com(hwnd, |j| j.casca.dados.intervalo_ms) else { return };
            let itens: Vec<ItemMenu> = INTERVALOS.iter().map(|(ms, n)| ItemMenu { marcado: *ms == atual, ..ItemMenu::novo(*ms as u32, n) }).collect();
            if let Some(ms) = menu(hwnd, &itens) {
                ajustar(hwnd, |a| a.intervalo_ms = ms as u64);
            }
        }
        Id::Barra(_) => {
            com(hwnd, |j| {
                j.arrasto = Some(id);
                j.casca.paginas[j.casca.aba].arrastar(id, x, y);
            });
            unsafe {
                SetCapture(hwnd);
            }
        }
        _ => {
            com(hwnd, |j| {
                j.casca.dados.ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                j.casca.dados.shift = unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
            });
            if let Some((aba, ef)) = na_pagina(hwnd, |p, d| if duplo { p.duplo(id, d) } else { p.clicar(id, d) }) {
                lembrar(hwnd, aba);
                aplicar(hwnd, aba, ef);
            }
        }
    }
}

fn botao_da_janela(hwnd: HWND, id: Id) {
    let comando = match id {
        Id::Minimizar => SC_MINIMIZE,
        Id::Maximizar if unsafe { IsZoomed(hwnd) }.as_bool() => SC_RESTORE,
        Id::Maximizar => SC_MAXIMIZE,
        Id::Fechar => SC_CLOSE,
        Id::Fixar => {
            if let Some(v) = com(hwnd, |j| !j.casca.fixada) {
                ajustar(hwnd, |a| a.sempre_no_topo = v);
            }
            return;
        }
        _ => return,
    };
    unsafe {
        let _ = PostMessageW(hwnd, WM_SYSCOMMAND, WPARAM(comando as usize), LPARAM(0));
    }
}

/// Mostra e foca a janela; abre se ainda não existe.
// a paleta é própria (escura, azul): o destaque escolhido nas configurações não entra aqui
pub fn abrir(_accent: Color) {
    if let Some(h) = JANELA.with(|j| j.try_borrow().ok().and_then(|j| j.as_ref().map(|(h, _)| *h))) {
        unsafe {
            let hwnd = HWND(h as _);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        return;
    }
    if let Err(e) = criar() {
        crate::log(&format!("tarefas: a janela não abriu: {e:?}"));
    }
}

thread_local! {
    static SOZINHA: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `--tarefas`: só o gerenciador, sem a ilha (e sem o mutex dela), para testar.
pub fn rodar() {
    if std::env::var_os("ILHOTA_DIR").is_none() {
        crate::log("tarefas: --tarefas é só para testes e exige ILHOTA_DIR");
        return;
    }
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
    SOZINHA.set(true);
    abrir(crate::ui::COR_DESTAQUE_PADRAO);
    if JANELA.with(|j| j.borrow().is_none()) {
        return;
    }
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    monitor::fechar();
}

/// O ícone da Ilhota vira imagem do renderizador, para a barra de título.
fn carregar_icone(r: &mut Renderer) {
    if let Some(i) = crate::icon::hicon(64) {
        r.add_hicon(ICONE, i);
        unsafe {
            let _ = DestroyIcon(i);
        }
    }
}

fn criar() -> windows::core::Result<()> {
    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None)?.into();
        let ico = crate::icon::hicon(GetSystemMetrics(SM_CXICON).max(32));
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: w!("IlhotaTarefas"),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: ico.unwrap_or_default(),
            ..Default::default()
        };
        // a classe só fica com o ícone na primeira vez: nas outras o ícone novo é descartado
        if RegisterClassW(&wc) == 0 {
            if let Some(i) = ico {
                let _ = DestroyIcon(i);
            }
        }
        let mut cur = POINT::default();
        let _ = GetCursorPos(&mut cur);
        let mon = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let work = mi.rcWork;
        let dpi = windows::Win32::UI::HiDpi::GetDpiForSystem() as f32 / 96.0;
        let (w, h) = (((LARGURA * dpi) as i32).min(work.right - work.left), ((ALTURA * dpi) as i32).min(work.bottom - work.top));
        let x = work.left + ((work.right - work.left) - w) / 2;
        let y = work.top + ((work.bottom - work.top) - h) / 2;
        let hwnd = CreateWindowExW(WS_EX_APPWINDOW, w!("IlhotaTarefas"), w!("Gerenciador de tarefas · Ilhota"), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, w, h, None, None, hinst, None)?;
        let escuro = BOOL(1);
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &escuro as *const _ as _, 4);
        // recalcula a moldura (tira a barra de título; ver WM_NCCALCSIZE)
        let _ = SetWindowPos(hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);

        let s = (GetDpiForWindow(hwnd) as f32 / 96.0).max(1.0);
        let mut rc = RECT::default();
        let _ = GetClientRect(hwnd, &mut rc);
        let mut r = match Renderer::new((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1), s, "Segoe UI Variable Text") {
            Ok(r) => r,
            Err(e) => {
                let _ = DestroyWindow(hwnd);
                return Err(e);
            }
        };
        carregar_icone(&mut r);
        let coleta = Coleta::iniciar(hwnd.0 as isize, WM_AMOSTRA);
        let admin = windows::Win32::UI::Shell::IsUserAnAdmin().as_bool();
        let salvos = ajustes::ler(&ajustes::pasta());
        let mut casca = Casca::nova(Dados { admin, versao: env!("CARGO_PKG_VERSION"), ajustes: salvos.clone(), ..Default::default() });
        casca.aba = salvos.pagina_inicial;
        gravacao::limpar(&gravacao::pasta(), (gravacao::agora() + gravacao::fuso()).div_euclid(86400), salvos.retencao_dias);
        let mut e = Janela { hwnd, ui: Ui::new(r), casca, coleta, gravador: Default::default(), arrasto: None, apertado: None };
        e.aplicar_ajustes();
        AVISAR.store(hwnd.0 as isize, Ordering::Relaxed);
        JANELA.with(|j| *j.borrow_mut() = Some((hwnd.0 as isize, Rc::new(RefCell::new(e)))));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        fixar(hwnd, salvos.sempre_no_topo);
        monitor::aplicar(&salvos);
    }
    Ok(())
}

/// Espessura da borda de redimensionar (em pixels da janela).
unsafe fn borda(hwnd: HWND) -> i32 {
    let dpi = GetDpiForWindow(hwnd);
    windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CYFRAME, dpi) + windows::Win32::UI::HiDpi::GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi)
}

/// Pede um WM_MOUSELEAVE (ou WM_NCMOUSELEAVE, se `nc`) quando o mouse sair.
unsafe fn vigiar_saida(hwnd: HWND, nc: bool) {
    let flags = if nc { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE };
    let mut tme = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: flags, hwndTrack: hwnd, dwHoverTime: 0 };
    let _ = TrackMouseEvent(&mut tme);
}

fn marcar_hover(hwnd: HWND, f: impl FnOnce(&Janela) -> Option<Id>) {
    com(hwnd, |j| {
        let a = f(j);
        if a != j.ui.hover {
            j.ui.hover = a;
            j.invalidar();
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let xy = || ((lp.0 & 0xffff) as i16 as f32, ((lp.0 >> 16) & 0xffff) as i16 as f32);
    // NCHITTEST e a roda vêm em coordenadas de tela
    let da_tela = || {
        let mut pt = POINT { x: (lp.0 & 0xffff) as i16 as i32, y: ((lp.0 >> 16) & 0xffff) as i16 as i32 };
        let _ = ScreenToClient(hwnd, &mut pt);
        (pt.x as f32, pt.y as f32)
    };
    match msg {
        WM_AMOSTRA => {
            com(hwnd, |j| j.receber());
            return LRESULT(0);
        }
        WM_PAGINA => {
            com(hwnd, |j| j.invalidar());
            return LRESULT(0);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            com(hwnd, |j| {
                desenhar(&mut j.ui, &mut j.casca);
                let _ = j.ui.r.present_dc(hdc);
            });
            let _ = EndPaint(hwnd, &ps);
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => {
            com(hwnd, |j| {
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let _ = j.ui.r.resize((rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1));
                j.casca.maximizada = IsZoomed(hwnd).as_bool();
                j.invalidar();
            });
        }
        WM_NCCALCSIZE if wp.0 != 0 => {
            // sem a barra de título do Windows: a nossa fica no lugar dela
            let params = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
            let top = params.rgrc[0].top;
            let r = DefWindowProcW(hwnd, msg, wp, lp);
            params.rgrc[0].top = top;
            if IsZoomed(hwnd).as_bool() {
                // maximizada, a janela passa da tela pela espessura da borda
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
            let ht = com(hwnd, |j| {
                let s = j.ui.r.scale;
                let w = j.ui.r.width as f32;
                if y >= TITULO_H * s || area_busca(w, s).contains(x, y) {
                    return HTCLIENT;
                }
                match botoes_janela(w, s).iter().find(|(r, _)| r.contains(x, y)) {
                    // Snap Layouts do Windows 11
                    Some((_, Id::Maximizar)) => HTMAXBUTTON,
                    Some(_) => HTCLIENT,
                    None => HTCAPTION,
                }
            });
            return ht.map_or(r, |h| LRESULT(h as isize));
        }
        // o maximizar é área "não cliente": realce e clique ficam por nossa conta
        WM_NCMOUSEMOVE => {
            let no_max = wp.0 as u32 == HTMAXBUTTON;
            marcar_hover(hwnd, |_| no_max.then_some(Id::Maximizar));
            vigiar_saida(hwnd, true);
        }
        WM_NCMOUSELEAVE => marcar_hover(hwnd, |_| None),
        // o DefWindowProc desenharia o botão antigo por cima e rodaria o próprio laço
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp.0 as u32 == HTMAXBUTTON => {
            com(hwnd, |j| j.apertado = Some(Id::Maximizar));
            return LRESULT(0);
        }
        // aperto em outra parte da moldura: esquece o anterior e segue para o DefWindowProc
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
            com(hwnd, |j| j.apertado = None);
        }
        WM_NCLBUTTONUP if wp.0 as u32 == HTMAXBUTTON => {
            if com(hwnd, |j| j.apertado.take()).flatten() == Some(Id::Maximizar) {
                botao_da_janela(hwnd, Id::Maximizar);
            }
            return LRESULT(0);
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
            com(hwnd, |j| {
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
            if com(hwnd, |j| j.arrasto.take()).flatten().is_some() {
                let _ = ReleaseCapture();
            } else if let Some(id) = com(hwnd, |j| j.apertado.take().filter(|a| j.ui.id_em(x, y) == Some(*a))).flatten() {
                botao_da_janela(hwnd, id);
            }
        }
        WM_CAPTURECHANGED => {
            com(hwnd, |j| j.arrasto = None);
        }
        WM_RBUTTONUP => {
            let (x, y) = xy();
            if let Some(id) = com(hwnd, |j| j.ui.id_em(x, y)).flatten() {
                if let Some((aba, itens)) = na_pagina(hwnd, |p, d| p.menu(id, d)) {
                    com(hwnd, |j| j.invalidar());
                    aplicar(hwnd, aba, Efeito::Menu(itens));
                }
            }
        }
        WM_MOUSEMOVE => {
            let (x, y) = xy();
            com(hwnd, |j| {
                if let Some(id) = j.arrasto {
                    j.casca.paginas[j.casca.aba].arrastar(id, x, y);
                    j.invalidar();
                }
            });
            marcar_hover(hwnd, |j| j.ui.id_em(x, y));
            vigiar_saida(hwnd, false);
        }
        WM_MOUSELEAVE => marcar_hover(hwnd, |_| None),
        WM_MOUSEWHEEL => {
            let d = ((wp.0 >> 16) & 0xffff) as u16 as i16 as f32;
            let (x, y) = da_tela();
            com(hwnd, |j| {
                let passo = -d / 120.0 * 90.0 * j.ui.r.scale;
                j.casca.paginas[j.casca.aba].roda(passo, x, y);
                j.invalidar();
            });
        }
        WM_CHAR => {
            com(hwnd, |j| j.caractere(wp.0 as u32));
        }
        WM_KEYDOWN => {
            if let Some((aba, ef)) = com(hwnd, |j| {
                let aba = j.casca.aba;
                j.tecla(wp.0 as u16).map(|ef| (aba, ef))
            })
            .flatten()
            {
                aplicar(hwnd, aba, ef);
                return LRESULT(0);
            }
        }
        WM_CLOSE => {
            let _ = DestroyWindow(hwnd);
            return LRESULT(0);
        }
        WM_DESTROY => {
            AVISAR.store(0, Ordering::Relaxed);
            // soltar o estado para a thread de coleta e devolve a memória do desenho
            let fora = JANELA.with(|j| j.try_borrow_mut().ok().and_then(|mut j| j.take()));
            drop(fora);
            if SOZINHA.get() {
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Dados falsos das imagens de teste: nada vem dos processos de verdade.
fn dados_falsos() -> Dados {
    const GB: u64 = 1 << 30;
    let p = |pid: u32, exe: &str, titulo: &str, cpu: f32, mb: u64, kbs: f64, janela: bool| {
        // o Explorer é pai dos aplicativos; dois terços da E/S são leitura
        let pai = match pid {
            4120 | 7204 | 9100 => 2256,
            4388 | 4410 => 4120,
            _ => 0,
        };
        let (ler, gravar) = (kbs * 682.0, kbs * 342.0);
        let gpu = match pid {
            4120 => 0.11,
            7204 => 0.018,
            _ => 0.0,
        };
        Proc { pid, exe: exe.into(), titulo: titulo.into(), cpu, mem: mb * 1_048_576, ler, gravar, janela, pai, criado: (pai != 0) as i64, gpu, suspenso: pid == 9100, eficiencia: pid == 1044, threads: 8 + pid % 40, tempo_cpu: cpu as u64 + pid as u64 * 1_000_000, ..Default::default() }
    };
    let mut procs = vec![
        p(4120, "firefox.exe", "Firefox", 0.031, 620, 180.0, true),
        p(4388, "firefox.exe", "Firefox", 0.008, 410, 0.0, false),
        p(4410, "firefox.exe", "Firefox", 0.002, 260, 0.0, false),
        p(7204, "code.exe", "Visual Studio Code", 0.062, 1480, 2400.0, true),
        p(9100, "spotify.exe", "Spotify", 0.008, 420, 12.0, true),
        p(2256, "explorer.exe", "Windows Explorer", 0.004, 190, 0.0, true),
        p(1044, "searchhost.exe", "Search", 0.0, 150, 0.0, false),
        p(1860, "msmpeng.exe", "Antimalware Service", 0.019, 310, 900.0, false),
        p(988, "audiodg.exe", "Isolamento de áudio", 0.006, 24, 0.0, false),
        p(4, "System", "System", 0.011, 2, 6400.0, false),
    ];
    for i in 0..8 {
        procs.push(p(3000 + i, &format!("servico{i}.exe"), &format!("Serviço de exemplo {}", i + 1), 0.0, 30 - i as u64 * 3, 0.0, false));
    }
    let tot = Totais {
        cpu: 0.17,
        cpu_nome: "AMD Ryzen 7 5700X 8-Core Processor".into(),
        nucleos: 16,
        por_nucleo: Vec::new(),
        mem_usada: 11_700 * 1_048_576,
        mem_total: 32_700 * 1_048_576,
        confirmada: 15_300 * 1_048_576,
        limite: 37_500 * 1_048_576,
        em_cache: 7_900 * 1_048_576,
        pool_paginado: 640 * 1_048_576,
        disco_ativo: 0.04,
        disco_ler: 2.1 * 1_048_576.0,
        disco_gravar: 640.0 * 1024.0,
        net_baixar: 1.4 * 1_048_576.0,
        net_enviar: 90.0 * 1024.0,
        gpu: Some(0.12),
        gpu_temp: Some(46),
        vram: Some((2_100 * 1_048_576, 12_288 * 1_048_576)),
        processos: 214,
        threads: 3120,
        identificadores: 98_400,
        ligado_ha: 3 * 86400 + 4 * 3600 + 12 * 60 + 9,
        kernel: 0.06,
        cpu_ghz: 4.12,
        discos: vec![
            Disco { num: 0, letras: "C:".into(), modelo: "SSD Exemplo 1 TB".into(), tipo: "SSD (NVMe)".into(), capacidade: 1000 * GB, ativo: 0.04, ler: 2.1 * 1_048_576.0, gravar: 640.0 * 1024.0, resposta_ms: 0.4, fila: 0.0, temp: Some(48) },
            Disco { num: 1, letras: "D: E:".into(), modelo: "HD Exemplo 2 TB".into(), tipo: "HD (SATA)".into(), capacidade: 2000 * GB, ..Default::default() },
        ],
        redes: vec![
            Rede { id: 1, nome: "Ethernet".into(), adaptador: "Placa de rede de exemplo 2.5GbE".into(), tipo: "Ethernet".into(), baixar: 1.4 * 1_048_576.0, enviar: 90.0 * 1024.0, velocidade: 1_000_000_000, mac: "02-00-00-AA-BB-CC".into(), ipv4: vec!["192.168.0.10".into()], ipv6: vec!["fe80::1".into()] },
            Rede { id: 2, nome: "vEthernet (WSL)".into(), adaptador: "Adaptador virtual de exemplo".into(), tipo: "Ethernet".into(), velocidade: 10_000_000_000, mac: "02-00-00-DD-EE-FF".into(), ..Default::default() },
        ],
        gpus: vec![Gpu { id: 1, nome: "Placa de vídeo de exemplo 12 GB".into(), uso: 0.12, motores: [0.12, 0.02, 0.05, 0.0], dedicada: 2_100 * 1_048_576, dedicada_total: 12 * GB, compartilhada: 300 * 1_048_576, compartilhada_total: 16 * GB, temp: Some(46), driver: "32.0.0.1000".into() }],
        bateria: Some(Bateria { carga: 0.84, na_tomada: false, restante_s: Some(2 * 3600 + 31 * 60), cheia_mwh: Some(52_000), projeto_mwh: Some(57_000), taxa_mw: Some(-18_500) }),
        composicao: Composicao { modificada: 300 * 1_048_576, reserva: 12_000 * 1_048_576, livre: 9_000 * 1_048_576, comprimida: 900 * 1_048_576 },
        ficha: std::sync::Arc::new(Ficha { cpu_base_ghz: 3.4, soquetes: 1, nucleos: 8, hibrido: None, l1: 512 << 10, l2: 4 << 20, l3: 32 << 20, virtualizacao: true, mem_mhz: Some(3200), slots: Some((2, 4)), formato: Some("DIMM"), reservada: Some(68 * 1_048_576), sistema: "Windows 11 25H2".into(), computador: "PC-EXEMPLO".into() }),
    };
    let mut d = Dados { procs, tot, intervalo_ms: 1000, versao: "1.0.0", ..Default::default() };
    let onda = |i: usize, k: f32| (i as f32 * 0.31 + k).sin() * 0.5 + (i as f32 * 0.83 + k).sin() * 0.25;
    for i in 0..PONTOS {
        for (k, h) in d.hist.iter_mut().enumerate() {
            let base = [0.22, 0.36, 0.08, 900_000.0, 0.15][k];
            let o = onda(i, k as f32);
            h.push_back(if k == 1 { base + o * 0.02 } else { (base * (1.0 + o)).max(0.0) });
        }
        d.hist_envio.push_back((250_000.0 * (1.0 + onda(i, 2.0))).max(0.0));
    }
    d.hist_kernel = d.hist[0].iter().enumerate().map(|(i, v)| v * (0.35 + 0.08 * onda(i, 3.0))).collect();
    // cada série por aparelho ondula em volta do valor atual
    for i in 0..PONTOS {
        for (k, (chave, a, b)) in series(&d.tot).into_iter().enumerate() {
            let o = 1.0 + onda(i, k as f32);
            let fixo = if chave == "b" || chave.starts_with("gm") { 1.0 } else { o.max(0.0) };
            let h = d.hist_disp.entry(chave).or_default();
            h.0.push_back(a * fixo);
            h.1.push_back(b * fixo);
        }
    }
    d.hist_nucleos = (0..16).map(|n| (0..PONTOS).map(|i| (0.2 + 0.18 * ((i as f32 * 0.29 + n as f32 * 1.7).sin() + (i as f32 * 0.77 + n as f32).sin() * 0.4)).clamp(0.0, 1.0)).collect()).collect();
    d
}

/// Parte do `--snapshot`: 80 a 82 (Processos, Desempenho e núcleos) e 83 a 89 (as outras abas).
pub fn snapshot(dir: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let s = 1.25;
    let mut r = Renderer::new((LARGURA * s) as i32, (ALTURA * s) as i32, s, "Segoe UI Variable Text").map_err(|e| format!("{e:?}"))?;
    carregar_icone(&mut r);
    let mut ui = Ui::new(r);
    let mut c = Casca::nova(dados_falsos());
    for p in &mut c.paginas {
        p.dados_falsos();
    }
    let outras = ["83-tarefas-servicos", "84-tarefas-inicializacao", "85-tarefas-conexoes", "86-tarefas-historico", "87-tarefas-componentes", "88-tarefas-ajustes", "89-tarefas-sobre"];
    let mut casos = vec![(0, "80-tarefas-processos"), (1, "81-tarefas-desempenho"), (1, "82-tarefas-nucleos")];
    casos.extend(outras.into_iter().enumerate().map(|(i, n)| (i + 2, n)));
    for (aba, nome) in casos {
        c.aba = aba;
        if nome == "82-tarefas-nucleos" {
            let _ = c.paginas[aba].clicar(Id::Botao(1), &c.dados);
        }
        // cada quadro termina no save_png; o primeiro aquece as fontes
        for _ in 0..2 {
            desenhar(&mut ui, &mut c);
            ui.r.save_png(&format!("{dir}/{nome}.png")).map_err(|e| format!("{e:?}"))?;
        }
    }
    Ok(())
}
