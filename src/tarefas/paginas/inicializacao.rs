//! Página "Inicialização": o que abre junto com o sistema, com chave liga/desliga
//! compatível com o Gerenciador de Tarefas e exclusão, sempre com confirmação.

#[cfg_attr(windows, path = "../sis_inicializacao.rs")]
#[cfg_attr(not(windows), path = "../sis_inicializacao_linux.rs")]
mod sis;

use super::servicos::comum::{self, Vigia};
use crate::render::{with_alpha, Align, Rect};
use crate::platform::por_sistema;
use crate::tarefas::base::*;
use crate::tarefas::pagina::{Dados, Efeito, ItemMenu, Pagina, VK_DELETE, VK_DOWN, VK_SPACE, VK_UP};
use sis::{Item, Origem};
use std::time::Duration;

const FILTRO: u16 = 1;
const ALTERNAR: u32 = 2;
const EXCLUIR: u32 = 3;
const LOCAL: u32 = 4;
/// Menu do filtro: `FILTRADO + índice em FILTROS`.
const FILTRADO: u32 = 10;
#[cfg(not(windows))]
const FILTROS: [&str; 3] = ["Todos", "Do usuário", "Do sistema"];
#[cfg(windows)]
const FILTROS: [&str; 5] = ["Todos", "Registro", "Pasta Inicializar", "Aplicativo empacotado", "Tarefa agendada"];

/// Índice em `FILTROS`.
#[cfg(not(windows))]
fn categoria(o: &Origem) -> usize {
    1 + o.todos as usize
}

#[cfg(not(windows))]
fn local(o: &Origem) -> &'static str {
    if o.todos { "Sistema (todos os usuários)" } else { "Usuário atual" }
}

/// Dá para excluir (o do sistema só se desliga).
#[cfg(not(windows))]
fn excluivel(o: &Origem) -> bool {
    !o.todos
}

#[cfg(windows)]
fn excluivel(o: &Origem) -> bool {
    !matches!(o, Origem::Pacote { .. })
}

/// Índice em `FILTROS`.
#[cfg(windows)]
fn categoria(o: &Origem) -> usize {
    match o {
        Origem::Registro { .. } => 1,
        Origem::Pasta { .. } => 2,
        Origem::Pacote { .. } => 3,
        Origem::Tarefa { .. } => 4,
    }
}

#[cfg(windows)]
fn local(o: &Origem) -> &'static str {
    match o {
        Origem::Registro { todos: false, .. } => "Registro (usuário atual)",
        Origem::Registro { bits32: false, .. } => "Registro (todos)",
        Origem::Registro { .. } => "Registro (todos, 32 bits)",
        Origem::Pasta { todos: false, .. } => "Pasta Inicializar (usuário atual)",
        Origem::Pasta { .. } => "Pasta Inicializar (todos)",
        Origem::Pacote { .. } => "Aplicativo empacotado",
        Origem::Tarefa { .. } => "Tarefa agendada",
    }
}

const SISTEMA: &str = por_sistema("o Windows", "o sistema");

enum Pedido {
    Alternar(Origem, bool),
    Excluir(Box<Item>),
}

#[derive(Default)]
pub struct Inicializacao {
    lista: Vec<Item>,
    carregado: bool,
    vigia: Vigia<sis::Lista>,
    /// Ícones esperando o próximo desenho.
    icones: Vec<(String, crate::tarefas::tipos::Icone)>,
    col: usize,
    inverte: bool,
    filtro: usize,
    busca: String,
    sel: Option<Origem>,
    rol: Rolagem,
    aviso: Option<String>,
    pintadas: Vec<Origem>,
    pendente: Option<Pedido>,
}

