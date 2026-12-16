//! Página "Componentes": liga o monitor na área de trabalho (`monitor.rs`), com
//! opacidade, travar posição e uma prévia do mesmo desenho.

use crate::render::{Align, Rect};
use crate::tarefas::ajustes::OPACIDADES;
use crate::tarefas::base::*;
use crate::tarefas::monitor::{self, Leitura};
use crate::tarefas::pagina::{Dados, Efeito, Pagina};

const LIGAR: u16 = 1;
const TRAVAR: u16 = 2;
const POSICAO: u16 = 1;
/// `Id::Botao(OPACIDADE + i)`.
const OPACIDADE: u16 = 10;

#[derive(Default)]
pub struct Componentes;

/// A prévia usa o histórico da própria janela.
fn leitura(d: &Dados) -> Leitura {
    Leitura { cpu: d.tot.cpu, mem: d.mem_frac(), gpu: d.tot.gpu, baixar: d.tot.net_baixar, enviar: d.tot.net_enviar, hist: [d.hist[0].clone(), d.hist[1].clone(), d.hist[4].clone(), d.hist[3].clone()] }
}

impl Pagina for Componentes {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        let a = &d.ajustes;
        let x = area.x + ui.px(64.0);
        let w = (area.w - ui.px(128.0 + 40.0 + monitor::LARGURA)).max(ui.px(420.0));
        ui.forte("Monitor na área de trabalho", Rect::new(x, area.y + ui.px(8.0), w, ui.px(28.0)), 15.0, cor::TEXTO, Align::Left);
        let linhas: [(char, &str, &str); 4] = [
            ('\u{E7F4}', "Mostrar o monitor", "Janelinha sempre no topo com CPU, memória, GPU e rede."),
            ('\u{E706}', "Opacidade", "Quanto o monitor cobre o que está atrás."),
            ('\u{E72E}', "Travar posição", "Sem travar, arraste o monitor para onde quiser."),
            ('\u{E72C}', "Posição", "Volta para o canto superior direito."),
        ];
        let (ch, passo) = (ui.px(77.0), ui.px(83.0));
        for (i, (glifo, nome, desc)) in linhas.into_iter().enumerate() {
            let rc = Rect::new(x, area.y + ui.px(44.0) + i as f32 * passo, w, ch);
            ui.cartao(rc);
            ui.icone(glifo, Rect::new(rc.x + ui.px(16.0), rc.y, ui.px(24.0), rc.h), 17.0, cor::TEXTO);
            let tw = (rc.w - ui.px(300.0)).max(0.0);
            ui.texto(nome, Rect::new(rc.x + ui.px(52.0), rc.y + ui.px(17.0), tw, ui.px(22.0)), 13.0, cor::TEXTO, Align::Left);
            ui.texto(desc, Rect::new(rc.x + ui.px(52.0), rc.y + ui.px(39.0), tw, ui.px(20.0)), 12.0, cor::TEXTO2, Align::Left);
            let direita = rc.x + rc.w - ui.px(18.0);
            let meio = rc.y + rc.h / 2.0;
            match i {
                0 => ui.alterna(direita - ui.px(40.0), meio - ui.px(10.0), a.monitor, Id::Alterna(LIGAR)),
                2 => ui.alterna(direita - ui.px(40.0), meio - ui.px(10.0), a.monitor_travado, Id::Alterna(TRAVAR)),
                1 => {
                    let nomes = ["40%", "60%", "80%", "100%"];
                    let itens: Vec<(&str, Id)> = nomes.iter().enumerate().map(|(k, n)| (*n, Id::Botao(OPACIDADE + k as u16))).collect();
                    let larg: f32 = nomes.iter().map(|t| ui.largura(t, 13.0).ceil() + ui.px(26.0)).sum::<f32>() + ui.px(4.0);
                    ui.segmentado(direita - larg, meio - ui.px(15.0), &itens, OPACIDADES.iter().position(|o| *o == a.monitor_opacidade).unwrap_or(usize::MAX));
                }
                _ => ui.botao(Rect::new(direita - ui.px(96.0), meio - ui.px(16.0), ui.px(96.0), ui.px(32.0)), "Restaurar", Id::Botao(POSICAO), false),
            }
        }
        let y = area.y + ui.px(44.0) + 4.0 * passo + ui.px(6.0);
        ui.texto("Continua aberto com o gerenciador fechado, enquanto a Ilhota estiver rodando.", Rect::new(x, y, w, ui.px(22.0)), 12.0, cor::TEXTO3, Align::Left);
        let px = x + w + ui.px(40.0);
        ui.texto("Prévia", Rect::new(px, area.y + ui.px(8.0), ui.px(200.0), ui.px(28.0)), 13.0, cor::TEXTO2, Align::Left);
        monitor::desenhar(ui, Rect::new(px, area.y + ui.px(44.0), ui.px(monitor::LARGURA), ui.px(monitor::ALTURA)), &leitura(d));
    }

    fn clicar(&mut self, id: Id, d: &Dados) -> Efeito {
        match id {
            Id::Alterna(LIGAR) => Efeito::Ajustar(Box::new(|a| a.monitor = !a.monitor)),
            Id::Alterna(TRAVAR) => Efeito::Ajustar(Box::new(|a| a.monitor_travado = !a.monitor_travado)),
            // a janela só muda de lugar ao reabrir: desliga e liga
            Id::Botao(POSICAO) => {
                if d.ajustes.monitor {
                    monitor::aplicar(&crate::tarefas::ajustes::Ajustes { monitor: false, ..d.ajustes.clone() });
                }
                Efeito::Ajustar(Box::new(|a| a.monitor_pos = None))
            }
            Id::Botao(b) if (OPACIDADE..OPACIDADE + 4).contains(&b) => {
                let o = OPACIDADES[(b - OPACIDADE) as usize];
                Efeito::Ajustar(Box::new(move |a| a.monitor_opacidade = o))
            }
            _ => Efeito::Nada,
        }
    }
}
