//! Página "Serviços": lista os serviços do sistema e, sempre com confirmação,
//! inicia, para, reinicia, muda o tipo de inicialização e exclui.

#[path = "../comum.rs"]
pub mod comum;
#[cfg_attr(windows, path = "../sis_servicos.rs")]
#[cfg_attr(not(windows), path = "../sis_servicos_linux.rs")]
mod sis;

use crate::render::{Align, Rect};
use crate::platform::por_sistema;
use crate::tarefas::base::*;
use crate::tarefas::pagina::{Dados, Efeito, ItemMenu, Pagina, VK_DELETE, VK_DOWN, VK_UP};
use comum::Vigia;
use sis::{Acao, Servico, Tipo};
use std::time::Duration;

const INICIAR: u16 = 1;
const PARAR: u16 = 2;
const REINICIAR: u16 = 3;
const FILTRO: u16 = 4;
const EXCLUIR: u16 = 5;
/// Menu do tipo: `TIPO + índice em TIPOS`.
const TIPO: u16 = 10;
/// Menu do filtro: `ESTADO + índice em FILTROS`.
const ESTADO: u16 = 20;
#[cfg(windows)]
const TIPOS: &[Tipo] = &[Tipo::Automatico, Tipo::Atrasado, Tipo::Manual, Tipo::Desativado];
#[cfg(not(windows))]
const TIPOS: &[Tipo] = &[Tipo::Automatico, Tipo::Manual, Tipo::Desativado];
const FILTROS: [&str; 3] = ["Todos", "Em execução", "Parados"];
const PARADO: u32 = 1;
const RODANDO: u32 = 4;
// só no Linux
const CONCLUIDO: u32 = 8;
const FALHOU: u32 = 9;

fn estado_nome(e: u32) -> &'static str {
    match e {
        PARADO => "Parado",
        2 => "Iniciando",
        3 => "Parando",
        RODANDO => "Em execução",
        5 => "Retomando",
        6 => "Pausando",
        7 => "Pausado",
        CONCLUIDO => "Concluído",
        FALHOU => "Falhou",
        _ => "—",
    }
}

#[derive(Default)]
pub struct Servicos {
    lista: Vec<Servico>,
    carregado: bool,
    vigia: Vigia<Vec<Servico>>,
    col: usize,
    inverte: bool,
    /// 0 todos, 1 em execução, 2 parados.
    filtro: usize,
    busca: String,
    /// Nome curto do selecionado.
    sel: Option<String>,
    rol: Rolagem,
    aviso: Option<String>,
    /// Nomes das linhas na tela, para o clique valer para o que se vê.
    pintadas: Vec<String>,
    pendente: Option<(String, Acao)>,
}

impl Servicos {
    fn receber_lista(&mut self, l: Vec<Servico>) {
        self.lista = l;
        self.carregado = true;
    }

    /// Índices visíveis, já filtrados e ordenados.
    fn visiveis(&self) -> Vec<usize> {
        let b = self.busca.to_lowercase();
        let mut v: Vec<usize> = (0..self.lista.len())
            .filter(|&i| {
                let s = &self.lista[i];
                let estado = match self.filtro {
                    1 => s.estado == RODANDO,
                    2 => s.estado == PARADO || s.estado == FALHOU,
                    _ => true,
                };
                estado && (b.is_empty() || [&s.titulo, &s.nome, &s.descricao].iter().any(|t| t.to_lowercase().contains(&b)) || (s.pid != 0 && s.pid.to_string() == b))
            })
            .collect();
        v.sort_by_cached_key(|&i| {
            let s = &self.lista[i];
            let chave = match self.col {
                1 => comum::ordem(&s.nome),
                2 => format!("{:010}", s.pid),
                3 => estado_nome(s.estado).into(),
                4 => s.tipo.nome().into(),
                5 => comum::ordem(&s.descricao),
                _ => String::new(),
            };
            (chave, comum::ordem(&s.titulo))
        });
        if self.inverte {
            v.reverse();
        }
        v
    }

    /// O selecionado, se estiver aparecendo (escondido pelo filtro não age).
    fn selecionado(&self) -> Option<&Servico> {
        let sel = self.sel.as_ref()?;
        self.visiveis().into_iter().map(|i| &self.lista[i]).find(|s| s.nome == *sel)
    }

    fn pode(&self, acao: Acao) -> bool {
        self.selecionado().is_some_and(|s| match acao {
            Acao::Iniciar => (s.estado == PARADO || s.estado == FALHOU) && s.tipo != Tipo::Desativado,
            Acao::Parar | Acao::Reiniciar => s.estado == RODANDO,
            Acao::Mudar(t) => s.tipo != t && sis::muda_para(s.tipo, t),
            // a unidade é do pacote: quem a tira é o gerenciador de pacotes
            Acao::Excluir => cfg!(windows),
        })
    }

