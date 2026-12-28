//! Página "Ajustes": menu lateral com busca e um cartão por opção. Cada opção é um
//! campo de `ajustes::Ajustes`; a janela grava e aplica (`Efeito::Ajustar`).

use super::servicos::comum::ordem;
use crate::render::{Align, Rect};
use crate::platform::por_sistema;
use crate::tarefas::ajustes::{self, Ajustes as Salvos, INTERVALOS, RETENCOES};
use crate::tarefas::base::*;
use crate::tarefas::pagina::{Dados, Efeito, ItemMenu, Pagina};

const CATEGORIAS: [(char, &str); 3] = [('\u{E713}', "Geral"), ('\u{E9D9}', "Processos"), ('\u{E81C}', "Dados e histórico")];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Opcao {
    Intervalo,
    PaginaInicial,
    NoTopo,
    Visao,
    Ocultar,
    Painel,
    Gravar,
    Retencao,
    Pasta,
}

/// (opção, categoria, ícone, título, descrição)
const OPCOES: [(Opcao, usize, char, &str, &str); 9] = [
    (Opcao::Intervalo, 0, '\u{E72C}', "Intervalo de atualização", "De quanto em quanto tempo os números mudam."),
    (Opcao::PaginaInicial, 0, '\u{E80F}', "Página inicial", "A aba que aparece ao abrir o gerenciador."),
    (Opcao::NoTopo, 0, '\u{E718}', "Sempre no topo", "A janela fica por cima das outras."),
    (Opcao::Visao, 1, '\u{E8FD}', "Visão padrão dos processos", "Por aplicativo, em árvore ou em lista. Vale também o botão escolhido na barra."),
    (Opcao::Ocultar, 1, '\u{ED1A}', "Ocultar processos do sistema", por_sistema("Esconde os componentes do Windows na lista de processos.", "Esconde o kernel, os serviços do sistema e as peças internas do ambiente.")),
    (Opcao::Painel, 1, '\u{E90D}', "Painel lateral de detalhes", "Ficha do processo selecionado, ao lado da lista."),
    (Opcao::Gravar, 2, '\u{E81C}', "Gravar histórico", "Um ponto a cada 5 s enquanto o gerenciador estiver aberto."),
    (Opcao::Retencao, 2, '\u{E787}', "Guardar o histórico por", "Os dias mais velhos que isso são apagados."),
    (Opcao::Pasta, 2, '\u{E838}', "Pasta dos dados", "Ajustes e histórico do gerenciador."),
];

// `Id::Botao`
const PAGINA: u16 = 1;
const ABRIR_PASTA: u16 = 2;
const INTERVALO: u16 = 10;
const VISAO: u16 = 20;
const RETENCAO: u16 = 30;
// `Id::Alterna`
const NO_TOPO: u16 = 1;
const OCULTAR: u16 = 2;
const PAINEL: u16 = 3;
const GRAVAR: u16 = 4;
/// Códigos de `Confirmar`/`Executar`.
const PASTA_ABERTA: u32 = 1;

#[derive(Default)]
pub struct Ajustes {
    categoria: usize,
    busca: String,
    rol: Rolagem,
    /// Retenção menor esperando o "Sim".
    retencao: Option<u16>,
    aviso: Option<String>,
}

fn ajustar(f: impl FnOnce(&mut Salvos) + 'static) -> Efeito {
    Efeito::Ajustar(Box::new(f))
}

impl Ajustes {
    /// Sem busca, as da categoria; com busca, todas as que casam (sem acento).
    fn visiveis(&self) -> Vec<usize> {
        let b = ordem(&self.busca);
        // o Wayland não deixa a janela se pôr por cima das outras
        (0..OPCOES.len()).filter(|&i| cfg!(windows) || OPCOES[i].0 != Opcao::NoTopo).filter(|&i| if b.is_empty() { OPCOES[i].1 == self.categoria } else { ordem(OPCOES[i].3).contains(&b) || ordem(OPCOES[i].4).contains(&b) }).collect()
    }

