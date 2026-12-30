//! Janela "Conexões" no Linux: entrega os eventos para a lógica comum e mostra o menu.

use super::cofre::SistemaCofre;
use super::conectar::{args_citados, conectar, rdp_linha};
use super::desenho::*;
use super::logica::{Efeito, Estado, ALTURA, ALTURA_MIN, LARGURA, LARGURA_MIN};
use crate::linux::janelas::{self, Botao, Conteudo, Cx, Evento, Janela, Opcoes, Tipo};
use crate::linux::menu::{escolher_arquivo, Confirma, Item as Opcao, Menu, Resposta};
use crate::render::{Color, Renderer};

pub use super::logica::snapshot;

const CHAVE: &str = "conexoes";

struct Tela {
    e: Estado,
    menu: Option<(Menu, usize)>,
    confirma: Option<Confirma>,
}

/// Mostra a janela; abre se ainda não existe.
pub fn abrir(accent: Color) {
    let o = Opcoes { chave: CHAVE.into(), titulo: "Conexões · Ilhota".into(), largura: LARGURA as u32, altura: ALTURA as u32, min: (LARGURA_MIN as u32, ALTURA_MIN as u32), tipo: Tipo::Normal, fonte: String::new() };
    janelas::abrir(o, move |cx| Box::new(Tela { e: Estado::novo(Pal::new(accent), cx.s, Box::new(SistemaCofre)), menu: None, confirma: None }));
}

impl Tela {
    fn executar(&mut self, ef: Efeito) {
        match ef {
            Efeito::Nada => {}
            Efeito::Conectar(id) => {
                let r = conectar(&id);
                self.e.conectou(r);
            }
            Efeito::EscolherChave => {
                let _ = std::thread::Builder::new().name("seletor".into()).spawn(|| {
                    let ssh = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".ssh"));
                    if let Some(p) = escolher_arquivo("Escolher a chave privada", false, ssh.as_deref()) {
                        janelas::mandar(CHAVE, Evento::Colou(Conteudo { arquivos: vec![p], ..Default::default() }));
                    }
                });
            }
        }
    }

    fn escolheu(&mut self, id: u32, i: usize) {
        let Some(c) = self.e.v.lista.get(i).cloned() else { return };
        match id {
            1 => self.executar(Efeito::Conectar(c.id)),
            2 => self.e.editar(i),
            3 => self.e.duplicar(i),
            // só quando o usuário escolhe: o comando não leva a senha
            4 => drop(crate::set_clipboard(&if c.pc() { format!("ilhota --remoto {}", c.id) } else if c.rdp() { rdp_linha(&c) } else { format!("ssh {}", args_citados(&c).join(" ")) })),
            _ => {
                let nome = if c.nome.is_empty() { detalhe(&c) } else { c.nome.clone() };
                self.confirma = Some(Confirma::nova(i as u32, "Apagar conexão", &format!("Apagar \"{nome}\"? A senha salva dela no cofre do sistema também será removida."), "Apagar", true));
            }
        }
        self.e.sujo = true;
    }
}

impl Janela for Tela {
    fn desenhar(&mut self, r: &mut Renderer, cx: &mut Cx) {
        self.e.s = cx.s;
        self.e.desenhar(r);
        if let Some((m, _)) = &mut self.menu {
            m.desenhar(r, self.e.pal.accent);
        }
        if let Some(c) = &mut self.confirma {
            c.desenhar(r, self.e.pal.accent);
        }
    }

    fn evento(&mut self, ev: Evento, cx: &mut Cx) {
        if let Some(c) = &mut self.confirma {
            if let Some(sim) = c.evento(&ev, cx) {
                let i = c.id as usize;
                self.confirma = None;
                if sim {
                    self.e.apagar(i);
                }
            }
            return;
        }
        if let Some((m, i)) = &mut self.menu {
            let i = *i;
            match m.evento(&ev, cx) {
                Resposta::Nada => {}
                Resposta::Fechou => self.menu = None,
                Resposta::Escolheu(id) => {
                    self.menu = None;
                    self.escolheu(id, i);
                    cx.redesenhar();
                }
            }
            return;
        }
        let e = &mut self.e;
        let mut efeito = Efeito::Nada;
        match ev {
            Evento::Mover { x, y } => {
                let a = e.acao_em(x, y);
                e.passar_mouse(a);
            }
            Evento::Sair => e.passar_mouse(None),
            Evento::Apertar { x, y, botao: Botao::Esq, cliques } => match e.acao_em(x, y) {
                Some(Acao::Linha(i)) if cliques == 2 && e.v.form.is_none() => {
                    if let Some(c) = e.v.lista.get(i) {
                        efeito = Efeito::Conectar(c.id.clone());
                    }
                }
                Some(a) => efeito = e.agir(a),
                None => {}
            },
            Evento::Apertar { x, y, botao: Botao::Dir, .. } => {
                if let Some(i) = e.linha_do_menu(x, y) {
                    let itens = vec![
                        Opcao::novo(1, "Conectar").icone(crate::ui::G_SSH).atalho("Enter"),
                        Opcao::novo(2, "Editar").icone(crate::ui::G_NOTES),
                        Opcao::novo(3, "Duplicar").icone(crate::ui::G_COPY),
                        Opcao::novo(4, "Copiar comando").icone(crate::ui::G_CODE),
                        Opcao::separador(),
                        Opcao::novo(5, "Apagar…").icone(crate::ui::G_CLOSE).perigo(),
                    ];
                    self.menu = Some((Menu::abrir(x, y, itens), i));
                    e.sujo = true;
                }
            }
            Evento::Roda { dy, .. } => e.roda(dy),
            Evento::Tecla { vk, .. } => efeito = e.tecla(vk as u16, cx.mods.ctrl, cx.mods.shift).1,
            // Enter, Tab e Esc já foram tratados como tecla
            Evento::Letra(c) if c >= ' ' || c == '\u{8}' || c == '\u{16}' => e.caractere(c as u32),
            Evento::Colou(c) => {
                if let Some(p) = c.arquivos.first() {
                    e.chave_escolhida(p.to_string_lossy().into_owned());
                }
            }
            _ => {}
        }
        self.executar(efeito);
        if std::mem::take(&mut self.e.sujo) {
            cx.redesenhar();
        }
    }
}
