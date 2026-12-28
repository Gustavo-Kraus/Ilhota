//! Página "Processos": faixa com os cinco recursos, a lista em três visões
//! (Apps, Árvore, Lista) com vários selecionados e o painel lateral de detalhes.

use crate::render::{Align, Color, Rect};
use crate::tarefas::ajustes::Ajustes;
use crate::tarefas::base::*;
use crate::tarefas::coleta::{agir, atualizar, detalhes, empresa, encerrar, Acao, Alvo, Detalhes, Proc, PRIORIDADES, TEMPO_REAL};
use crate::tarefas::pagina::{Dados, Efeito, ItemMenu, Pagina, VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_UP};
use super::servicos::comum::abrir_local;
use crate::platform::por_sistema;
use std::collections::{HashMap, HashSet, VecDeque};

// botões (`Id::Botao`)
const FINALIZAR: u16 = 1;
const FINALIZAR_ARVORE: u16 = 2;
const VER_APPS: u16 = 10;
const VER_ARVORE: u16 = 11;
const VER_LISTA: u16 = 12;
const OCULTAR: u16 = 13;
const PAINEL: u16 = 14;
const COPIAR_TUDO: u16 = 15;
const IR_AO_PAI: u16 = 16;

// itens de menu (0..10 são os dois botões de finalizar)
const EXPANDIR: u32 = 20;
const PRIORIDADE: u32 = 21;
const SUSPENDER: u32 = 22;
const RETOMAR: u32 = 23;
const EFICIENCIA: u32 = 24;
const FRENTE: u32 = 25;
const LOCAL: u32 = 26;
const COPIAR_NOME: u32 = 27;
const COPIAR_PID: u32 = 28;
const COPIAR_CAMINHO: u32 = 29;
const COPIAR_LINHA: u32 = 30;
/// Linux: SIGKILL (no Windows, finalizar já é isso).
const FORCAR: u32 = 31;
/// + índice em `PRIORIDADES`.
const PRIO: u32 = 100;

/// Códigos de `Efeito::Executar` que não são "finalizar".
const OUTRA: u32 = 50;

const FAIXA_H: f32 = 128.0;
const PAINEL_W: f32 = 348.0;
/// Janela mais estreita que isto não tem lugar para o painel.
const PAINEL_MIN: f32 = 1100.0;

const RISCO: &str = por_sistema("um processo do Windows. Finalizar pode travar ou desligar o computador", "um processo do sistema ou da sua sessão. Fechar pode travar o computador ou encerrar a sessão");

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Col {
    Nome,
    Pid,
    #[default]
    Cpu,
    Mem,
    Ler,
    Gravar,
    Gpu,
}

const COLUNAS: [Col; 7] = [Col::Nome, Col::Pid, Col::Cpu, Col::Mem, Col::Ler, Col::Gravar, Col::Gpu];

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Visao {
    #[default]
    Apps,
    Arvore,
    Lista,
}

#[derive(Clone, PartialEq, Debug)]
enum Sel {
    /// Todos os processos do mesmo programa (`Proc::grupo`).
    Grupo(String),
    Proc(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Nums {
    cpu: f32,
    mem: u64,
    ler: f64,
    gravar: f64,
    gpu: f32,
}

impl Nums {
    fn de(p: &Proc) -> Nums {
        Nums { cpu: p.cpu, mem: p.mem, ler: p.ler, gravar: p.gravar, gpu: p.gpu }
    }

    fn soma<'a>(procs: impl IntoIterator<Item = &'a Proc>) -> Nums {
        procs.into_iter().fold(Nums::default(), |s, p| Nums { cpu: s.cpu + p.cpu, mem: s.mem + p.mem, ler: s.ler + p.ler, gravar: s.gravar + p.gravar, gpu: s.gpu + p.gpu })
    }
}

/// O que identifica e enfeita uma linha.
#[derive(Clone, Debug, Default, PartialEq)]
struct Item {
    pid: u32,
    /// Nome do arquivo.
    arquivo: String,
    titulo: String,
    icone: String,
    n: Nums,
    suspenso: bool,
    eficiencia: bool,
    /// Degraus de recuo.
    nivel: u16,
    aberto: bool,
}

impl Item {
    fn de(p: &Proc) -> Item {
        Item { pid: p.pid, arquivo: p.exe.clone(), titulo: p.titulo.clone(), icone: p.chave_icone().into(), n: Nums::de(p), suspenso: p.suspenso, eficiencia: p.eficiencia, nivel: 0, aberto: false }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Linha {
    Secao(&'static str, usize),
    /// Um programa: soma dos processos dele. `n` > 1 pode abrir.
    Grupo { exe: String, n: usize, item: Item },
    /// Um processo; `filhos` > 0 só na árvore.
    Filho { pid: u32, filhos: usize, item: Item },
}

/// O que espera o "Sim" da pergunta.
enum Pendente {
    Encerrar,
    Agir(Acao),
}

#[derive(Default)]
pub struct Processos {
    col: Col,
    /// Ordem invertida (clicar de novo na coluna).
    inverte: bool,
    visao: Visao,
    ocultar: bool,
    painel_fechado: bool,
    busca: String,
    /// Programas abertos (visão Apps) e pais abertos (árvore).
    abertos: HashSet<String>,
    ramos: HashSet<u32>,
    /// O principal da seleção (âncora do Shift).
    sel: Option<Sel>,
    /// Vários selecionados (inclui o principal); vazio = só `sel`.
    marcados: Vec<Sel>,
    rol: Rolagem,
    rol_painel: Rolagem,
    area_painel: Rect,
    aviso: Option<String>,
    /// As linhas que estão na tela: o clique vale para elas, mesmo que uma
    /// amostra nova já tenha reordenado a lista.
    pintadas: Vec<Linha>,
    /// Alvos esperando o "Sim" da pergunta.
    pendente: Option<(Pendente, Vec<Alvo>)>,
    /// Ficha do processo do painel: (pid, dados).
    ficha: Option<(u32, Detalhes)>,
    /// CPU e memória da seleção, para os mini gráficos.
    hist: (VecDeque<f32>, VecDeque<f32>),
    hist_de: Vec<Sel>,
}

fn sel_de(l: &Linha) -> Option<Sel> {
    match l {
        Linha::Secao(..) => None,
        Linha::Grupo { exe, .. } => Some(Sel::Grupo(exe.clone())),
        Linha::Filho { pid, .. } => Some(Sel::Proc(*pid)),
    }
}

/// Fechar um destes derruba o Windows (ou a sessão): pede confirmação.
#[cfg(windows)]
pub fn critico(pid: u32, exe: &str) -> bool {
    pid <= 4 || ["system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "services.exe", "lsass.exe", "winlogon.exe", "dwm.exe"].contains(&exe.to_lowercase().as_str())
}

/// Fechar um destes derruba o sistema ou a sessão: pede confirmação.
#[cfg(not(windows))]
pub fn critico(pid: u32, exe: &str) -> bool {
    const SESSAO: [&str; 20] = [
        "kwin_wayland", "kwin_wayland_wrapper", "kwin_x11", "plasmashell", "ksmserver", "startplasma-wayland", "startplasma-x11", "kded6", "dbus-broker", "dbus-broker-launch", "dbus-daemon", "Xwayland", "Xorg", "sddm", "sddm-helper", "plasmalogin", "polkitd", "gnome-shell", "Hyprland", "sway",
    ];
    pid <= 2 || SESSAO.contains(&exe) || exe == "(sd-pam)" || exe.starts_with("systemd")
}

/// Do kernel, de outro usuário (sem caminho) ou peça interna do ambiente.
#[cfg(not(windows))]
fn do_sistema(p: &Proc) -> bool {
    p.app == crate::tarefas::tipos::KERNEL || p.caminho.is_empty() || (p.app.is_empty() && p.caminho.starts_with("/usr/lib"))
}

/// A própria Ilhota (no Linux, também a que está aberta em outro processo).
fn ilhota(a: &Alvo) -> bool {
    a.0 == std::process::id() || (cfg!(not(windows)) && a.1 == "ilhota")
}

/// Componente do Windows (ou protegido, sem caminho); o Explorer e os consoles aparecem sempre.
#[cfg(windows)]
fn do_sistema(p: &Proc) -> bool {
    if ["explorer.exe", "cmd.exe", "conhost.exe", "openconsole.exe", "powershell.exe", "pwsh.exe"].contains(&p.exe.to_lowercase().as_str()) {
        return false;
    }
    let windir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()).to_lowercase() + "\\";
    p.caminho.is_empty() || p.caminho.to_lowercase().starts_with(&windir)
}

/// `f` é filho de `p`? O pai tem de ser mais velho: os PIDs são reaproveitados.
fn filho_de(f: &Proc, p: &Proc) -> bool {
    f.pai == p.pid && f.pid != p.pid && p.criado <= f.criado
}

/// pid → filhos, na ordem da lista.
fn filhos_por_pai<'a>(procs: &[&'a Proc]) -> HashMap<u32, Vec<&'a Proc>> {
    let por_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, *p)).collect();
    let mut m: HashMap<u32, Vec<&Proc>> = HashMap::new();
    for f in procs {
        if let Some(p) = por_pid.get(&f.pai).filter(|p| filho_de(f, p)) {
            m.entry(p.pid).or_default().push(f);
        }
    }
    m
}