impl Inicializacao {
    fn visiveis(&self) -> Vec<usize> {
        let b = self.busca.to_lowercase();
        let mut v: Vec<usize> = (0..self.lista.len())
            .filter(|&i| {
                let it = &self.lista[i];
                (self.filtro == 0 || categoria(&it.origem) == self.filtro) && (b.is_empty() || [&it.nome, &it.entrada, &it.editor, &it.comando].iter().any(|t| t.to_lowercase().contains(&b)))
            })
            .collect();
        v.sort_by_cached_key(|&i| {
            let it = &self.lista[i];
            let chave = match self.col {
                1 => comum::ordem(&it.editor),
                2 => (!it.ligado).to_string(),
                3 => local(&it.origem).into(),
                4 => it.comando.to_lowercase(),
                _ => String::new(),
            };
            (chave, comum::ordem(&it.nome))
        });
        if self.inverte {
            v.reverse();
        }
        v
    }

    fn selecionado(&self) -> Option<&Item> {
        let sel = self.sel.as_ref()?;
        self.visiveis().into_iter().map(|i| &self.lista[i]).find(|i| i.origem == *sel)
    }

    fn pedir_alternar(&mut self) -> Efeito {
        let Some(it) = self.selecionado().filter(|i| !i.travado) else { return Efeito::Nada };
        let ligar = !it.ligado;
        let (titulo, texto) = if ligar {
            ("Ativar na inicialização", format!("\"{}\" voltará a abrir junto com {SISTEMA}. Ativar?", it.nome))
        } else {
            ("Desativar na inicialização", format!("\"{}\" deixará de abrir junto com {SISTEMA}.{} Desativar?", it.nome, if cfg!(not(windows)) && categoria(&it.origem) == 2 { " Ele veio com o sistema: algum recurso da área de trabalho pode parar." } else { "" }))
        };
        self.pendente = Some(Pedido::Alternar(it.origem.clone(), ligar));
        Efeito::Confirmar { titulo: titulo.into(), texto, codigo: 0 }
    }

    fn receber_lista(&mut self, (itens, icones): sis::Lista) {
        self.lista = itens;
        self.icones.extend(icones);
        self.carregado = true;
    }

    fn pedir_excluir(&mut self) -> Efeito {
        let Some(it) = self.selecionado().filter(|i| excluivel(&i.origem)) else { return Efeito::Nada };
        #[cfg(not(windows))]
        let onde = "O atalho vai para a Lixeira";
        #[cfg(windows)]
        let onde = match &it.origem {
            Origem::Registro { .. } => "O valor é apagado do registro",
            Origem::Pasta { .. } => "O atalho vai para a Lixeira",
            _ => "A tarefa é removida do Agendador de Tarefas",
        };
        let texto = format!("Excluir \"{}\" da inicialização?\n\n{onde}. O programa continua instalado.", it.nome);
        self.pendente = Some(Pedido::Excluir(Box::new(it.clone())));
        Efeito::Confirmar { titulo: "Excluir item de inicialização".into(), texto, codigo: 0 }
    }

    fn mover(&mut self, delta: i32) {
        let v = self.visiveis();
        if v.is_empty() {
            return;
        }
        let pos = v.iter().position(|&i| Some(&self.lista[i].origem) == self.sel.as_ref());
        let novo = pos.map_or(0, |p| (p as i32 + delta).clamp(0, v.len() as i32 - 1) as usize);
        self.sel = Some(self.lista[v[novo]].origem.clone());
        self.rol.mostrar(novo);
    }
}

