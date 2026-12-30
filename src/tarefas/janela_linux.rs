//! Janela do gerenciador no Linux: entrega os eventos para a casca e as páginas e executa
//! os `Efeito`s. As ações rodam numa thread: o polkit pode ficar esperando a senha.

use super::ajustes::{self, Ajustes, INTERVALOS};
use super::base::*;
pub(super) use super::casca::ICONE;
use super::casca::{desenhar, Casca, ALTURA, LARGURA, MIN_A, MIN_L, TITULO_H};
use super::coleta::Coleta;
use super::gravacao::{self, Gravador};
use super::pagina::{Dados, Efeito, ItemMenu, AVISAR, WM_PAGINA};
use super::{monitor, paginas};
use crate::linux::janelas::{self, Botao, Cx, Evento, Janela, Opcoes, Tipo};
use crate::linux::menu::{Confirma, Item, Menu, Resposta};
use crate::platform::WM_APP;
use crate::render::{Color, Renderer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub const CHAVE: &str = "tarefas";
/// A thread de coleta avisa que há amostra nova.
pub const WM_AMOSTRA: u32 = WM_APP + 1;
/// Uma ação terminou: o resultado está em `Tela::feitas`.
const WM_FEITA: u32 = WM_APP + 3;

/// De quem é o menu aberto.
#[derive(Clone, Copy)]
enum Dono {
    Intervalo,
    Pagina(usize),
}

struct Tela {
    ui: Ui,
    casca: Casca,
    coleta: Coleta,
    gravador: Gravador,
    arrasto: Option<Id>,
    /// Onde o botão desceu: os da janela só agem se soltar no mesmo.
    apertado: Option<Id>,
    mouse: (f32, f32),
    menu: Option<(Menu, Dono)>,
    /// A pergunta e a página que a fez.
    confirma: Option<(Confirma, usize)>,
    /// (página, código, erro) das ações que acabaram.
    feitas: Arc<Mutex<Vec<(usize, u32, Option<String>)>>>,
}

static SOZINHA: AtomicBool = AtomicBool::new(false);

/// Mostra e foca a janela; abre se ainda não existe.
// a paleta é própria (escura, azul): o destaque escolhido nas configurações não entra aqui
pub fn abrir(_accent: Color) {
    let o = Opcoes { chave: CHAVE.into(), titulo: "Gerenciador de tarefas · Ilhota".into(), largura: LARGURA as u32, altura: ALTURA as u32, min: (MIN_L as u32, MIN_A as u32), tipo: Tipo::SemBorda, fonte: String::new() };
    janelas::abrir(o, |_| Box::new(Tela::nova()));
}

/// `--tarefas`: só o gerenciador, sem a ilha.
pub fn rodar() {
    SOZINHA.store(true, Ordering::Relaxed);
    abrir(crate::ui::COR_DESTAQUE_PADRAO);
    janelas::esperar();
}

fn carregar_icone(r: &mut Renderer) {
    if let Some(i) = crate::linux::programas::icone("utilities-system-monitor", 48) {
        r.add_icone(ICONE, &i, 128);
    }
}

/// Parte do `--snapshot`: as abas com dados de mentira.
pub fn snapshot(dir: &str) -> Result<(), String> {
    super::casca::snapshot(dir, "", carregar_icone)
}

impl Drop for Tela {
    fn drop(&mut self) {
        AVISAR.store(0, Ordering::Relaxed);
        if SOZINHA.load(Ordering::Relaxed) {
            monitor::fechar();
        }
    }
}

impl Tela {
    fn nova() -> Tela {
        let salvos = ajustes::ler(&ajustes::pasta());
        let admin = unsafe { libc::geteuid() } == 0;
        let mut casca = Casca::nova(Dados { admin, versao: env!("CARGO_PKG_VERSION"), ajustes: salvos.clone(), ..Default::default() });
        casca.aba = salvos.pagina_inicial;
        gravacao::limpar(&gravacao::pasta(), (gravacao::agora() + gravacao::fuso()).div_euclid(86400), salvos.retencao_dias);
        // o de verdade chega em `desenhar`
        let r = Renderer::new(1, 1, 1.0, "").expect("um pixel sempre cabe");
        let mut t = Tela { ui: Ui::new(r), casca, coleta: Coleta::iniciar(), gravador: Default::default(), arrasto: None, apertado: None, mouse: (0.0, 0.0), menu: None, confirma: None, feitas: Default::default() };
        t.aplicar_ajustes();
        AVISAR.store(1, Ordering::Relaxed);
        monitor::aplicar(&salvos);
        t
    }

    /// Leva as opções de `dados.ajustes` para a coleta e as páginas.
    fn aplicar_ajustes(&mut self) {
        let a = self.casca.dados.ajustes.clone();
        self.casca.dados.intervalo_ms = a.intervalo_ms;
        self.coleta.intervalo_ms.store(a.intervalo_ms, Ordering::Relaxed);
        for p in &mut self.casca.paginas {
            p.aplicar_ajustes(&a);
        }
    }

    /// Grava a mudança nas opções e aplica.
    fn ajustar(&mut self, f: impl FnOnce(&mut Ajustes)) {
        let a = ajustes::mudar(&ajustes::pasta(), f);
        let antes = std::mem::replace(&mut self.casca.dados.ajustes, a.clone());
        self.aplicar_ajustes();
        if a.retencao_dias != antes.retencao_dias {
            gravacao::limpar(&gravacao::pasta(), (gravacao::agora() + gravacao::fuso()).div_euclid(86400), a.retencao_dias);
        }
        monitor::aplicar(&a);
    }

    /// Depois de um clique: se a página mudou algo que deve continuar assim, grava.
    fn lembrar(&mut self, aba: usize) {
        let mut a = self.casca.dados.ajustes.clone();
        self.casca.paginas[aba].lembrar(&mut a);
        if a != self.casca.dados.ajustes {
            self.ajustar(|s| (s.visao, s.ocultar_sistema, s.painel) = (a.visao, a.ocultar_sistema, a.painel));
        }
    }

    fn abrir_menu(&mut self, itens: Vec<ItemMenu>, dono: Dono) {
        if itens.is_empty() {
            return;
        }
        let itens = itens.into_iter().map(|i| if i.texto.is_empty() { Item::separador() } else { Item::novo(i.id, &i.texto).marcado(i.marcado).desligado(!i.ativo) }).collect();
        self.menu = Some((Menu::abrir(self.mouse.0, self.mouse.1, itens), dono));
    }

    fn aplicar(&mut self, aba: usize, ef: Efeito) {
        let c = &mut self.casca;
        match ef {
            Efeito::Nada => {}
            Efeito::Menu(itens) => self.abrir_menu(itens, Dono::Pagina(aba)),
            Efeito::Confirmar { titulo, texto, codigo } => {
                // o botão diz o que vai acontecer; pergunta de título comprido fica com "Continuar"
                let botao = if titulo.chars().count() <= 22 { titulo.as_str() } else { "Continuar" };
                self.confirma = Some((Confirma::nova(codigo, &titulo, &texto, botao, true), aba));
            }
            Efeito::Executar { codigo, acao } => {
                let feitas = self.feitas.clone();
                let r = std::thread::Builder::new().name("tarefas-acao".into()).spawn(move || {
                    let erro = acao();
                    feitas.lock().unwrap().push((aba, codigo, erro));
                    janelas::avisar(CHAVE, WM_FEITA, 0, 0);
                });
                if let Err(e) = r {
                    c.paginas[aba].concluido(codigo, Some(e.to_string()));
                }
            }
            Efeito::Ajustar(f) => self.ajustar(f),
            Efeito::Aba(i) => c.ir_para(i),
            Efeito::Abrir { aba, item } => {
                c.ir_para(aba);
                c.paginas[c.aba].receber(item, &c.dados);
            }
            Efeito::SelecionarPid(pid) => {
                c.ir_para(paginas::PROCESSOS);
                c.paginas[paginas::PROCESSOS].selecionar_pid(pid, &c.dados);
            }
        }
    }

    fn receber(&mut self) -> bool {
        let Some(a) = self.coleta.ultima.lock().ok().and_then(|mut s| s.take()) else { return false };
        for (chave, i) in a.icones {
            self.ui.por_icone(&chave, i);
        }
        self.casca.receber(a.procs, a.tot, &mut self.gravador)
    }

    fn clique(&mut self, cliques: u8, cx: &mut Cx) {
        let (x, y) = self.mouse;
        let id = self.ui.id_em(x, y);
        let c = &mut self.casca;
        c.buscando = id == Some(Id::Busca) && c.paginas[c.aba].dica_busca().is_some();
        self.apertado = id;
        cx.redesenhar();
        let Some(id) = id else {
            if y < TITULO_H * cx.s {
                if cliques == 2 { cx.maximizar() } else { cx.mover() }
            }
            return;
        };
        match id {
            // os botões da janela agem ao soltar
            Id::Busca | Id::Fixar | Id::Minimizar | Id::Maximizar | Id::Fechar => {}
            Id::Aba(i) => c.ir_para(i),
            Id::Pausa => c.pausado = !c.pausado,
            Id::Intervalo => {
                let atual = c.dados.intervalo_ms;
                self.abrir_menu(INTERVALOS.iter().map(|(ms, n)| ItemMenu { marcado: *ms == atual, ..ItemMenu::novo(*ms as u32, n) }).collect(), Dono::Intervalo);
            }
            Id::Barra(_) => {
                self.arrasto = Some(id);
                c.paginas[c.aba].arrastar(id, x, y);
            }
            _ => {
                (c.dados.ctrl, c.dados.shift) = (cx.mods.ctrl, cx.mods.shift);
                let aba = c.aba;
                let p = &mut c.paginas[aba];
                // o terceiro clique seguido volta a ser um clique
                let ef = if cliques == 2 { p.duplo(id, &c.dados) } else { p.clicar(id, &c.dados) };
                self.lembrar(aba);
                self.aplicar(aba, ef);
            }
        }
    }

    fn passar(&mut self, id: Option<Id>, cx: &mut Cx) {
        if self.ui.hover != id {
            self.ui.hover = id;
            cx.redesenhar();
        }
    }
}

impl Janela for Tela {
    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx) {
        if !r.has_image(ICONE) {
            carregar_icone(r);
        }
        self.casca.maximizada = cx.maximizada;
        // a `Ui` é dona do renderizador dela: empresta o da janela durante o quadro
        std::mem::swap(&mut self.ui.r, r);
        desenhar(&mut self.ui, &mut self.casca);
        std::mem::swap(&mut self.ui.r, r);
        if let Some((m, _)) = &mut self.menu {
            m.desenhar(r, cor::DESTAQUE);
        }
        if let Some((c, _)) = &mut self.confirma {
            c.desenhar(r, cor::DESTAQUE);
        }
    }

    fn evento(&mut self, ev: Evento, cx: &mut Cx) {
        // os avisos chegam mesmo com menu ou pergunta na tela
        if let Evento::Aviso(msg, ..) = ev {
            let mudou = match msg {
                WM_AMOSTRA => self.receber(),
                WM_FEITA => {
                    let prontas = std::mem::take(&mut *self.feitas.lock().unwrap());
                    for (aba, codigo, erro) in prontas {
                        self.casca.paginas[aba].concluido(codigo, erro);
                    }
                    true
                }
                WM_PAGINA => true,
                _ => false,
            };
            if mudou {
                cx.redesenhar();
            }
            return;
        }
        if let Evento::Mover { x, y } | Evento::Apertar { x, y, .. } | Evento::Soltar { x, y, .. } = ev {
            self.mouse = (x, y);
        }
        if let Some((c, aba)) = &mut self.confirma {
            let (codigo, aba) = (c.id, *aba);
            if let Some(sim) = c.evento(&ev, cx) {
                self.confirma = None;
                if sim {
                    let c = &mut self.casca;
                    let ef = c.paginas[aba].confirmado(codigo, &c.dados);
                    self.aplicar(aba, ef);
                }
            }
            return;
        }
        if let Some((m, dono)) = &mut self.menu {
            let dono = *dono;
            match m.evento(&ev, cx) {
                Resposta::Nada => {}
                Resposta::Fechou => self.menu = None,
                Resposta::Escolheu(id) => {
                    self.menu = None;
                    match dono {
                        Dono::Intervalo => self.ajustar(|a| a.intervalo_ms = id as u64),
                        Dono::Pagina(aba) => {
                            let c = &mut self.casca;
                            let ef = c.paginas[aba].escolher(id, &c.dados);
                            self.aplicar(aba, ef);
                            self.lembrar(aba);
                        }
                    }
                    cx.redesenhar();
                }
            }
            return;
        }
        match ev {
            Evento::Mover { x, y } => match self.arrasto {
                Some(id) => {
                    self.casca.paginas[self.casca.aba].arrastar(id, x, y);
                    cx.redesenhar();
                }
                None => {
                    let id = self.ui.id_em(x, y);
                    self.passar(id, cx);
                }
            },
            Evento::Sair => self.passar(None, cx),
            Evento::Apertar { botao: Botao::Esq, cliques, .. } => self.clique(cliques, cx),
            Evento::Soltar { x, y, botao: Botao::Esq } => {
                let arrastava = self.arrasto.take().is_some();
                let id = self.apertado.take().filter(|a| !arrastava && self.ui.id_em(x, y) == Some(*a));
                match id {
                    Some(Id::Minimizar) => cx.minimizar(),
                    Some(Id::Maximizar) => cx.maximizar(),
                    Some(Id::Fechar) => cx.fechar(),
                    _ => {}
                }
            }
            Evento::Apertar { x, y, botao: Botao::Dir, .. } => {
                if let Some(id) = self.ui.id_em(x, y) {
                    let c = &mut self.casca;
                    let aba = c.aba;
                    let itens = c.paginas[aba].menu(id, &c.dados);
                    self.abrir_menu(itens, Dono::Pagina(aba));
                    cx.redesenhar();
                }
            }
            Evento::Roda { x, y, dy, .. } => {
                self.casca.paginas[self.casca.aba].roda(-dy * 90.0 * cx.s, x, y);
                cx.redesenhar();
            }
            Evento::Tecla { vk, .. } => {
                let aba = self.casca.aba;
                if let Some(ef) = self.casca.tecla(vk as u16, cx.mods.ctrl, cx.mods.shift) {
                    self.aplicar(aba, ef);
                    cx.redesenhar();
                }
            }
            Evento::Letra(l) => {
                if self.casca.caractere(l as u32) {
                    cx.redesenhar();
                }
            }
            _ => {}
        }
    }
}