fn filtra(p: &Proc, busca: &str) -> bool {
    busca.is_empty() || p.exe.to_lowercase().contains(busca) || p.titulo.to_lowercase().contains(busca) || p.caminho.to_lowercase().contains(busca) || p.pid.to_string() == busca
}

fn area_de_transferencia(texto: String) -> Efeito {
    Efeito::Executar { codigo: OUTRA, acao: Box::new(move || (!crate::set_clipboard(&texto)).then(|| "Não deu para copiar".into())) }
}

impl Processos {
    pub fn inicial() -> Processos {
        // no Linux tudo descende do 1: a árvore já começa com ele aberto
        Processos { ramos: (!cfg!(windows)).then_some(1).into_iter().collect(), ..Default::default() }
    }

    fn ordenar(&self, a: (&str, u32, Nums), b: (&str, u32, Nums)) -> std::cmp::Ordering {
        // números: o maior primeiro; nome e PID: crescente
        let o = match self.col {
            Col::Nome => a.0.cmp(b.0),
            Col::Pid => a.1.cmp(&b.1),
            Col::Cpu => b.2.cpu.total_cmp(&a.2.cpu),
            Col::Mem => b.2.mem.cmp(&a.2.mem),
            Col::Ler => b.2.ler.total_cmp(&a.2.ler),
            Col::Gravar => b.2.gravar.total_cmp(&a.2.gravar),
            Col::Gpu => b.2.gpu.total_cmp(&a.2.gpu),
        };
        let o = if self.inverte { o.reverse() } else { o };
        o.then_with(|| a.0.cmp(b.0)).then_with(|| a.1.cmp(&b.1))
    }