fn desenhar_linha(ui: &mut Ui, i: usize, linha: Rect, cel: &[Rect], it: &Item) {
    let lado = ui.px(16.0);
    let ir = Rect::new(cel[0].x, linha.y + ((linha.h - lado) / 2.0).round(), lado, lado);
    if !ui.icone_de(if cfg!(windows) { &it.exe } else { &it.entrada }, ir) {
        // janela genérica
        ui.icone('\u{E737}', ir, 13.0, cor::TEXTO3);
    }
    let tx = cel[0].x + ui.px(28.0);
    let fim = cel[0].x + cel[0].w;
    let selo = if it.ausente { ui.largura("Arquivo ausente", 11.5).ceil() + ui.px(16.0) } else { 0.0 };
    let espaco = (fim - tx - if it.ausente { selo + ui.px(8.0) } else { 0.0 }).max(0.0);
    let nw = ui.largura(&it.nome, 13.0).ceil().min(espaco);
    ui.texto(&it.nome, Rect::new(tx, linha.y, nw + ui.px(2.0), linha.h), 13.0, cor::TEXTO, Align::Left);
    if it.ausente {
        let h = ui.px(19.0);
        let rc = Rect::new(tx + nw + ui.px(8.0), linha.y + ((linha.h - h) / 2.0).round(), selo, h);
        ui.moldura(rc, 9.5, cor::CARTAO, with_alpha(cor::CALOR, 0.6));
        ui.texto("Arquivo ausente", rc, 11.5, cor::CALOR, Align::Center);
    }
    let editor = if it.editor.is_empty() { "—" } else { &it.editor };
    ui.texto(editor, cel[1], 13.0, cor::TEXTO3, Align::Left);

    let cy = linha.y + ((linha.h - ui.px(20.0)) / 2.0).round();
    ui.alterna(cel[2].x, cy, it.ligado, Id::Alterna(i as u16));
    if it.travado {
        // véu: a chave não pode mudar
        ui.r.round_rect(Rect::new(cel[2].x, cy, ui.px(40.0), ui.px(20.0)), ui.px(10.0), with_alpha(cor::CARTAO, 0.55));
    }
    let tw = Rect::new(cel[2].x + ui.px(48.0), linha.y, (cel[2].w - ui.px(48.0)).max(0.0), linha.h);
    ui.texto(if it.ligado { "Ativado" } else { "Desativado" }, tw, 13.0, if it.ligado { cor::TEXTO } else { cor::TEXTO3 }, Align::Left);
    ui.texto(local(&it.origem), cel[3], 13.0, cor::TEXTO3, Align::Left);
    ui.mono(&it.comando, cel[4], 12.0, cor::TEXTO3, Align::Left);
}