    /// Toda mudança passa por aqui: guarda o alvo e pergunta.
    fn pedir(&mut self, acao: Acao) -> Efeito {
        if !self.pode(acao) {
            return Efeito::Nada;
        }
        let Some(s) = self.selecionado() else { return Efeito::Nada };
        let (nome, titulo) = (s.nome.clone(), s.titulo.clone());
        let (cab, texto) = match acao {
            Acao::Iniciar => ("Iniciar serviço", format!("Iniciar \"{titulo}\"?")),
            Acao::Parar => ("Parar serviço", format!("Parar \"{titulo}\"? Programas que dependem dele podem falhar.{}", sis::risco(&nome))),
            Acao::Reiniciar => ("Reiniciar serviço", format!("Reiniciar \"{titulo}\"?{}", sis::risco(&nome))),
            Acao::Mudar(t) => ("Tipo de inicialização", format!("Mudar \"{titulo}\" para \"{}\"?{}", t.nome(), if t == Tipo::Desativado { sis::risco(&nome) } else { "" })),
            Acao::Excluir => {
                let mut t = format!("Excluir o serviço \"{titulo}\" ({nome})? O serviço e a configuração dele saem do Windows e isso não pode ser desfeito.");
                if s.binario.to_lowercase().contains("\\windows\\") || s.binario.to_lowercase().contains("%systemroot%") {
                    t += "\n\nAtenção: o programa dele fica na pasta do Windows e pode ser parte do sistema.";
                }
                if s.estado != PARADO {
                    t += "\n\nEle está em execução: será excluído quando parar.";
                }
                ("Excluir serviço", t)
            }
        };
        self.pendente = Some((nome, acao));
        Efeito::Confirmar { titulo: cab.into(), texto, codigo: 0 }
    }

    fn itens_menu(&self) -> Vec<ItemMenu> {
        let item = |id: u16, texto: &str, a: Acao| ItemMenu { ativo: self.pode(a), ..ItemMenu::novo(id as u32, texto) };
        let tipo = self.selecionado().map(|s| s.tipo);
        let mut v = vec![item(INICIAR, "Iniciar", Acao::Iniciar), item(PARAR, "Parar", Acao::Parar), item(REINICIAR, "Reiniciar", Acao::Reiniciar), ItemMenu::novo(0, "")];
        for (i, &t) in TIPOS.iter().enumerate() {
            v.push(ItemMenu { marcado: tipo == Some(t), ativo: tipo.is_some_and(|a| a == t || sis::muda_para(a, t)), ..ItemMenu::novo((TIPO as usize + i) as u32, t.nome()) });
        }
        if cfg!(windows) {
            v.push(ItemMenu::novo(0, ""));
            v.push(item(EXCLUIR, "Excluir serviço", Acao::Excluir));
        }
        v
    }

    fn mover(&mut self, delta: i32) {
        let v = self.visiveis();
        if v.is_empty() {
            return;
        }
        let pos = v.iter().position(|&i| Some(&self.lista[i].nome) == self.sel.as_ref());
        let novo = pos.map_or(0, |p| (p as i32 + delta).clamp(0, v.len() as i32 - 1) as usize);
        self.sel = Some(self.lista[v[novo]].nome.clone());
        self.rol.mostrar(novo);
    }
}