    fn visiveis<'a>(&self, procs: &'a [Proc]) -> Vec<&'a Proc> {
        procs.iter().filter(|p| !self.ocultar || !do_sistema(p)).collect()
    }

    fn ordenados<'a>(&self, mut v: Vec<&'a Proc>) -> Vec<&'a Proc> {
        v.sort_by(|a, b| self.ordenar((&a.titulo.to_lowercase(), a.pid, Nums::de(a)), (&b.titulo.to_lowercase(), b.pid, Nums::de(b))));
        v
    }

    fn linhas(&self, procs: &[Proc]) -> Vec<Linha> {
        let busca = self.busca.to_lowercase();
        let vistos = self.visiveis(procs);
        match self.visao {
            Visao::Apps => self.linhas_apps(&vistos, &busca),
            Visao::Lista => self.ordenados(vistos.into_iter().filter(|p| filtra(p, &busca)).collect()).into_iter().map(|p| Linha::Filho { pid: p.pid, filhos: 0, item: Item::de(p) }).collect(),
            Visao::Arvore => self.linhas_arvore(&vistos, &busca),
        }
    }

    /// Agrupa por programa e separa quem tem janela.
    fn linhas_apps(&self, procs: &[&Proc], busca: &str) -> Vec<Linha> {
        let mut grupos: Vec<(String, Vec<&Proc>)> = Vec::new();
        let mut onde = HashMap::new();
        for p in procs {
            let exe = p.grupo();
            let i = *onde.entry(exe.clone()).or_insert_with(|| {
                grupos.push((exe, Vec::new()));
                grupos.len() - 1
            });
            grupos[i].1.push(p);
        }
        grupos.retain(|g| g.1.iter().any(|p| filtra(p, busca)));
        // o processo que dá o nome: o da janela, se houver
        let principal = |v: &[&Proc]| -> Proc { (*v.iter().find(|p| p.janela).unwrap_or(&v[0])).clone() };
        let mut prontos: Vec<(String, Vec<&Proc>, Proc, Nums)> = grupos.into_iter().map(|(exe, v)| (exe, principal(&v), Nums::soma(v.iter().copied()), v)).map(|(exe, p, n, v)| (exe, v, p, n)).collect();
        prontos.sort_by(|a, b| self.ordenar((&a.2.titulo.to_lowercase(), a.2.pid, a.3), (&b.2.titulo.to_lowercase(), b.2.pid, b.3)));
        let mut out = Vec::new();
        for (rotulo, app) in [("Aplicativos", true), ("Processos em segundo plano", false)] {
            let secao: Vec<_> = prontos.iter().filter(|g| g.1.iter().any(|p| p.janela) == app).collect();
            if secao.is_empty() {
                continue;
            }
            out.push(Linha::Secao(rotulo, secao.len()));
            for (exe, v, p, n) in secao {
                let aberto = v.len() > 1 && self.abertos.contains(exe);
                let item = Item { n: *n, aberto, suspenso: v.iter().all(|p| p.suspenso), eficiencia: v.iter().any(|p| p.eficiencia), ..Item::de(p) };
                out.push(Linha::Grupo { exe: exe.clone(), n: v.len(), item });
                if aberto {
                    let mut filhos = v.clone();
                    filhos.sort_by(|a, b| b.mem.cmp(&a.mem));
                    out.extend(filhos.into_iter().map(|p| Linha::Filho { pid: p.pid, filhos: 0, item: Item { nivel: 1, ..Item::de(p) } }));
                }
            }
        }
        out
    }

    /// Pais e filhos; na busca, os ancestrais de quem casa aparecem abertos.
    fn linhas_arvore(&self, procs: &[&Proc], busca: &str) -> Vec<Linha> {
        let filhos = filhos_por_pai(procs);
        let tem_pai: HashSet<u32> = filhos.values().flatten().map(|p| p.pid).collect();
        let mut casam: HashSet<u32> = HashSet::new();
        if !busca.is_empty() {
            let por_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, *p)).collect();
            for p in procs.iter().filter(|p| filtra(p, busca)) {
                let mut atual = *p;
                while casam.insert(atual.pid) {
                    match por_pid.get(&atual.pai).filter(|pai| filho_de(atual, pai)) {
                        Some(pai) => atual = pai,
                        None => break,
                    }
                }
            }
        }
        let mut out = Vec::new();
        let mut feitos = HashSet::new();
        let raizes = self.ordenados(procs.iter().copied().filter(|p| !tem_pai.contains(&p.pid)).collect());
        let mut pilha: Vec<(&Proc, u16)> = raizes.into_iter().rev().map(|p| (p, 0)).collect();
        while let Some((p, nivel)) = pilha.pop() {
            if (!busca.is_empty() && !casam.contains(&p.pid)) || !feitos.insert(p.pid) {
                continue;
            }
            let meus = filhos.get(&p.pid).map_or(&[][..], Vec::as_slice);
            let aberto = !meus.is_empty() && (!busca.is_empty() || self.ramos.contains(&p.pid));
            out.push(Linha::Filho { pid: p.pid, filhos: meus.len(), item: Item { nivel, aberto, ..Item::de(p) } });
            if aberto {
                pilha.extend(self.ordenados(meus.to_vec()).into_iter().rev().map(|f| (f, nivel + 1)));
            }
        }
        out
    }

    fn selecao(&self) -> Vec<Sel> {
        if self.marcados.is_empty() {
            self.sel.clone().into_iter().collect()
        } else {
            self.marcados.clone()
        }
    }

    /// Os processos da seleção, sem repetir.
    fn escolhidos<'a>(&self, procs: &'a [Proc]) -> Vec<&'a Proc> {
        let sel = self.selecao();
        procs
            .iter()
            .filter(|p| {
                sel.iter().any(|s| match s {
                    Sel::Grupo(e) => p.grupo() == *e,
                    Sel::Proc(id) => p.pid == *id,
                })
            })
            .collect()
    }

    /// Os processos que "Finalizar tarefa" fecharia.
    fn alvos(&self, procs: &[Proc]) -> Vec<Alvo> {
        self.escolhidos(procs).into_iter().map(Proc::alvo).collect()
    }

    /// Os escolhidos e todos os descendentes.
    fn arvore(&self, procs: &[Proc]) -> Vec<Alvo> {
        let filhos = filhos_por_pai(&procs.iter().collect::<Vec<_>>());
        let mut fila = self.escolhidos(procs);
        let mut vistos: HashSet<u32> = fila.iter().map(|p| p.pid).collect();
        let mut i = 0;
        while i < fila.len() {
            for f in filhos.get(&fila[i].pid).into_iter().flatten() {
                if vistos.insert(f.pid) {
                    fila.push(f);
                }
            }
            i += 1;
        }
        fila.into_iter().map(Proc::alvo).collect()
    }

    /// Guarda o pedido e pergunta, se `texto` disser o quê; senão, executa já.
    fn pedir(&mut self, o_que: Pendente, alvos: Vec<Alvo>, titulo: &str, texto: Option<String>) -> Efeito {
        self.aviso = None;
        self.pendente = Some((o_que, alvos));
        match texto {
            Some(texto) => Efeito::Confirmar { titulo: titulo.into(), texto, codigo: FINALIZAR as u32 },
            None => self.executar(),
        }
    }

    fn executar(&mut self) -> Efeito {
        match self.pendente.take() {
            None => Efeito::Nada,
            Some((Pendente::Encerrar, mut alvos)) => {
                // a Ilhota por último, senão os outros ficam sem fechar
                alvos.sort_by_key(ilhota);
                Efeito::Executar { codigo: FINALIZAR as u32, acao: Box::new(move || encerrar(&alvos)) }
            }
            Some((Pendente::Agir(a), alvos)) => Efeito::Executar { codigo: OUTRA, acao: Box::new(move || agir(&alvos, a)) },
        }
    }

    /// "Finalizar tarefa" e "Finalizar árvore": pergunta se for do sistema, a
    /// própria Ilhota, vários itens ou a árvore.
    fn finalizar(&mut self, d: &Dados, arvore: bool) -> Efeito {
        let alvos = if arvore { self.arvore(&d.procs) } else { self.alvos(&d.procs) };
        if alvos.is_empty() {
            return Efeito::Nada;
        }
        let sistema = alvos.iter().find(|(pid, exe, _)| critico(*pid, exe));
        let ilhota = alvos.iter().any(ilhota);
        let texto = if let Some((_, exe, _)) = sistema {
            Some(format!("\"{exe}\" é {RISCO} e você perde o que não salvou.\n\nFinalizar mesmo assim?"))
        } else if ilhota {
            Some("Isto fecha a própria Ilhota (ilha, dock e este gerenciador).\n\nFinalizar mesmo assim?".to_string())
        } else if arvore {
            Some(format!("Finalizar \"{}\" e os filhos ({} processos)? O que não foi salvo se perde.", alvos[0].1, alvos.len()))
        } else if self.marcados.len() > 1 {
            Some(format!("Finalizar {} processos selecionados? O que não foi salvo se perde.", alvos.len()))
        } else {
            None
        };
        self.pedir(Pendente::Encerrar, alvos, if arvore { "Finalizar árvore" } else { "Finalizar tarefa" }, texto)
    }

    /// Suspender, retomar, prioridade e eficiência.
    fn acao(&mut self, a: Acao, d: &Dados) -> Efeito {
        let alvos = self.alvos(&d.procs);
        if alvos.is_empty() {
            return Efeito::Nada;
        }
        let sistema = alvos.iter().any(|(pid, exe, _)| critico(*pid, exe));
        let ilhota = alvos.iter().any(ilhota);
        // suspender a si mesma não teria volta; suspender o sistema trava tudo
        if a == Acao::Suspender && (sistema || ilhota) {
            self.aviso = Some(por_sistema("Suspender processos do Windows ou a própria Ilhota travaria a tela", "Suspender processos do sistema ou a própria Ilhota travaria a tela").into());
            return Efeito::Nada;
        }
        let nome = if alvos.len() == 1 { format!("\"{}\"", alvos[0].1) } else { format!("{} processos", alvos.len()) };
        let texto = if a == Acao::Suspender {
            Some(format!("Suspender {nome}? O programa para de responder até ser retomado."))
        } else if a == Acao::Prioridade(TEMPO_REAL) {
            Some(format!("Prioridade em tempo real para {nome} pode travar o mouse, o teclado e o disco. Continuar?"))
        } else if sistema && a != Acao::Retomar {
            Some(format!("{nome}: {} e a mudança pode deixar o sistema instável. Continuar?", por_sistema("é um processo do Windows", "faz parte do sistema")))
        } else {
            None
        };
        #[cfg(not(windows))]
        let texto = if a != Acao::Forcar {
            texto
        } else if sistema {
            Some(format!("{nome}: é {RISCO} e você perde o que não salvou.\n\nForçar mesmo assim?"))
        } else {
            Some(format!("Forçar o encerramento de {nome}? Fecha na hora, sem chance de salvar."))
        };
        #[cfg(windows)]
        let titulo = "Confirmar";
        #[cfg(not(windows))]
        let titulo = match a {
            Acao::Forcar => "Forçar encerramento",
            Acao::Suspender => "Suspender",
            _ => "Mudar prioridade",
        };
        self.pedir(Pendente::Agir(a), alvos, titulo, texto)
    }

    fn marcada(&self, s: &Sel) -> bool {
        self.marcados.contains(s) || (self.marcados.is_empty() && self.sel.as_ref() == Some(s))
    }

    /// Clique na linha `i`, com Ctrl (junta ou tira) ou Shift (intervalo).
    fn selecionar(&mut self, i: usize, ctrl: bool, shift: bool) {
        self.aviso = None;
        let Some(nova) = self.pintadas.get(i).and_then(sel_de) else { return };
        let ancora = self.sel.as_ref().and_then(|s| self.pintadas.iter().position(|l| sel_de(l).as_ref() == Some(s)));
        if let (true, Some(a)) = (shift, ancora) {
            let faixa: Vec<Sel> = self.pintadas[a.min(i)..=a.max(i)].iter().filter_map(sel_de).collect();
            let mut todas = if ctrl { self.selecao() } else { Vec::new() };
            for s in faixa {
                if !todas.contains(&s) {
                    todas.push(s);
                }
            }
            self.marcados = todas;
        } else if ctrl {
            let mut todas = self.selecao();
            match todas.iter().position(|s| *s == nova) {
                Some(k) => {
                    todas.remove(k);
                    self.sel = todas.last().cloned();
                }
                None => {
                    todas.push(nova.clone());
                    self.sel = Some(nova);
                }
            }
            self.marcados = todas;
        } else {
            self.sel = Some(nova);
            self.marcados.clear();
        }
    }

    fn limpar(&mut self) {
        self.sel = None;
        self.marcados.clear();
    }

    /// Abre ou recolhe a linha (programa ou pai).
    fn alternar(&mut self, i: usize, forcar: Option<bool>) {
        fn por<T: std::hash::Hash + Eq>(set: &mut HashSet<T>, k: T, forcar: Option<bool>) {
            if forcar.unwrap_or(!set.contains(&k)) {
                set.insert(k);
            } else {
                set.remove(&k);
            }
        }
        match self.pintadas.get(i) {
            Some(Linha::Grupo { exe, n, .. }) if *n > 1 => por(&mut self.abertos, exe.clone(), forcar),
            Some(Linha::Filho { pid, filhos, .. }) if *filhos > 0 => por(&mut self.ramos, *pid, forcar),
            _ => {}
        }
    }

    fn linha_do_principal(&self) -> Option<usize> {
        self.sel.as_ref().and_then(|s| self.pintadas.iter().position(|l| sel_de(l).as_ref() == Some(s)))
    }

    /// Setas: anda pelas linhas que aparecem.
    fn mover(&mut self, delta: i32, procs: &[Proc]) {
        let l = self.linhas(procs);
        let ordem: Vec<usize> = (0..l.len()).filter(|&i| sel_de(&l[i]).is_some()).collect();
        if ordem.is_empty() {
            return;
        }
        let pos = ordem.iter().position(|&i| self.sel.is_some() && sel_de(&l[i]) == self.sel);
        let novo = match pos {
            Some(p) => (p as i32 + delta).clamp(0, ordem.len() as i32 - 1) as usize,
            None => 0,
        };
        self.sel = sel_de(&l[ordem[novo]]);
        self.marcados.clear();
        self.rol.mostrar(ordem[novo]);
    }

    /// O processo que o painel descreve.
    fn principal<'a>(&self, procs: &'a [Proc]) -> Option<&'a Proc> {
        match self.sel.as_ref()? {
            Sel::Proc(id) => procs.iter().find(|p| p.pid == *id),
            Sel::Grupo(e) => {
                let mut v = procs.iter().filter(|p| p.grupo() == *e);
                let primeiro = v.next()?;
                Some(if primeiro.janela { primeiro } else { v.find(|p| p.janela).unwrap_or(primeiro) })
            }
        }
    }

    /// Lê a ficha do processo do painel. Nunca no desenho (nem nas imagens).
    fn atualizar_ficha(&mut self, d: &Dados) {
        let Some(p) = self.principal(&d.procs) else {
            self.ficha = None;
            return;
        };
        // o que não muda (usuário, linha de comando, empresa) é lido uma vez só
        let nova = match self.ficha.take().filter(|f| f.0 == p.pid && f.1.criado == p.criado) {
            Some((_, mut f)) => {
                atualizar(&mut f, p.pid);
                f
            }
            None => {
                self.rol_painel.pos = 0.0;
                Detalhes { empresa: empresa(p), ..detalhes(p.pid, p.criado) }
            }
        };
        self.ficha = Some((p.pid, nova));
    }

    /// Os cinco cartões do topo; clicar abre o gráfico grande.
    fn faixa(&self, ui: &mut Ui, area: Rect, d: &Dados) {
        ui.cartao(area);
        let t = &d.tot;
        let cw = area.w / 5.0;
        let pico = d.pico_rede();
        let gpu = t.gpu.map(|u| format!("{:.0}%", u * 100.0)).unwrap_or_else(|| "—".into());
        let gib = |b: u64| format!("{:.1}", b as f64 / 1_073_741_824.0).replace('.', ",");
        let ghz = if t.cpu_ghz > 0.0 { format!("{:.2} GHz", t.cpu_ghz).replace('.', ",") } else { format!("{} processos", inteiro(t.processos as u64)) };
        // (nome, cor, número, legenda, teto do gráfico, rótulo do teto)
        let cartoes: [(&str, Color, String, String, f32, String); 5] = [
            ("CPU", cor::CPU, format!("{:.0}%", t.cpu * 100.0), ghz, 1.0, "100%".into()),
            ("Memória", cor::MEM, format!("{} / {} GB", gib(t.mem_usada), gib(t.mem_total)), format!("{:.0}%", d.mem_frac() * 100.0), 1.0, format!("{} GB", gib(t.mem_total))),
            ("Disco", cor::DISCO, taxa(t.disco_ler + t.disco_gravar), format!("Ativo {:.0}%", t.disco_ativo * 100.0), 1.0, "100%".into()),
            ("Rede", cor::REDE, taxa(t.net_baixar + t.net_enviar), format!("R: {} E: {}", taxa(t.net_baixar), taxa(t.net_enviar)), pico, taxa(pico as f64)),
            ("GPU", cor::GPU, gpu, t.gpu_temp.map(|c| format!("{c} °C")).unwrap_or_default(), 1.0, "100%".into()),
        ];
        for (i, (nome, c, num, legenda, teto, rotulo_teto)) in cartoes.into_iter().enumerate() {
            let x = (area.x + i as f32 * cw).round();
            let rc = Rect::new(x, area.y, cw, area.h);
            let id = Id::Item(i as u16);
            let um = ui.px(1.0);
            if ui.sobre(id) {
                ui.r.round_rect(rc.inflate(-um), ui.r.scale * 7.0, cor::HOVER);
            }
            // à direita do número, para o texto continuar legível
            let gx = x + (cw * 0.48).round();
            let g = Rect::new(gx, area.y + ui.px(30.0), x + cw - um - gx, area.h - ui.px(31.0));
            ui.grafico(g, &Grafico { dados: &d.hist[i], tracejado: None, max: teto, cor: c, grade: false });
            if i > 0 {
                ui.r.round_rect(Rect::new(x, area.y, um, area.h), 0.0, cor::BORDA);
            }
            let (tx, tw) = (x + ui.px(16.0), cw - ui.px(24.0));
            ui.texto(&rotulo_teto, Rect::new(tx, area.y + ui.px(3.0), tw, ui.px(16.0)), 11.0, cor::TEXTO2, Align::Right);
            ui.traco_h(x + ui.px(92.0), area.y + ui.px(20.0), cw - ui.px(92.0));
            let cy = area.y + ui.px(20.0);
            ui.r.circle(tx + ui.px(3.0), cy, 3.0 * ui.r.scale, c);
            ui.texto(nome, Rect::new(tx + ui.px(11.0), cy - ui.px(10.0), tw, ui.px(20.0)), 12.5, cor::TEXTO2, Align::Left);
            ui.figura(tx, area.y + ui.px(34.0), tw, ui.px(42.0), &num, 32.0);
            ui.texto(&legenda, Rect::new(tx, area.y + ui.px(74.0), tw, ui.px(18.0)), 12.0, cor::TEXTO2, Align::Left);
            ui.hit(rc, id);
        }
    }

    fn lista(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        let linhas = self.linhas(&d.procs);
        let t = &d.tot;
        let ocultos = d.procs.len() - self.visiveis(&d.procs).len();
        let mut titulo = format!("{} processos", inteiro(d.procs.len() as u64));
        if ocultos > 0 {
            titulo += &format!(" ({ocultos} ocultos)");
        }
        let col = |titulo, total, largura, alinhar| Coluna { titulo, total, largura, alinhar };
        let pc = |f: f32| format!("{:.0}%", f * 100.0);
        let colunas = [
            // o "total" desta coluna é a contagem
            col("Nome", Some(titulo), 0.0, Align::Left),
            col("PID", None, 76.0, Align::Right),
            col("CPU", Some(pc(t.cpu)), 72.0, Align::Right),
            col("Memória", Some(pc(d.mem_frac())), 96.0, Align::Right),
            col("Leitura de disco", Some(taxa(t.disco_ler)), 118.0, Align::Right),
            col("Gravação de disco", Some(taxa(t.disco_gravar)), 130.0, Align::Right),
            col("GPU", Some(t.gpu.map(pc).unwrap_or_else(|| "—".into())), 70.0, Align::Right),
        ];
        let c = COLUNAS.iter().position(|c| *c == self.col).unwrap_or(0);
        // Nome e PID começam crescentes; os números, do maior para o menor
        let crescente = matches!(self.col, Col::Nome | Col::Pid) != self.inverte;
        let rodape = if self.aviso.is_some() { ui.px(30.0) } else { 0.0 };
        let dentro = Rect::new(area.x, area.y, area.w, area.h - rodape);
        let marcadas: Vec<bool> = linhas.iter().map(|l| sel_de(l).is_some_and(|s| self.marcada(&s))).collect();
        ui.tabela(
            dentro,
            &colunas,
            (c, crescente),
            linhas.len(),
            &mut self.rol,
            &|i| match &linhas[i] {
                Linha::Secao(..) => Estado::Secao,
                _ if marcadas[i] => Estado::Marcada,
                _ => Estado::Normal,
            },
            &mut |ui, i, linha, cel| desenhar_linha(ui, i, linha, cel, &linhas[i]),
        );
        if let Some(a) = &self.aviso {
            let y = area.y + area.h - rodape;
            ui.traco_h(area.x, y, area.w);
            ui.texto(a, Rect::new(area.x + ui.px(14.0), y, area.w - ui.px(28.0), rodape), 12.5, cor::PERIGO, Align::Left);
        }
        self.pintadas = linhas;
    }

    /// Painel da direita: o processo escolhido ou, sem seleção, o computador.
    fn painel(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        self.area_painel = area;
        let um = ui.px(1.0);
        ui.r.round_rect(Rect::new(area.x, area.y, um, area.h), 0.0, cor::BORDA);
        let escolhidos = self.escolhidos(&d.procs);
        let rodape = if escolhidos.is_empty() { 0.0 } else { ui.px(70.0) };
        let corpo = Rect::new(area.x + um, area.y + um, area.w - um, area.h - rodape - um);
        ui.r.push_clip(corpo);
        let ja = ui.hits.len();
        let (x, w) = (area.x + ui.px(16.0), area.w - ui.px(32.0));
        let y0 = area.y + ui.px(14.0) - self.rol_painel.pos;
        let fim = if escolhidos.is_empty() { self.ficha_do_pc(ui, x, y0, w, d) } else { self.ficha_do_processo(ui, x, y0, w, d, &escolhidos) };
        // o que rolou para fora não recebe clique
        for h in &mut ui.hits[ja..] {
            let (a, b) = (h.0.y.max(corpo.y), (h.0.y + h.0.h).min(corpo.y + corpo.h));
            (h.0.y, h.0.h) = (a, (b - a).max(0.0));
        }
        ui.r.pop_clip();
        self.rol_painel.medir(fim + self.rol_painel.pos - area.y + ui.px(8.0), corpo, ui.px(23.0));
        ui.barra_rolagem(&self.rol_painel, 1);
        if rodape > 0.0 {
            let y = area.y + area.h - rodape;
            ui.traco_h(area.x, y, area.w);
            let meio = (w - ui.px(10.0)) / 2.0;
            ui.botao(Rect::new(x, y + ui.px(16.0), meio, ui.px(32.0)), "Finalizar tarefa", Id::Botao(FINALIZAR), true);
            ui.botao(Rect::new(x + meio + ui.px(10.0), y + ui.px(16.0), meio, ui.px(32.0)), "Finalizar árvore", Id::Botao(FINALIZAR_ARVORE), false);
        }
    }

    /// Devolve o y depois do conteúdo.
    fn ficha_do_processo(&self, ui: &mut Ui, x: f32, y: f32, w: f32, d: &Dados, escolhidos: &[&Proc]) -> f32 {
        let principal = self.principal(&d.procs).unwrap_or(escolhidos[0]);
        let varios = self.marcados.len() > 1;
        let ficha = self.ficha.as_ref().filter(|f| f.0 == principal.pid).map(|f| f.1.clone()).unwrap_or_default();
        let lado = ui.px(40.0);
        icone(ui, Rect::new(x, y + ui.px(2.0), lado, lado), principal.chave_icone(), &principal.titulo);
        let tx = x + lado + ui.px(14.0);
        let tw = (x + w - tx - ui.px(58.0)).max(0.0);
        let titulo = if varios { format!("{} selecionados", self.marcados.len()) } else { principal.titulo.clone() };
        ui.forte(&titulo, Rect::new(tx, y, tw, ui.px(26.0)), 17.0, cor::TEXTO, Align::Left);
        let largura = x + w - tx;
        let sub = if varios { format!("{} processos", escolhidos.len()) } else { principal.exe.clone() };
        ui.texto(&sub, Rect::new(tx, y + ui.px(24.0), largura, ui.px(18.0)), 12.5, cor::TEXTO2, Align::Left);
        if !varios {
            ui.texto(&ficha.empresa, Rect::new(tx, y + ui.px(42.0), largura, ui.px(18.0)), 12.5, cor::TEXTO2, Align::Left);
        }
        let b = ui.px(26.0);
        ui.botao_icone(Rect::new(x + w - 2.0 * b - ui.px(4.0), y, b, b), '\u{E8C8}', "", Id::Botao(COPIAR_TUDO), false, true);
        ui.botao_icone(Rect::new(x + w - b, y, b, b), '\u{E711}', "", Id::Botao(PAINEL), false, true);

        // mini cartões
        let soma = Nums::soma(escolhidos.iter().copied());
        let cy = y + ui.px(68.0);
        let meio = (w - ui.px(8.0)) / 2.0;
        let cartoes = [("CPU", pct(soma.cpu), &self.hist.0, 1.0, cor::CPU), ("Memória", bytes(soma.mem as f64), &self.hist.1, self.hist.1.iter().copied().fold(1.0f32, f32::max) * 1.25, cor::MEM)];
        for (k, (nome, valor, h, max, c)) in cartoes.into_iter().enumerate() {
            let rc = Rect::new(x + k as f32 * (meio + ui.px(8.0)), cy, meio, ui.px(72.0));
            ui.moldura(rc, 6.0, cor::CARTAO, cor::BORDA);
            let um = ui.px(1.0);
            ui.grafico(Rect::new(rc.x + um, rc.y + ui.px(30.0), rc.w - 2.0 * um, rc.h - ui.px(30.0) - um), &Grafico { dados: h, tracejado: None, max, cor: c, grade: false });
            ui.texto(nome, Rect::new(rc.x + ui.px(10.0), rc.y + ui.px(8.0), rc.w, ui.px(16.0)), 12.0, cor::TEXTO2, Align::Left);
            ui.figura(rc.x + ui.px(10.0), rc.y + ui.px(24.0), rc.w - ui.px(20.0), ui.px(28.0), &valor, 19.0);
        }

        let mut y = cy + ui.px(88.0);
        if varios {
            return y;
        }
        let pai = d.procs.iter().find(|p| filho_de(principal, p));
        let filhos = d.procs.iter().filter(|p| filho_de(p, principal)).count();
        let traco = |s: Option<&str>| s.filter(|s| !s.is_empty()).unwrap_or("—").to_string();
        let prio = ficha.prioridade.and_then(|c| PRIORIDADES.iter().find(|p| p.0 == c)).map(|p| p.1);
        let es = ficha.prio_es.map(|v| ["Muito baixa", "Baixa", "Normal", "Alta", "Crítica"][(v as usize).min(4)]);
        #[cfg(windows)]
        let mem = ficha.prio_memoria.map(|v| ["Muito baixa", "Muito baixa", "Baixa", "Média", "Abaixo do normal", "Normal"][(v as usize).min(5)]);
        // divide o que é compartilhado entre os processos que usam
        #[cfg(not(windows))]
        let pss = match ficha.pss.load(std::sync::atomic::Ordering::Relaxed) {
            0 | u64::MAX => "—".to_string(),
            v => bytes(v as f64),
        };
        let linhas: Vec<(&str, String)> = vec![
            ("PID", principal.pid.to_string()),
            ("Processo pai", pai.map_or_else(|| "—".into(), |p| format!("{} ({})", p.exe, p.pid))),
            ("Processos filhos", filhos.to_string()),
            ("Início", traco(Some(&ficha.inicio))),
            ("Tempo em execução", if ficha.inicio.is_empty() { "—".into() } else { duracao(ficha.rodando_s) }),
            ("Tempo de CPU", duracao(principal.tempo_cpu / 10_000_000)),
            ("Threads", inteiro(principal.threads as u64)),
            ("Nome de usuário", traco(Some(&ficha.usuario))),
            #[cfg(windows)]
            ("Integridade", traco(ficha.integridade)),
            ("Arquitetura", traco(ficha.arquitetura)),
            ("Prioridade", traco(prio)),
            ("Prioridade de E/S", traco(es)),
            #[cfg(windows)]
            ("Prioridade de memória", traco(mem)),
            #[cfg(windows)]
            ("Modo de eficiência", if ficha.eficiencia { "Ligado" } else { "Desligado" }.into()),
            #[cfg(not(windows))]
            ("Memória proporcional", pss),
            #[cfg(not(windows))]
            ("Unidade", traco(Some(&ficha.unidade))),
            ("Caminho", traco(Some(&principal.caminho))),
            ("Linha de comando", traco(Some(&ficha.linha))),
        ];
        ui.forte("Processo", Rect::new(x, y, w, ui.px(20.0)), 12.5, cor::TEXTO2, Align::Left);
        y += ui.px(24.0);
        let vx = x + ui.px(148.0);
        for (nome, valor) in linhas {
            let alto = ui.px(23.0);
            ui.texto(nome, Rect::new(x, y, vx - x, alto), 12.5, cor::TEXTO2, Align::Left);
            let rv = Rect::new(vx, y, x + w - vx, alto);
            let link = nome == "Processo pai" && pai.is_some();
            ui.texto(&valor, rv, 12.5, if link { cor::DESTAQUE } else { cor::TEXTO }, Align::Left);
            if link {
                ui.hit(rv, Id::Botao(IR_AO_PAI));
            }
            y += alto;
        }
        y
    }

    fn ficha_do_pc(&self, ui: &mut Ui, x: f32, mut y: f32, w: f32, d: &Dados) -> f32 {
        let t = &d.tot;
        let f = &t.ficha;
        ui.forte("Este computador", Rect::new(x, y, w - ui.px(30.0), ui.px(26.0)), 17.0, cor::TEXTO, Align::Left);
        let b = ui.px(26.0);
        ui.botao_icone(Rect::new(x + w - b, y, b, b), '\u{E711}', "", Id::Botao(PAINEL), false, true);
        ui.texto(&f.computador, Rect::new(x, y + ui.px(26.0), w, ui.px(18.0)), 12.5, cor::TEXTO2, Align::Left);
        y += ui.px(56.0);
        let mut memoria = bytes(t.mem_total as f64);
        if let Some(m) = f.mem_mhz {
            memoria += &format!(" · {m} MHz");
        }
        let mut secoes: Vec<(&str, Vec<String>)> = vec![
            ("Sistema", vec![f.sistema.clone(), format!("Ligado há {}", duracao(t.ligado_ha))]),
            ("Processador", vec![t.cpu_nome.clone(), format!("{} núcleos, {} processadores lógicos", f.nucleos, t.nucleos)]),
            ("Memória", vec![memoria]),
        ];
        secoes.push(("Placa de vídeo", t.gpus.iter().map(|g| g.nome.clone()).collect()));
        secoes.push(("Discos", t.discos.iter().map(|d| format!("{} · {}", d.modelo, bytes(d.capacidade as f64))).collect()));
        for (nome, linhas) in secoes.into_iter().filter(|s| !s.1.is_empty()) {
            ui.forte(nome, Rect::new(x, y, w, ui.px(20.0)), 12.5, cor::TEXTO2, Align::Left);
            y += ui.px(22.0);
            for l in linhas {
                ui.texto(&l, Rect::new(x, y, w, ui.px(21.0)), 12.5, cor::TEXTO, Align::Left);
                y += ui.px(21.0);
            }
            y += ui.px(12.0);
        }
        y
    }

    fn copia(&self, item: u32, d: &Dados) -> Efeito {
        let mut v: Vec<String> = Vec::new();
        for p in self.escolhidos(&d.procs) {
            let s = match item {
                COPIAR_NOME => p.titulo.clone(),
                COPIAR_PID => p.pid.to_string(),
                COPIAR_CAMINHO => p.caminho.clone(),
                _ => detalhes(p.pid, p.criado).linha,
            };
            if !s.is_empty() {
                v.push(s);
            }
        }
        if v.is_empty() {
            Efeito::Nada
        } else {
            area_de_transferencia(v.join(NL))
        }
    }

    fn trocar_visao(&mut self, v: Visao) {
        if self.visao != v {
            self.visao = v;
            self.limpar();
            self.rol.pos = 0.0;
        }
    }
}