    fn controle(&self, ui: &mut Ui, o: Opcao, rc: Rect, d: &Dados) {
        let a = &d.ajustes;
        let direita = rc.x + rc.w - ui.px(18.0);
        let meio = rc.y + rc.h / 2.0;
        let chave = |ui: &mut Ui, ligado: bool, id: u16| {
            ui.texto(if ligado { "Ligado" } else { "Desligado" }, Rect::new(direita - ui.px(130.0), rc.y, ui.px(78.0), rc.h), 12.5, cor::TEXTO2, Align::Right);
            ui.alterna(direita - ui.px(40.0), meio - ui.px(10.0), ligado, Id::Alterna(id));
        };
        let segmentos = |ui: &mut Ui, itens: &[(&str, Id)], marcado: usize| {
            let largura: f32 = itens.iter().map(|(t, _)| ui.largura(t, 13.0).ceil() + ui.px(26.0)).sum::<f32>() + ui.px(4.0);
            ui.segmentado(direita - largura, meio - ui.px(15.0), itens, marcado);
        };
        let botao = |ui: &mut Ui, texto: &str, id: u16| {
            let w = ui.largura(texto, 13.0).ceil() + ui.px(32.0);
            ui.botao(Rect::new(direita - w, meio - ui.px(16.0), w, ui.px(32.0)), texto, Id::Botao(id), false);
        };
        match o {
            Opcao::Intervalo => {
                let itens: Vec<(&str, Id)> = INTERVALOS.iter().enumerate().map(|(i, n)| (n.1, Id::Botao(INTERVALO + i as u16))).collect();
                segmentos(ui, &itens, INTERVALOS.iter().position(|i| i.0 == a.intervalo_ms).unwrap_or(1));
            }
            Opcao::PaginaInicial => botao(ui, &format!("{}  ▾", super::ABAS.get(a.pagina_inicial).unwrap_or(&super::ABAS[0])), PAGINA),
            Opcao::NoTopo => chave(ui, a.sempre_no_topo, NO_TOPO),
            Opcao::Visao => segmentos(ui, &[("Aplicativos", Id::Botao(VISAO)), ("Árvore", Id::Botao(VISAO + 1)), ("Lista", Id::Botao(VISAO + 2))], a.visao as usize),
            Opcao::Ocultar => chave(ui, a.ocultar_sistema, OCULTAR),
            Opcao::Painel => chave(ui, a.painel, PAINEL),
            Opcao::Gravar => chave(ui, a.gravar, GRAVAR),
            Opcao::Retencao => {
                let nomes = ["1 dia", "7 dias", "14 dias", "30 dias"];
                let itens: Vec<(&str, Id)> = nomes.iter().enumerate().map(|(i, n)| (*n, Id::Botao(RETENCAO + i as u16))).collect();
                segmentos(ui, &itens, RETENCOES.iter().position(|r| *r == a.retencao_dias).unwrap_or(3));
            }
            Opcao::Pasta => botao(ui, "Abrir pasta", ABRIR_PASTA),
        }
    }
}

impl Pagina for Ajustes {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        // menu lateral
        let x = area.x + ui.px(64.0);
        let larg = ui.px(255.0);
        let caixa = Rect::new(x, area.y + ui.px(4.0), larg, ui.px(40.0));
        ui.moldura(caixa, 5.0, cor::CARTAO, cor::BORDA);
        ui.icone('\u{E721}', Rect::new(caixa.x + ui.px(12.0), caixa.y, ui.px(18.0), caixa.h), 13.0, cor::TEXTO2);
        let tr = Rect::new(caixa.x + ui.px(42.0), caixa.y, caixa.w - ui.px(50.0), caixa.h);
        if self.busca.is_empty() {
            ui.texto("Pesquisar ajustes", tr, 13.0, cor::TEXTO3, Align::Left);
        } else {
            ui.texto(&self.busca, tr, 13.0, cor::TEXTO, Align::Left);
        }
        // o clique na caixa dá o foco à busca da janela
        ui.hit(caixa, Id::Busca);
        let mut y = caixa.y + ui.px(50.0);
        for (i, (glifo, nome)) in CATEGORIAS.iter().enumerate() {
            let rc = Rect::new(x, y, larg, ui.px(44.0));
            let marcada = self.busca.is_empty() && i == self.categoria;
            if marcada {
                ui.moldura(rc, 6.0, cor::CARTAO, cor::BORDA);
                let raio = ui.px(1.5);
                ui.r.round_rect(Rect::new(rc.x + ui.px(1.0), rc.y + ui.px(12.0), ui.px(3.0), rc.h - ui.px(24.0)), raio, cor::DESTAQUE);
            } else if ui.sobre(Id::Item(i as u16)) {
                let raio = ui.px(6.0);
                ui.r.round_rect(rc, raio, cor::HOVER);
            }
            ui.icone(*glifo, Rect::new(rc.x + ui.px(16.0), rc.y, ui.px(20.0), rc.h), 14.0, cor::TEXTO);
            ui.texto(nome, Rect::new(rc.x + ui.px(48.0), rc.y, rc.w - ui.px(52.0), rc.h), 13.0, cor::TEXTO, Align::Left);
            ui.hit(rc, Id::Item(i as u16));
            y += ui.px(48.0);
        }