impl Pagina for Servicos {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        self.vigia.desenhada();
        // com a atualização pausada não chega amostra: a carga sai daqui
        if !self.carregado || self.vigia.urgente() {
            self.amostra(d);
        }
        if let Some(l) = self.vigia.pronto() {
            self.receber_lista(l);
        }
        let v = self.visiveis();
        let rodando = self.lista.iter().filter(|s| s.estado == RODANDO).count();
        let contagem = if self.carregado { format!("{rodando} de {} em execução", self.lista.len()) } else { "Carregando…".into() };
        let dentro = comum::cartao_com_rodape(ui, area, &contagem, por_sistema("A maioria das mudanças em serviços exige administrador.", "Os do sistema pedem a senha de administrador; os do usuário, não."), self.aviso.as_deref());
        let col = |titulo, largura, alinhar| Coluna { titulo, total: None, largura, alinhar };
        let colunas = [
            col("Serviço", 242.0, Align::Left),
            col("Nome", if cfg!(windows) { 148.0 } else { 210.0 }, Align::Left),
            col("PID", 62.0, Align::Right),
            col("Status", 110.0, Align::Left),
            col("Tipo de inicialização", if cfg!(windows) { 240.0 } else { 170.0 }, Align::Left),
            col(por_sistema("Descrição", "Arquivo da unidade"), 0.0, Align::Left),
        ];
        let (lista, sel) = (&self.lista, &self.sel);
        ui.tabela(
            dentro,
            &colunas,
            (self.col, !self.inverte),
            v.len(),
            &mut self.rol,
            &|i| if sel.as_ref() == Some(&lista[v[i]].nome) { Estado::Marcada } else { Estado::Normal },
            &mut |ui, i, linha, cel| {
                let s = &lista[v[i]];
                ui.texto(&s.titulo, cel[0], 13.0, cor::TEXTO, Align::Left);
                ui.texto(&s.nome, cel[1], 13.0, cor::TEXTO3, Align::Left);
                if s.pid != 0 {
                    ui.texto(&s.pid.to_string(), cel[2], 12.5, cor::TEXTO3, Align::Right);
                }
                let bolinha = match s.estado {
                    RODANDO => cor::REDE,
                    PARADO | CONCLUIDO => cor::TEXTO3,
                    FALHOU => cor::PERIGO,
                    _ => cor::DISCO,
                };
                ui.r.circle(cel[3].x + ui.px(3.0), linha.y + linha.h / 2.0, 3.5 * ui.r.scale, bolinha);
                let st = Rect::new(cel[3].x + ui.px(14.0), linha.y, (cel[3].w - ui.px(14.0)).max(0.0), linha.h);
                ui.texto(estado_nome(s.estado), st, 13.0, cor::TEXTO, Align::Left);
                let ct = match s.tipo {
                    Tipo::Desativado => cor::CALOR,
                    Tipo::Manual | Tipo::Outro => cor::TEXTO3,
                    _ => cor::TEXTO,
                };
                ui.texto(s.tipo.nome(), cel[4], 13.0, ct, Align::Left);
                ui.texto(&s.descricao, cel[5], 13.0, cor::TEXTO3, Align::Left);
            },
        );
        comum::seta_filtro(ui, dentro, &colunas, 3, self.filtro != 0, Id::Botao(FILTRO));
        self.pintadas = v.iter().map(|&i| self.lista[i].nome.clone()).collect();
    }

    fn clicar(&mut self, id: Id, _d: &Dados) -> Efeito {
        match id {
            Id::Linha(i) => {
                self.sel = self.pintadas.get(i).cloned();
                self.aviso = None;
            }
            Id::Coluna(i) => {
                self.inverte = self.col == i && !self.inverte;
                self.col = i;
            }
            Id::Botao(INICIAR) => return self.pedir(Acao::Iniciar),
            Id::Botao(PARAR) => return self.pedir(Acao::Parar),
            Id::Botao(REINICIAR) => return self.pedir(Acao::Reiniciar),
            Id::Botao(FILTRO) => {
                return Efeito::Menu(FILTROS.iter().enumerate().map(|(i, n)| ItemMenu { marcado: i == self.filtro, ..ItemMenu::novo((ESTADO as usize + i) as u32, n) }).collect());
            }
            _ => {}
        }
        Efeito::Nada
    }

    fn menu(&mut self, id: Id, _d: &Dados) -> Vec<ItemMenu> {
        let Id::Linha(i) = id else { return Vec::new() };
        self.sel = self.pintadas.get(i).cloned();
        self.itens_menu()
    }

    fn escolher(&mut self, item: u32, _d: &Dados) -> Efeito {
        let item = item as u16;
        match item {
            INICIAR => self.pedir(Acao::Iniciar),
            PARAR => self.pedir(Acao::Parar),
            REINICIAR => self.pedir(Acao::Reiniciar),
            EXCLUIR => self.pedir(Acao::Excluir),
            i if (TIPO..TIPO + TIPOS.len() as u16).contains(&i) => self.pedir(Acao::Mudar(TIPOS[(i - TIPO) as usize])),
            i if (ESTADO..ESTADO + 3).contains(&i) => {
                self.filtro = (i - ESTADO) as usize;
                self.rol.pos = 0.0;
                Efeito::Nada
            }
            _ => Efeito::Nada,
        }
    }

    fn confirmado(&mut self, _codigo: u32, _d: &Dados) -> Efeito {
        let Some((nome, acao)) = self.pendente.take() else { return Efeito::Nada };
        Efeito::Executar { codigo: 0, acao: Box::new(move || sis::executar(&nome, acao)) }
    }

    fn concluido(&mut self, _codigo: u32, erro: Option<String>) {
        self.aviso = erro;
        self.vigia.recarregar();
    }

    fn tecla(&mut self, vk: u16, _ctrl: bool, _d: &Dados) -> Option<Efeito> {
        match vk {
            v if v == VK_DELETE.0 && self.busca.is_empty() => return Some(self.pedir(Acao::Excluir)),
            v if v == VK_DOWN.0 || v == VK_UP.0 => self.mover(if v == VK_DOWN.0 { 1 } else { -1 }),
            _ => return None,
        }
        Some(Efeito::Nada)
    }

    fn roda(&mut self, delta: f32, _x: f32, _y: f32) {
        self.rol.rolar(delta);
    }

    fn arrastar(&mut self, _id: Id, _x: f32, y: f32) {
        self.rol.arrastar(y);
    }

    fn dica_busca(&self) -> Option<&'static str> {
        Some(por_sistema("Pesquisar por nome, descrição ou PID", "Pesquisar por nome, arquivo ou PID"))
    }

    fn busca(&mut self) -> Option<&mut String> {
        Some(&mut self.busca)
    }

    fn buscou(&mut self) {
        self.rol.pos = 0.0;
    }

    fn botoes(&self, _d: &Dados) -> Vec<BotaoBarra> {
        [(INICIAR, '\u{E768}', Acao::Iniciar), (PARAR, '\u{E71A}', Acao::Parar), (REINICIAR, '\u{E72C}', Acao::Reiniciar)]
            .into_iter()
            .map(|(id, icone, a)| BotaoBarra { id, icone, texto: "", marcado: false, ativo: self.pode(a) })
            .collect()
    }

    fn amostra(&mut self, _d: &Dados) {
        if let Some(l) = self.vigia.passo(Duration::from_secs(if cfg!(windows) { 2 } else { 4 }), sis::coletor) {
            self.receber_lista(l);
        }
    }

    fn dados_falsos(&mut self) {
        use Tipo::*;
        let s = |titulo: &str, nome: &str, pid: u32, tipo: Tipo, descricao: &str| Servico {
            nome: nome.into(),
            titulo: titulo.into(),
            pid,
            estado: if pid == 0 { PARADO } else { RODANDO },
            tipo,
            descricao: descricao.into(),
            binario: String::new(),
        };
        self.lista = vec![
            s("Agendador de Tarefas", "Schedule", 1204, Automatico, "Permite configurar e agendar tarefas automáticas neste computador."),
            s("Áudio do Windows", "Audiosrv", 2894, Atrasado, "Gerencia o áudio para programas do Windows."),
            s("Cliente DHCP", "Dhcp", 2071, Atrasado, "Registra e atualiza endereços IP e registros DNS deste computador."),
            s("Cliente DNS", "Dnscache", 1785, Manual, "Mantém em cache os nomes DNS e registra o nome completo do computador."),
            s("Log de Eventos do Windows", "EventLog", 2337, Automatico, "Gerencia eventos e logs de eventos."),
            s("Logon de Rede", "Netlogon", 0, Desativado, "Mantém um canal seguro para autenticar usuários e serviços."),
            s("Registro Remoto", "RemoteRegistry", 0, Desativado, "Permite que usuários remotos modifiquem o registro deste computador."),
            s("Spooler de Impressão", "Spooler", 0, Automatico, "Coloca os trabalhos de impressão em fila e conversa com a impressora."),
            s("Temas", "Themes", 2731, Automatico, "Gerencia os temas da experiência do usuário."),
            s("Windows Search", "WSearch", 3280, Manual, "Indexa o conteúdo de arquivos, e-mails e outros itens."),
            s("Windows Update", "wuauserv", 3190, Manual, "Detecta, baixa e instala atualizações do Windows."),
        ];
        self.carregado = true;
        self.sel = Some("Audiosrv".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtra_ordena_e_so_age_no_que_aparece() {
        let mut p = Servicos::default();
        p.dados_falsos();
        let nomes = |p: &Servicos| p.visiveis().iter().map(|&i| p.lista[i].nome.clone()).collect::<Vec<_>>();
        p.filtro = 2;
        assert_eq!(nomes(&p), ["Netlogon", "RemoteRegistry", "Spooler"]);
        // o selecionado (em execução) está escondido: nenhuma ação
        assert!(!p.pode(Acao::Parar) && !p.pode(Acao::Excluir));
        p.filtro = 0;
        assert!(p.pode(Acao::Parar) && !p.pode(Acao::Iniciar));
        p.sel = Some("Netlogon".into());
        assert!(!p.pode(Acao::Iniciar), "desativado não inicia");
        p.busca = "2731".into();
        assert_eq!(nomes(&p), ["Themes"]);
        p.busca.clear();
        p.col = 1;
        p.inverte = true;
        assert_eq!(nomes(&p)[0], "wuauserv");
    }

    #[test]
    fn mudanca_so_depois_de_confirmar() {
        let mut p = Servicos::default();
        p.dados_falsos();
        let d = Dados::default();
        assert!(matches!(p.clicar(Id::Botao(PARAR), &d), Efeito::Confirmar { .. }));
        assert!(matches!(p.escolher(TIPO as u32 + TIPOS.len() as u32 - 1, &d), Efeito::Confirmar { .. }));
        #[cfg(windows)]
        assert!(matches!(p.escolher(EXCLUIR as u32, &d), Efeito::Confirmar { .. }));
    }
}