/// Ícone do programa ou, sem ele, a inicial.
fn icone(ui: &mut Ui, ir: Rect, chave: &str, titulo: &str) {
    if ui.icone_de(chave, ir) {
        return;
    }
    let raio = ui.px(3.0);
    ui.r.round_rect(ir, raio, cor::MARCADO);
    let inicial: String = titulo.chars().take(1).flat_map(char::to_uppercase).collect();
    ui.forte(&inicial, ir, if ir.h > ui.px(20.0) { 18.0 } else { 10.0 }, cor::TEXTO2, Align::Center);
}

/// "0%", "7,5%", "41%".
fn pct_curto(v: f32) -> String {
    if v < 0.0005 {
        "0%".into()
    } else if v >= 0.0995 {
        format!("{:.0}%", v * 100.0)
    } else {
        pct(v)
    }
}

fn desenhar_linha(ui: &mut Ui, i: usize, linha: Rect, cel: &[Rect], l: &Linha) {
    let (item, n, abre) = match l {
        Linha::Secao(t, n) => {
            let rc = Rect::new(cel[0].x, linha.y, linha.w, linha.h);
            ui.forte(&format!("{t}  ·  {n}"), rc, 12.0, cor::DESTAQUE, Align::Left);
            return;
        }
        Linha::Grupo { n, item, .. } => (item, *n, *n > 1),
        Linha::Filho { filhos, item, .. } => (item, 1, *filhos > 0),
    };
    let recuo = ui.px(22.0) * item.nivel as f32;
    if abre {
        let seta = Rect::new(cel[0].x - ui.px(6.0) + recuo, linha.y, ui.px(22.0), linha.h);
        ui.icone(if item.aberto { '\u{E70D}' } else { '\u{E76C}' }, seta, 8.0, cor::TEXTO2);
        ui.hit(seta, Id::Abrir(i));
    }
    let ix = cel[0].x + ui.px(20.0) + recuo;
    let lado = ui.px(16.0);
    icone(ui, Rect::new(ix, linha.y + ((linha.h - lado) / 2.0).round(), lado, lado), &item.icone, &item.titulo);
    let mut tx = ix + ui.px(24.0);
    let fim = cel[0].x + cel[0].w;
    let cy = linha.y + linha.h / 2.0;
    ui.texto(&item.titulo, Rect::new(tx, linha.y, (fim - tx).max(0.0), linha.h), 13.0, cor::TEXTO, Align::Left);
    tx += ui.largura(&item.titulo, 13.0) + ui.px(10.0);
    if n > 1 && fim - tx > ui.px(30.0) {
        tx += ui.pilula(tx, cy, &n.to_string(), cor::TEXTO2) + ui.px(8.0);
    }
    // o nome do arquivo, apagado, se couber
    if fim - tx > ui.px(40.0) {
        ui.texto(&item.arquivo, Rect::new(tx, linha.y, fim - tx, linha.h), 12.5, cor::TEXTO3, Align::Left);
        tx += ui.largura(&item.arquivo, 12.5) + ui.px(8.0);
    }
    if item.eficiencia && fim - tx > ui.px(14.0) {
        ui.icone('\u{EC0A}', Rect::new(tx, linha.y, ui.px(14.0), linha.h), 12.0, cor::REDE);
        tx += ui.px(20.0);
    }
    if item.suspenso && fim - tx > ui.px(70.0) {
        ui.pilula(tx, cy, "Suspenso", cor::TEXTO2);
    }
    // o programa com vários processos não tem um PID só
    if n == 1 {
        ui.texto(&item.pid.to_string(), cel[1], 12.5, cor::TEXTO3, Align::Right);
    }
    let m = item.n;
    let disco = |v: f64| (if v < 1024.0 { "0".into() } else { taxa(v) }, v < 1024.0, calor(v, Calor::Taxa));
    let numeros = [
        (pct_curto(m.cpu), m.cpu < 0.0005, calor(m.cpu as f64 * 100.0, Calor::Percentual)),
        (bytes(m.mem as f64), m.mem == 0, calor(m.mem as f64, Calor::Memoria)),
        disco(m.ler),
        disco(m.gravar),
        (pct_curto(m.gpu), m.gpu < 0.0005, calor(m.gpu as f64 * 100.0, Calor::Percentual)),
    ];
    for ((txt, zero, alfa), c) in numeros.into_iter().zip(&cel[2..]) {
        ui.celula_calor(linha, *c, alfa);
        ui.texto(&txt, *c, 12.5, if zero { cor::TEXTO3 } else { cor::TEXTO }, Align::Right);
    }
}

