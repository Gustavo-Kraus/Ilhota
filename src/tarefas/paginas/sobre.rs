//! Página "Sobre": versão, licença, permissão, repositório e diagnóstico para copiar.

use crate::render::{Align, Rect};
use crate::tarefas::base::*;
use crate::tarefas::pagina::{Dados, Efeito, Pagina};

const REPOSITORIO: &str = "https://github.com/Gustavo-Kraus/Ilhota";
// o repositório não tem arquivo LICENSE
const ABRIR: u16 = 1;
const COPIAR: u16 = 2;

#[derive(Default)]
pub struct Sobre {
    aviso: Option<(bool, String)>,
}

fn permissao(d: &Dados) -> &'static str {
    if d.admin {
        "Administrador"
    } else {
        "Usuário padrão"
    }
}

/// Só o que está listado aqui: nada de processos, caminhos, nome do PC ou endereços.
fn diagnostico(d: &Dados) -> String {
    let t = &d.tot;
    let gpus: Vec<&str> = t.gpus.iter().map(|g| g.nome.as_str()).collect();
    [
        format!("Ilhota {}", d.versao),
        format!("Sistema: {}", t.ficha.sistema),
        format!("Processador: {} ({} threads)", t.cpu_nome, t.nucleos),
        format!("Memória: {}", bytes(t.mem_total as f64)),
        format!("GPU: {}", if gpus.is_empty() { "nenhuma informada".into() } else { gpus.join(", ") }),
        format!("Permissão: {}", permissao(d)),
        format!("Atualização: {} ms", d.intervalo_ms),
        format!("Histórico: {}", if d.ajustes.gravar { format!("ligado, {} dias", d.ajustes.retencao_dias) } else { "desligado".into() }),
    ]
    .join("\r\n")
}

impl Pagina for Sobre {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        let w = ui.px(640.0).min(area.w);
        let x = (area.x + (area.w - w) / 2.0).round();
        let topo = area.y + ui.px(24.0);
        let ic = ui.px(48.0);
        ui.r.draw_image(crate::tarefas::janela::ICONE, Rect::new(x, topo, ic, ic), 1.0);
        ui.forte("Gerenciador de tarefas", Rect::new(x + ui.px(64.0), topo + ui.px(2.0), w, ui.px(26.0)), 18.0, cor::TEXTO, Align::Left);
        ui.texto("Parte da Ilhota", Rect::new(x + ui.px(64.0), topo + ui.px(28.0), w, ui.px(20.0)), 13.0, cor::TEXTO2, Align::Left);
        let card = Rect::new(x, topo + ui.px(72.0), w, ui.px(3.0 * 48.0));
        ui.cartao(card);
        let linhas = [("Versão", d.versao), ("Permissão", permissao(d)), ("Repositório", REPOSITORIO)];
        for (i, (nome, v)) in linhas.into_iter().enumerate() {
            let y = card.y + ui.px(48.0) * i as f32;
            if i > 0 {
                ui.traco_h(card.x, y, card.w);
            }
            ui.texto(nome, Rect::new(card.x + ui.px(18.0), y, ui.px(120.0), ui.px(48.0)), 13.0, cor::TEXTO2, Align::Left);
            ui.texto(v, Rect::new(card.x + ui.px(150.0), y, card.w - ui.px(160.0), ui.px(48.0)), 13.0, cor::TEXTO, Align::Left);
        }
        let y = card.y + card.h + ui.px(16.0);
        ui.botao(Rect::new(x, y, ui.px(160.0), ui.px(32.0)), "Abrir repositório", Id::Botao(ABRIR), false);
        ui.botao(Rect::new(x + ui.px(172.0), y, ui.px(180.0), ui.px(32.0)), "Copiar diagnóstico", Id::Botao(COPIAR), false);
        if let Some((erro, a)) = &self.aviso {
            ui.texto(a, Rect::new(x + ui.px(364.0), y, w - ui.px(364.0), ui.px(32.0)), 12.5, if *erro { cor::PERIGO } else { cor::TEXTO2 }, Align::Left);
        }
        ui.texto("O diagnóstico não inclui listas de processos, caminhos, nome do computador nem endereços.", Rect::new(x, y + ui.px(44.0), w, ui.px(20.0)), 12.0, cor::TEXTO3, Align::Left);
    }

    fn clicar(&mut self, id: Id, d: &Dados) -> Efeito {
        self.aviso = None;
        match id {
            Id::Botao(ABRIR) => Efeito::Executar {
                codigo: ABRIR as u32,
                acao: Box::new(|| {
                    crate::launcher_sys::open(REPOSITORIO);
                    None
                }),
            },
            Id::Botao(COPIAR) => {
                let texto = diagnostico(d);
                Efeito::Executar { codigo: COPIAR as u32, acao: Box::new(move || (!crate::set_clipboard(&texto)).then(|| "Não deu para copiar".into())) }
            }
            _ => Efeito::Nada,
        }
    }

    fn concluido(&mut self, codigo: u32, erro: Option<String>) {
        self.aviso = match erro {
            Some(e) => Some((true, e)),
            None => (codigo == COPIAR as u32).then(|| (false, "Copiado".into())),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostico_sem_processos_nem_caminhos() {
        let mut d = Dados { versao: "9.9.9", ..Default::default() };
        d.procs.push(crate::tarefas::coleta::Proc { exe: "segredo.exe".into(), caminho: r"C:\Users\alguem\segredo.exe".into(), ..Default::default() });
        d.tot.ficha = std::sync::Arc::new(crate::tarefas::coleta::Ficha { computador: "PC-DO-FULANO".into(), ..Default::default() });
        let t = diagnostico(&d);
        assert!(t.starts_with("Ilhota 9.9.9") && !t.contains("segredo") && !t.contains("FULANO") && !t.contains('\\'), "{t}");
    }
}