        // cartões
        let cx = x + larg + ui.px(40.0);
        let cw = (area.x + area.w - cx - ui.px(52.0)).max(0.0);
        let titulo = if self.busca.is_empty() { CATEGORIAS[self.categoria].1 } else { "Resultados" };
        ui.forte(titulo, Rect::new(cx, area.y + ui.px(8.0), cw, ui.px(28.0)), 15.0, cor::TEXTO, Align::Left);
        if let Some(a) = &self.aviso {
            ui.texto(a, Rect::new(cx, area.y + ui.px(8.0), cw, ui.px(28.0)), 12.5, cor::PERIGO, Align::Right);
        }
        let topo = area.y + ui.px(44.0);
        let corpo = Rect::new(cx, topo, cw, area.y + area.h - topo);
        let v = self.visiveis();
        let (ch, passo) = (ui.px(77.0), ui.px(83.0));
        self.rol.medir(v.len() as f32 * passo, Rect::new(corpo.x, corpo.y, corpo.w + ui.px(16.0), corpo.h), passo);
        if v.is_empty() {
            ui.texto("Nenhum ajuste encontrado.", Rect::new(cx, topo, cw, ui.px(40.0)), 13.0, cor::TEXTO2, Align::Left);
        }
        ui.r.push_clip(corpo);
        let ja = ui.hits.len();
        for (k, &i) in v.iter().enumerate() {
            let (opcao, _, glifo, nome, desc) = OPCOES[i];
            let rc = Rect::new(cx, (topo + k as f32 * passo - self.rol.pos).round(), cw, ch);
            if rc.y + rc.h < corpo.y || rc.y > corpo.y + corpo.h {
                continue;
            }
            ui.cartao(rc);
            ui.icone(glifo, Rect::new(rc.x + ui.px(16.0), rc.y, ui.px(24.0), rc.h), 17.0, cor::TEXTO);
            let tx = rc.x + ui.px(52.0);
            let tw = (rc.w - ui.px(360.0)).max(0.0);
            ui.texto(nome, Rect::new(tx, rc.y + ui.px(17.0), tw, ui.px(22.0)), 13.0, cor::TEXTO, Align::Left);
            ui.texto(desc, Rect::new(tx, rc.y + ui.px(39.0), tw, ui.px(20.0)), 12.0, cor::TEXTO2, Align::Left);
            self.controle(ui, opcao, rc, d);
        }
        // o que saiu da área não recebe clique
        for h in &mut ui.hits[ja..] {
            let (a, b) = (h.0.y.max(corpo.y), (h.0.y + h.0.h).min(corpo.y + corpo.h));
            (h.0.y, h.0.h) = (a, (b - a).max(0.0));
        }
        ui.r.pop_clip();
        ui.barra_rolagem(&self.rol, 0);
    }

    fn clicar(&mut self, id: Id, d: &Dados) -> Efeito {
        self.aviso = None;
        let a = &d.ajustes;
        match id {
            Id::Item(i) => {
                self.categoria = (i as usize).min(CATEGORIAS.len() - 1);
                self.busca.clear();
                self.rol.pos = 0.0;
            }
            Id::Alterna(NO_TOPO) => return ajustar(|a| a.sempre_no_topo = !a.sempre_no_topo),
            Id::Alterna(OCULTAR) => return ajustar(|a| a.ocultar_sistema = !a.ocultar_sistema),
            Id::Alterna(PAINEL) => return ajustar(|a| a.painel = !a.painel),
            Id::Alterna(GRAVAR) => return ajustar(|a| a.gravar = !a.gravar),
            Id::Botao(PAGINA) => {
                return Efeito::Menu(super::ABAS.iter().enumerate().map(|(i, n)| ItemMenu { marcado: i == a.pagina_inicial, ..ItemMenu::novo(i as u32, n) }).collect());
            }
            Id::Botao(ABRIR_PASTA) => {
                return Efeito::Executar {
                    codigo: PASTA_ABERTA,
                    acao: Box::new(|| {
                        let p = ajustes::pasta();
                        if let Err(e) = std::fs::create_dir_all(&p) {
                            return Some(format!("Não deu para abrir a pasta: {e}"));
                        }
                        crate::launcher_sys::open(&p.to_string_lossy());
                        None
                    }),
                };
            }
            Id::Botao(b) if (INTERVALO..INTERVALO + 4).contains(&b) => {
                let ms = INTERVALOS[(b - INTERVALO) as usize].0;
                return ajustar(move |a| a.intervalo_ms = ms);
            }
            Id::Botao(b) if (VISAO..VISAO + 3).contains(&b) => {
                let v = (b - VISAO) as u8;
                return ajustar(move |a| a.visao = v);
            }
            Id::Botao(b) if (RETENCAO..RETENCAO + 4).contains(&b) => {
                let dias = RETENCOES[(b - RETENCAO) as usize];
                if dias < a.retencao_dias {
                    self.retencao = Some(dias);
                    return Efeito::Confirmar { titulo: "Apagar histórico antigo".into(), texto: format!("Os registros com mais de {dias} dia(s) serão apagados agora e não voltam.\n\nContinuar?"), codigo: 0 };
                }
                return ajustar(move |a| a.retencao_dias = dias);
            }
            _ => {}
        }
        Efeito::Nada
    }

    fn escolher(&mut self, item: u32, _d: &Dados) -> Efeito {
        ajustar(move |a| a.pagina_inicial = item as usize)
    }

    fn confirmado(&mut self, _codigo: u32, _d: &Dados) -> Efeito {
        match self.retencao.take() {
            Some(dias) => ajustar(move |a| a.retencao_dias = dias),
            None => Efeito::Nada,
        }
    }

    fn concluido(&mut self, _codigo: u32, erro: Option<String>) {
        self.aviso = erro;
    }

    fn roda(&mut self, delta: f32, _x: f32, _y: f32) {
        self.rol.rolar(delta);
    }

    fn arrastar(&mut self, _id: Id, _x: f32, y: f32) {
        self.rol.arrastar(y);
    }

    fn dica_busca(&self) -> Option<&'static str> {
        Some("Pesquisar ajustes")
    }

    fn busca(&mut self) -> Option<&mut String> {
        Some(&mut self.busca)
    }

    fn buscou(&mut self) {
        self.rol.pos = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busca_sem_acento_e_retencao_menor_pergunta() {
        let mut p = Ajustes::default();
        assert_eq!(p.visiveis().len(), if cfg!(windows) { 3 } else { 2 });
        p.busca = "historico".into();
        assert!(p.visiveis().iter().any(|&i| OPCOES[i].0 == Opcao::Gravar));
        let d = Dados::default();
        assert!(matches!(p.clicar(Id::Botao(RETENCAO), &d), Efeito::Confirmar { .. }));
        assert!(matches!(p.confirmado(0, &d), Efeito::Ajustar(_)));
        assert!(matches!(p.clicar(Id::Botao(RETENCAO + 3), &d), Efeito::Ajustar(_)));
    }
}