impl Pagina for Processos {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados) {
        let h = ui.px(FAIXA_H);
        self.faixa(ui, Rect::new(area.x, area.y, area.w, h), d);
        let y = area.y + h + ui.px(12.0);
        let cartao = Rect::new(area.x, y, area.w, area.y + area.h - y);
        ui.cartao(cartao);
        let um = ui.px(1.0);
        let dentro = cartao.inflate(-um);
        let pw = if self.painel_fechado || area.w < ui.px(PAINEL_MIN - 30.0) { 0.0 } else { ui.px(PAINEL_W) };
        self.lista(ui, Rect::new(dentro.x, dentro.y, dentro.w - pw, dentro.h), d);
        self.area_painel = Rect::default();
        if pw > 0.0 {
            self.painel(ui, Rect::new(dentro.x + dentro.w - pw, dentro.y, pw, dentro.h), d);
        }
    }

    fn clicar(&mut self, id: Id, d: &Dados) -> Efeito {
        match id {
            Id::Linha(i) => self.selecionar(i, d.ctrl, d.shift),
            Id::Abrir(i) => self.alternar(i, None),
            Id::Coluna(i) => {
                let c = COLUNAS[i.min(COLUNAS.len() - 1)];
                self.inverte = self.col == c && !self.inverte;
                self.col = c;
            }
            Id::Item(i) => return Efeito::Abrir { aba: super::DESEMPENHO, item: i as u32 },
            Id::Botao(FINALIZAR) => return self.finalizar(d, false),
            Id::Botao(FINALIZAR_ARVORE) => return self.finalizar(d, true),
            Id::Botao(VER_APPS) => self.trocar_visao(Visao::Apps),
            Id::Botao(VER_ARVORE) => self.trocar_visao(Visao::Arvore),
            Id::Botao(VER_LISTA) => self.trocar_visao(Visao::Lista),
            Id::Botao(OCULTAR) => self.ocultar = !self.ocultar,
            Id::Botao(PAINEL) => self.painel_fechado = !self.painel_fechado,
            Id::Botao(IR_AO_PAI) => {
                let pai = self.principal(&d.procs).and_then(|f| d.procs.iter().find(|p| filho_de(f, p))).map(|p| p.pid);
                if let Some(pid) = pai {
                    self.selecionar_pid(pid, d);
                }
            }
            Id::Botao(COPIAR_TUDO) => {
                let v: Vec<String> = self.escolhidos(&d.procs).iter().map(|p| format!("{}\t{}\t{}\t{}", p.titulo, p.exe, p.pid, p.caminho)).collect();
                return area_de_transferencia(v.join(NL));
            }
            _ => return Efeito::Nada,
        }
        if matches!(id, Id::Linha(_) | Id::Botao(_)) {
            self.atualizar_ficha(d);
        }
        Efeito::Nada
    }

    fn duplo(&mut self, id: Id, d: &Dados) -> Efeito {
        match id {
            Id::Linha(i) => {
                self.alternar(i, None);
                Efeito::Nada
            }
            _ => self.clicar(id, d),
        }
    }

    fn menu(&mut self, id: Id, d: &Dados) -> Vec<ItemMenu> {
        let (Id::Linha(i) | Id::Abrir(i)) = id else { return Vec::new() };
        let Some(s) = self.pintadas.get(i).and_then(sel_de) else { return Vec::new() };
        // num item já marcado, o menu vale para todos os marcados
        if !self.marcada(&s) {
            self.selecionar(i, false, false);
        }
        self.atualizar_ficha(d);
        let escolhidos = self.escolhidos(&d.procs);
        let Some(p) = self.principal(&d.procs).or(escolhidos.first().copied()) else { return Vec::new() };
        let um = self.marcados.len() <= 1;
        let sep = || ItemMenu::novo(0, "");
        let fim = if um { "Finalizar tarefa".to_string() } else { format!("Finalizar {} processos", escolhidos.len()) };
        let mut itens = vec![ItemMenu::novo(FINALIZAR as u32, &fim)];
        if um {
            itens.push(ItemMenu::novo(FINALIZAR_ARVORE as u32, "Finalizar árvore"));
        }
        if cfg!(not(windows)) {
            itens.push(ItemMenu::novo(FORCAR, "Forçar encerramento..."));
        }
        if matches!(self.pintadas.get(i), Some(Linha::Grupo { n, .. }) if *n > 1) || matches!(self.pintadas.get(i), Some(Linha::Filho { filhos, .. }) if *filhos > 0) {
            itens.push(ItemMenu::novo(EXPANDIR, "Expandir ou recolher"));
        }
        itens.push(sep());
        itens.push(ItemMenu::novo(PRIORIDADE, "Prioridade..."));
        if escolhidos.iter().any(|p| !p.suspenso) {
            itens.push(ItemMenu::novo(SUSPENDER, "Suspender"));
        }
        if escolhidos.iter().any(|p| p.suspenso) {
            itens.push(ItemMenu::novo(RETOMAR, "Retomar"));
        }
        #[cfg(windows)]
        itens.push(ItemMenu { marcado: escolhidos.iter().all(|p| p.eficiencia), ..ItemMenu::novo(EFICIENCIA, "Modo de eficiência") });
        itens.push(sep());
        if um {
            #[cfg(windows)]
            itens.push(ItemMenu { ativo: p.janela, ..ItemMenu::novo(FRENTE, "Trazer janela à frente") });
            itens.push(ItemMenu { ativo: !p.caminho.is_empty(), ..ItemMenu::novo(LOCAL, "Abrir local do arquivo") });
        }
        itens.push(ItemMenu::novo(COPIAR_NOME, "Copiar nome"));
        itens.push(ItemMenu::novo(COPIAR_PID, "Copiar PID"));
        itens.push(ItemMenu::novo(COPIAR_CAMINHO, "Copiar caminho"));
        itens.push(ItemMenu::novo(COPIAR_LINHA, "Copiar linha de comando"));
        itens
    }

    fn escolher(&mut self, item: u32, d: &Dados) -> Efeito {
        match item {
            x if x == FINALIZAR as u32 => return self.finalizar(d, false),
            x if x == FINALIZAR_ARVORE as u32 => return self.finalizar(d, true),
            EXPANDIR => {
                if let Some(i) = self.linha_do_principal() {
                    self.alternar(i, None);
                }
            }
            PRIORIDADE => {
                let atual = self.ficha.as_ref().and_then(|f| f.1.prioridade);
                #[cfg(windows)]
                let pode = |_, _| true;
                #[cfg(not(windows))]
                let pode = crate::tarefas::coleta::pode_prioridade;
                return Efeito::Menu(PRIORIDADES.iter().enumerate().map(|(k, (c, n))| ItemMenu { marcado: atual == Some(*c), ativo: pode(atual, *c), ..ItemMenu::novo(PRIO + k as u32, n) }).collect());
            }
            SUSPENDER => return self.acao(Acao::Suspender, d),
            RETOMAR => return self.acao(Acao::Retomar, d),
            #[cfg(not(windows))]
            FORCAR => return self.acao(Acao::Forcar, d),
            #[cfg(windows)]
            EFICIENCIA => {
                let liga = !self.escolhidos(&d.procs).iter().all(|p| p.eficiencia);
                return self.acao(Acao::Eficiencia(liga), d);
            }
            #[cfg(windows)]
            FRENTE => {
                if let Some(pid) = self.principal(&d.procs).map(|p| p.pid) {
                    return Efeito::Executar { codigo: OUTRA, acao: Box::new(move || crate::tarefas::coleta::trazer_a_frente(pid)) };
                }
            }
            LOCAL => {
                if let Some(c) = self.principal(&d.procs).map(|p| p.caminho.clone()).filter(|c| !c.is_empty()) {
                    return Efeito::Executar { codigo: OUTRA, acao: Box::new(move || abrir_local(std::path::Path::new(&c), true)) };
                }
            }
            COPIAR_NOME | COPIAR_PID | COPIAR_CAMINHO | COPIAR_LINHA => return self.copia(item, d),
            x if (PRIO..PRIO + PRIORIDADES.len() as u32).contains(&x) => return self.acao(Acao::Prioridade(PRIORIDADES[(x - PRIO) as usize].0), d),
            _ => {}
        }
        Efeito::Nada
    }

    fn confirmado(&mut self, _codigo: u32, _d: &Dados) -> Efeito {
        self.executar()
    }

    fn concluido(&mut self, codigo: u32, erro: Option<String>) {
        self.aviso = erro;
        if codigo == FINALIZAR as u32 {
            self.limpar();
        }
    }

    fn tecla(&mut self, vk: u16, ctrl: bool, d: &Dados) -> Option<Efeito> {
        match vk {
            // com texto na busca, Delete é de quem está digitando
            v if v == VK_DELETE.0 && self.busca.is_empty() => return Some(self.finalizar(d, false)),
            v if v == VK_DOWN.0 || v == VK_UP.0 => self.mover(if v == VK_DOWN.0 { 1 } else { -1 }, &d.procs),
            v if v == VK_RIGHT.0 || v == VK_LEFT.0 => {
                if let Some(i) = self.linha_do_principal() {
                    self.alternar(i, Some(v == VK_RIGHT.0));
                }
            }
            v if v == VK_ESCAPE.0 => self.limpar(),
            v if ctrl && v == b'A' as u16 => {
                self.marcados = self.pintadas.iter().filter_map(sel_de).collect();
                self.sel = self.marcados.first().cloned();
            }
            _ => return None,
        }
        self.atualizar_ficha(d);
        Some(Efeito::Nada)
    }

    fn roda(&mut self, delta: f32, x: f32, y: f32) {
        if self.area_painel.contains(x, y) {
            self.rol_painel.rolar(delta);
        } else {
            self.rol.rolar(delta);
        }
    }

    fn arrastar(&mut self, id: Id, _x: f32, y: f32) {
        match id {
            Id::Barra(1) => self.rol_painel.arrastar(y),
            _ => self.rol.arrastar(y),
        }
    }

    fn dica_busca(&self) -> Option<&'static str> {
        Some("Pesquisar por nome, PID ou caminho")
    }

    fn busca(&mut self) -> Option<&mut String> {
        Some(&mut self.busca)
    }

    fn buscou(&mut self) {
        self.rol.pos = 0.0;
    }

    fn aplicar_ajustes(&mut self, a: &Ajustes) {
        let visao = [Visao::Apps, Visao::Arvore, Visao::Lista][a.visao.min(2) as usize];
        if visao != self.visao {
            self.trocar_visao(visao);
        }
        self.ocultar = a.ocultar_sistema;
        self.painel_fechado = !a.painel;
    }

    fn lembrar(&self, a: &mut Ajustes) {
        a.visao = self.visao as u8;
        a.ocultar_sistema = self.ocultar;
        a.painel = !self.painel_fechado;
    }

    fn botoes(&self, _d: &Dados) -> Vec<BotaoBarra> {
        let b = |id, icone, marcado| BotaoBarra { id, icone, texto: "", marcado, ativo: true };
        vec![
            b(VER_APPS, '\u{F0E2}', self.visao == Visao::Apps),
            b(VER_ARVORE, '\u{EA37}', self.visao == Visao::Arvore),
            b(VER_LISTA, '\u{E8FD}', self.visao == Visao::Lista),
            b(OCULTAR, '\u{ED1A}', self.ocultar),
            b(PAINEL, '\u{E90D}', !self.painel_fechado),
        ]
    }

    fn amostra(&mut self, d: &Dados) {
        let agora = self.selecao();
        if agora != self.hist_de {
            self.hist = Default::default();
            self.hist_de = agora;
        }
        let soma = Nums::soma(self.escolhidos(&d.procs));
        for (h, v) in [(&mut self.hist.0, soma.cpu), (&mut self.hist.1, soma.mem as f32)] {
            h.push_back(v);
            while h.len() > PONTOS {
                h.pop_front();
            }
        }
        self.atualizar_ficha(d);
    }

    fn selecionar_pid(&mut self, pid: u32, d: &Dados) {
        let Some(p) = d.procs.iter().find(|p| p.pid == pid) else { return };
        self.busca.clear();
        self.marcados.clear();
        // o alvo não pode estar escondido
        if do_sistema(p) {
            self.ocultar = false;
        }
        self.sel = Some(Sel::Proc(pid));
        match self.visao {
            Visao::Apps => {
                self.abertos.insert(p.grupo());
                // programa de um processo só não tem linha de filho
                if d.procs.iter().filter(|o| o.grupo() == p.grupo()).count() == 1 {
                    self.sel = Some(Sel::Grupo(p.grupo()));
                }
            }
            Visao::Arvore => {
                let mut atual = p;
                while let Some(pai) = d.procs.iter().find(|o| filho_de(atual, o)) {
                    if !self.ramos.insert(pai.pid) {
                        break;
                    }
                    atual = pai;
                }
            }
            Visao::Lista => {}
        }
        if let Some(i) = self.linhas(&d.procs).iter().position(|l| sel_de(l) == self.sel) {
            self.rol.mostrar(i);
        }
        self.atualizar_ficha(d);
    }

    fn dados_falsos(&mut self) {
        // a imagem principal é a da árvore, como a referência
        self.visao = Visao::Arvore;
        self.ramos.insert(2256);
        self.sel = Some(Sel::Proc(4120));
        self.hist.0 = (0..PONTOS).map(|i| 0.04 + 0.02 * (i as f32 * 0.4).sin()).collect();
        self.hist.1 = (0..PONTOS).map(|i| 1.29e9 + 2e7 * (i as f32 * 0.2).sin()).collect();
        self.ficha = Some((
            4120,
            Detalhes {
                empresa: "Mozilla Corporation".into(),
                inicio: "14/12/2026 08:05:16".into(),
                rodando_s: 2 * 86400 + 5 * 3600 + 59 * 60 + 8,
                usuario: "CONTOSO\\usuario".into(),
                integridade: Some("Média"),
                arquitetura: Some("64 bits (x64)"),
                prioridade: Some(0x20),
                prio_es: Some(2),
                prio_memoria: Some(5),
                eficiencia: false,
                linha: "\"C:\\Program Files\\Mozilla Firefox\\firefox.exe\"".into(),
                criado: 1,
                ..Default::default()
            },
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, exe: &str, mem: u64, cpu: f32, janela: bool) -> Proc {
        Proc { pid, exe: exe.into(), titulo: exe.trim_end_matches(".exe").into(), mem, cpu, janela, ..Default::default() }
    }

    fn nomes(v: &Processos, procs: &[Proc]) -> Vec<String> {
        v.linhas(procs)
            .iter()
            .map(|l| match l {
                Linha::Secao(t, n) => format!("{t}:{n}"),
                Linha::Grupo { exe, n, .. } => format!("{exe}x{n}"),
                Linha::Filho { pid, item, .. } => format!("{}{pid}", "-".repeat(item.nivel as usize)),
            })
            .collect()
    }

    #[test]
    fn agrupa_ordena_e_escolhe_os_alvos() {
        let procs = vec![p(10, "a.exe", 5, 0.1, false), p(11, "B.exe", 9, 0.5, false), p(12, "b.exe", 1, 0.0, true), p(13, "c.exe", 100, 0.2, false)];
        let mut v = Processos::default();
        // CPU, do maior para o menor; quem tem janela vai em Aplicativos
        assert_eq!(nomes(&v, &procs), ["Aplicativos:1", "b.exex2", "Processos em segundo plano:2", "c.exex1", "a.exex1"]);
        v.col = Col::Nome;
        v.abertos.insert("b.exe".into());
        assert_eq!(nomes(&v, &procs), ["Aplicativos:1", "b.exex2", "-11", "-12", "Processos em segundo plano:2", "a.exex1", "c.exex1"]);
        v.sel = Some(Sel::Grupo("b.exe".into()));
        assert_eq!(v.alvos(&procs).iter().map(|a| a.0).collect::<Vec<_>>(), [11, 12]);
        v.sel = Some(Sel::Proc(13));
        assert_eq!(v.alvos(&procs).iter().map(|a| a.0).collect::<Vec<_>>(), [13]);
        v.busca = "A".into();
        assert_eq!(nomes(&v, &procs), ["Processos em segundo plano:1", "a.exex1"]);
    }

    #[test]
    fn arvore_ignora_pid_reaproveitado_e_ciclos() {
        let f = |pid, pai, criado| Proc { pai, criado, ..p(pid, &format!("p{pid}.exe"), 1, 0.0, false) };
        // 30 diz ser filho de 10, mas é mais velho: o PID 10 foi reaproveitado
        let procs = vec![f(10, 0, 100), f(20, 10, 110), f(21, 20, 120), f(30, 10, 50), f(40, 40, 1)];
        let mut v = Processos { visao: Visao::Arvore, col: Col::Pid, ..Default::default() };
        assert_eq!(nomes(&v, &procs), ["10", "30", "40"]);
        v.busca = "p21".into();
        assert_eq!(nomes(&v, &procs), ["10", "-20", "--21"]);
        v.sel = Some(Sel::Proc(10));
        assert_eq!(v.arvore(&procs).iter().map(|a| a.0).collect::<Vec<_>>(), [10, 20, 21]);
        // ciclo (mesmo instante de criação) não trava
        let ciclo = vec![f(1, 2, 5), f(2, 1, 5)];
        v.sel = Some(Sel::Proc(1));
        assert_eq!(v.arvore(&ciclo).len(), 2);
    }

    #[test]
    fn ctrl_e_shift_escolhem_varios() {
        let procs = vec![p(1, "a.exe", 1, 0.0, false), p(2, "b.exe", 1, 0.0, false), p(3, "c.exe", 1, 0.0, false)];
        let mut v = Processos { visao: Visao::Lista, col: Col::Pid, ..Default::default() };
        v.pintadas = v.linhas(&procs);
        let pids = |v: &Processos| v.alvos(&procs).iter().map(|a| a.0).collect::<Vec<_>>();
        v.selecionar(0, false, false);
        v.selecionar(2, false, true);
        assert_eq!(pids(&v), [1, 2, 3]);
        v.selecionar(1, true, false);
        assert_eq!(pids(&v), [1, 3]);
        v.selecionar(1, false, false);
        assert_eq!(pids(&v), [2]);
    }

    /// Só confere o pedido: nenhuma ação é executada.
    #[test]
    fn acoes_de_risco_perguntam_antes() {
        let eu = std::process::id();
        let d = Dados { procs: vec![p(900_001, "a.exe", 1, 0.0, false), p(900_002, por_sistema("csrss.exe", "kwin_wayland"), 1, 0.0, false), p(eu, "ilhota.exe", 1, 0.0, false)], ..Default::default() };
        let mut v = Processos { sel: Some(Sel::Proc(900_001)), ..Default::default() };
        let pergunta = |e: Efeito| matches!(e, Efeito::Confirmar { .. });
        assert!(pergunta(v.acao(Acao::Suspender, &d)));
        assert!(pergunta(v.acao(Acao::Prioridade(TEMPO_REAL), &d)));
        assert!(pergunta(v.finalizar(&d, true)));
        assert!(matches!(v.acao(Acao::Prioridade(0x20), &d), Efeito::Executar { .. }));
        v.sel = Some(Sel::Proc(900_002));
        assert!(pergunta(v.finalizar(&d, false)));
        assert!(matches!(v.acao(Acao::Suspender, &d), Efeito::Nada));
        v.sel = Some(Sel::Proc(eu));
        assert!(matches!(v.acao(Acao::Suspender, &d), Efeito::Nada));
        assert!(pergunta(v.finalizar(&d, false)));
        v.busca = "x".into();
        assert!(v.tecla(VK_DELETE.0, false, &d).is_none());
    }

    #[test]
    fn criticos_e_unidades() {
        #[cfg(windows)]
        assert!(critico(4, "System") && critico(800, "CSRSS.exe") && !critico(800, "firefox.exe"));
        #[cfg(not(windows))]
        assert!(critico(1, "x") && critico(800, "plasmashell") && critico(800, "systemd") && !critico(800, "firefox") && ilhota(&(800, "ilhota".into(), 0)));
        assert_eq!(bytes(1_932_735_283.0), "1,8 GB");
        assert_eq!(bytes(440_401_920.0), "420 MB");
        assert_eq!(bytes(1_572_864.0), "1,5 MB");
        assert_eq!(pct(0.041), "4,1%");
        assert_eq!((pct_curto(0.0), pct_curto(0.11), pct_curto(0.075)), ("0%".into(), "11%".into(), "7,5%".into()));
    }
}