impl Pagina for Inicializacao {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        self.vigia.desenhada();
        // com a atualização pausada não chega amostra: a carga sai daqui
        if !self.carregado || self.vigia.urgente() {
            self.amostra(d);
        }
        if let Some(l) = self.vigia.pronto() {
            self.receber_lista(l);
        }
        for (chave, i) in self.icones.drain(..) {
            ui.por_icone(&chave, i);
        }
        let v = self.visiveis();
        let ligados = self.lista.iter().filter(|i| i.ligado).count();
        let contagem = if self.carregado { format!("{ligados} de {} ativados", self.lista.len()) } else { "Carregando…".into() };
        let dentro = comum::cartao_com_rodape(ui, area, &contagem, por_sistema("O que for desativado pode ser ativado de novo. Itens de todos os usuários exigem administrador.", "O que for desativado pode ser ativado de novo. Vale a partir da próxima vez que você entrar."), self.aviso.as_deref());
        let col = |titulo, largura| Coluna { titulo, total: None, largura, alinhar: Align::Left };
        let colunas = [col("Nome", 272.0), col(por_sistema("Editor", "Descrição"), 172.0), col("Status", 136.0), col("Local", 234.0), col("Comando", 0.0)];
        let (lista, sel) = (&self.lista, &self.sel);
        ui.tabela(
            dentro,
            &colunas,
            (self.col, !self.inverte),
            v.len(),
            &mut self.rol,
            &|i| if sel.as_ref() == Some(&lista[v[i]].origem) { Estado::Marcada } else { Estado::Normal },
            &mut |ui, i, linha, cel| desenhar_linha(ui, i, linha, cel, &lista[v[i]]),
        );
        comum::seta_filtro(ui, dentro, &colunas, 3, self.filtro != 0, Id::Botao(FILTRO));
        self.pintadas = v.iter().map(|&i| self.lista[i].origem.clone()).collect();
    }

    fn clicar(&mut self, id: Id, _d: &Dados) -> Efeito {
        match id {
            Id::Linha(i) => {
                self.sel = self.pintadas.get(i).cloned();
                self.aviso = None;
            }
            Id::Alterna(i) => {
                self.sel = self.pintadas.get(i as usize).cloned();
                self.aviso = None;
                return self.pedir_alternar();
            }
            Id::Coluna(i) => {
                self.inverte = self.col == i && !self.inverte;
                self.col = i;
            }
            Id::Botao(FILTRO) => {
                return Efeito::Menu(FILTROS.iter().enumerate().map(|(i, n)| ItemMenu { marcado: i == self.filtro, ..ItemMenu::novo(FILTRADO + i as u32, n) }).collect());
            }
            _ => {}
        }
        Efeito::Nada
    }

    // o segundo clique na chave não repete a pergunta
    fn duplo(&mut self, _id: Id, _d: &Dados) -> Efeito {
        Efeito::Nada
    }

    fn menu(&mut self, id: Id, _d: &Dados) -> Vec<ItemMenu> {
        let i = match id {
            Id::Linha(i) => i,
            Id::Alterna(i) => i as usize,
            _ => return Vec::new(),
        };
        self.sel = self.pintadas.get(i).cloned();
        let Some(it) = self.selecionado() else { return Vec::new() };
        let mut v = vec![
            ItemMenu { ativo: !it.travado, ..ItemMenu::novo(ALTERNAR, if it.ligado { "Desativar" } else { "Ativar" }) },
            ItemMenu { ativo: !it.ausente && !it.exe.is_empty(), ..ItemMenu::novo(LOCAL, "Abrir local do arquivo") },
        ];
        if excluivel(&it.origem) {
            v.push(ItemMenu::novo(0, ""));
            v.push(ItemMenu::novo(EXCLUIR, "Excluir"));
        }
        v
    }

    fn escolher(&mut self, item: u32, _d: &Dados) -> Efeito {
        match item {
            ALTERNAR => self.pedir_alternar(),
            EXCLUIR => self.pedir_excluir(),
            LOCAL => {
                let Some(exe) = self.selecionado().map(|i| i.exe.clone()) else { return Efeito::Nada };
                Efeito::Executar {
                    codigo: LOCAL,
                    acao: Box::new(move || comum::abrir_local(std::path::Path::new(&exe), false)),
                }
            }
            i if (FILTRADO..FILTRADO + FILTROS.len() as u32).contains(&i) => {
                self.filtro = (i - FILTRADO) as usize;
                self.rol.pos = 0.0;
                Efeito::Nada
            }
            _ => Efeito::Nada,
        }
    }

    fn confirmado(&mut self, _codigo: u32, _d: &Dados) -> Efeito {
        let acao: Box<dyn FnOnce() -> Option<String> + Send> = match self.pendente.take() {
            Some(Pedido::Alternar(o, ligar)) => Box::new(move || sis::alternar(&o, ligar)),
            Some(Pedido::Excluir(it)) => Box::new(move || sis::excluir(&it)),
            None => return Efeito::Nada,
        };
        Efeito::Executar { codigo: 0, acao }
    }

    fn concluido(&mut self, codigo: u32, erro: Option<String>) {
        if codigo != LOCAL {
            self.aviso = erro;
            self.vigia.recarregar();
        }
    }

    fn tecla(&mut self, vk: u16, _ctrl: bool, _d: &Dados) -> Option<Efeito> {
        match vk {
            v if v == VK_DELETE.0 && self.busca.is_empty() => return Some(self.pedir_excluir()),
            v if v == VK_SPACE.0 && self.busca.is_empty() => return Some(self.pedir_alternar()),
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
        Some(por_sistema("Pesquisar por nome, editor ou comando", "Pesquisar por nome, descrição ou comando"))
    }

    fn busca(&mut self) -> Option<&mut String> {
        Some(&mut self.busca)
    }

    fn buscou(&mut self) {
        self.rol.pos = 0.0;
    }

    fn amostra(&mut self, _d: &Dados) {
        if let Some(l) = self.vigia.passo(Duration::from_secs(10), sis::coletor) {
            self.receber_lista(l);
        }
    }

    #[cfg(windows)]
    fn dados_falsos(&mut self) {
        let it = |nome: &str, editor: &str, ligado: bool, origem: Origem, comando: &str| Item {
            nome: nome.into(),
            entrada: nome.into(),
            editor: editor.into(),
            comando: comando.into(),
            exe: String::new(),
            ligado,
            travado: false,
            ausente: false,
            origem,
        };
        let reg = |todos, bits32, v: &str| Origem::Registro { todos, bits32, valor: v.into() };
        let pacote = |f: &str| Origem::Pacote { familia: f.into(), id: "Inicio".into() };
        self.lista = vec![
            Item { travado: true, ..it("Aplicativo gerenciado", "Exemplo", true, pacote("Exemplo.Gerenciado"), "\"C:\\Program Files\\WindowsApps\\Exemplo.Gerenciado\\App.exe\"") },
            Item { ausente: true, ..it("AtualizadorAntigo", "", true, reg(true, true, "AtualizadorAntigo"), "\"C:\\Program Files (x86)\\Sumiu\\updater.exe\" /silent") },
            it("OneDrive", "Microsoft Corporation", false, reg(false, false, "OneDrive"), "\"C:\\Users\\eu\\AppData\\Local\\Microsoft\\OneDrive\\OneDrive.exe\" /background"),
            it("SecurityHealth", "Microsoft Corporation", true, reg(true, false, "SecurityHealth"), "C:\\WINDOWS\\system32\\SecurityHealthSystray.exe"),
            it("Capturador", "Exemplo", true, Origem::Pasta { todos: false, arquivo: "Capturador.lnk".into() }, "\"C:\\Program Files\\Capturador\\Capturador.exe\""),
            it("Steam", "Valve Corporation", true, reg(false, false, "Steam"), "\"C:\\Program Files (x86)\\Steam\\steam.exe\" -silent"),
            it("Terminal", "Microsoft Corporation", false, pacote("Microsoft.WindowsTerminal"), "\"C:\\Program Files\\WindowsApps\\Microsoft.WindowsTerminal\\WindowsTerminal.exe\""),
            it("Sincronizador de exemplo", "Exemplo", true, Origem::Tarefa { caminho: "\\Exemplo\\Sincronizar".into() }, "\"C:\\Program Files\\Exemplo\\sync.exe\" --logon"),
        ];
        self.carregado = true;
    }

    #[cfg(target_os = "linux")]
    fn dados_falsos(&mut self) {
        let it = |nome: &str, editor: &str, ligado: bool, todos: bool, exe: &str| Item {
            nome: nome.into(),
            entrada: format!("{nome}.desktop"),
            editor: editor.into(),
            comando: exe.into(),
            exe: exe.into(),
            ligado,
            travado: false,
            ausente: false,
            origem: Origem { todos, arquivo: format!("{nome}.desktop") },
        };
        self.lista = vec![
            Item { ausente: true, ..it("Atualizador antigo", "", true, false, "/opt/sumiu/atualizador") },
            it("Conta de exemplo", "Sincroniza a agenda", true, true, "/usr/lib/exemplo-conta"),
            it("Steam", "Loja e biblioteca de jogos", true, false, "/usr/bin/steam -silent"),
            it("Sincronizador", "Arquivos na nuvem", false, false, "/usr/bin/sincronizador --fundo"),
        ];
        self.carregado = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn filtro_por_local_e_confirmacao() {
        let mut p = Inicializacao::default();
        p.dados_falsos();
        p.filtro = 3;
        assert_eq!(p.visiveis().len(), 2);
        p.pintadas = p.visiveis().iter().map(|&i| p.lista[i].origem.clone()).collect();
        let d = Dados::default();
        // travado por política: nem pergunta; pacote não se exclui
        assert!(matches!(p.clicar(Id::Alterna(0), &d), Efeito::Nada));
        assert!(matches!(p.clicar(Id::Alterna(1), &d), Efeito::Confirmar { .. }));
        assert!(matches!(p.escolher(EXCLUIR, &d), Efeito::Nada));
        p.filtro = 0;
        p.busca = "steam".into();
        p.sel = Some(p.lista[p.visiveis()[0]].origem.clone());
        assert!(matches!(p.escolher(EXCLUIR, &d), Efeito::Confirmar { .. }));
    }
}
