//! Contrato entre a janela e as páginas. Cada aba é um arquivo em `paginas/` que
//! implementa `Pagina`. A página só desenha e decide; tudo que precisa acontecer
//! fora do empréstimo do estado (menu, pergunta, ação no sistema, trocar de aba)
//! sai como `Efeito`, que a janela executa.

// contrato completo para as páginas: nem toda peça já tem quem use
#![allow(dead_code)]

use super::ajustes::Ajustes;
use super::base::{BotaoBarra, Id, Ui, PONTOS};
use super::tipos::{Proc, Totais};
use crate::render::Rect;
use std::collections::{HashMap, VecDeque};

#[cfg(windows)]
pub use windows::Win32::UI::Input::KeyboardAndMouse::{VK_DELETE, VK_DOWN, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_TAB, VK_UP};
/// As mesmas teclas no Linux (a janela já traduz para os códigos do Windows).
#[cfg(not(windows))]
mod teclas {
    pub struct Vk(pub u16);
    pub const VK_TAB: Vk = Vk(0x09);
    pub const VK_RETURN: Vk = Vk(0x0D);
    pub const VK_ESCAPE: Vk = Vk(0x1B);
    pub const VK_SPACE: Vk = Vk(0x20);
    pub const VK_LEFT: Vk = Vk(0x25);
    pub const VK_UP: Vk = Vk(0x26);
    pub const VK_RIGHT: Vk = Vk(0x27);
    pub const VK_DOWN: Vk = Vk(0x28);
    pub const VK_DELETE: Vk = Vk(0x2E);
}
#[cfg(not(windows))]
pub use teclas::*;

/// A janela do gerenciador, para as threads das páginas avisarem (0 = sem janela).
pub static AVISAR: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// "Chegou o que uma página pediu": a janela redesenha.
pub const WM_PAGINA: u32 = crate::platform::WM_APP + 2;

/// Dados de todas as páginas, vindos da thread de coleta.
#[derive(Default)]
pub struct Dados {
    pub procs: Vec<Proc>,
    pub tot: Totais,
    /// CPU, memória e disco ativo (0..1), rede total (bytes/s) e GPU (0..1).
    pub hist: [VecDeque<f32>; 5],
    /// Só o envio da rede (bytes/s).
    pub hist_envio: VecDeque<f32>,
    pub hist_nucleos: Vec<VecDeque<f32>>,
    /// Parte kernel da CPU (0..1).
    pub hist_kernel: VecDeque<f32>,
    /// Séries por aparelho: chave → (principal, tracejada). Ver `registrar`.
    pub hist_disp: HashMap<String, (VecDeque<f32>, VecDeque<f32>)>,
    /// Teclas seguradas no clique que está sendo entregue.
    pub ctrl: bool,
    pub shift: bool,
    /// Intervalo entre amostras.
    pub intervalo_ms: u64,
    pub admin: bool,
    /// Versão do rodapé; fixa nas imagens de teste, para elas não mudarem a cada versão.
    pub versao: &'static str,
    /// Opções salvas; mude com `Efeito::Ajustar`.
    pub ajustes: Ajustes,
}

fn guardar(h: &mut VecDeque<f32>, v: f32) {
    h.push_back(v);
    while h.len() > PONTOS {
        h.pop_front();
    }
}

impl Dados {
    pub fn mem_frac(&self) -> f32 {
        if self.tot.mem_total > 0 {
            self.tot.mem_usada as f32 / self.tot.mem_total as f32
        } else {
            0.0
        }
    }

    /// A rede não tem teto fixo: os gráficos usam o pico da janela (no mínimo 100 KB/s).
    pub fn pico_rede(&self) -> f32 {
        self.hist[3].iter().copied().fold(102_400.0f32, f32::max)
    }

    /// Guarda a amostra atual no histórico dos gráficos.
    pub fn registrar(&mut self) {
        let mem = self.mem_frac();
        let t = &self.tot;
        let vals = [t.cpu, mem, t.disco_ativo, (t.net_baixar + t.net_enviar) as f32, t.gpu.unwrap_or(0.0)];
        for (h, val) in self.hist.iter_mut().zip(vals) {
            guardar(h, val);
        }
        guardar(&mut self.hist_envio, t.net_enviar as f32);
        self.hist_nucleos.resize(t.por_nucleo.len().max(self.hist_nucleos.len()), VecDeque::new());
        for (h, val) in self.hist_nucleos.iter_mut().zip(&self.tot.por_nucleo) {
            guardar(h, *val);
        }
        guardar(&mut self.hist_kernel, self.tot.kernel);
        for (chave, a, b) in series(&self.tot) {
            let h = self.hist_disp.entry(chave).or_default();
            guardar(&mut h.0, a);
            guardar(&mut h.1, b);
        }
    }
}

/// (chave, principal, tracejada) de cada série por aparelho: `d<n>` disco ativo,
/// `dt<n>` leitura/gravação, `r<id>` rede, `g<id>` GPU, `g<id>:<motor>`, `gm<id>`
/// memória de vídeo e `b` bateria.
pub fn series(t: &Totais) -> Vec<(String, f32, f32)> {
    let mut s = Vec::new();
    for d in &t.discos {
        s.push((format!("d{}", d.num), d.ativo, 0.0));
        s.push((format!("dt{}", d.num), d.ler as f32, d.gravar as f32));
    }
    for r in &t.redes {
        s.push((format!("r{}", r.id), r.baixar as f32, r.enviar as f32));
    }
    for g in &t.gpus {
        s.push((format!("g{}", g.id), g.uso, 0.0));
        s.push((format!("gm{}", g.id), g.dedicada as f32, g.compartilhada as f32));
        for (k, m) in g.motores.iter().enumerate() {
            s.push((format!("g{}:{k}", g.id), *m, 0.0));
        }
    }
    if let Some(b) = &t.bateria {
        s.push(("b".into(), b.carga, 0.0));
    }
    s
}

/// Item de menu; `texto` vazio é um separador.
pub struct ItemMenu {
    pub id: u32,
    pub texto: String,
    pub marcado: bool,
    pub ativo: bool,
}

impl ItemMenu {
    pub fn novo(id: u32, texto: &str) -> ItemMenu {
        ItemMenu { id, texto: texto.into(), marcado: false, ativo: true }
    }
}

/// O que a janela faz por uma página, fora do empréstimo do estado.
pub enum Efeito {
    Nada,
    /// Menu no ponteiro; a escolha volta em `Pagina::escolher`.
    Menu(Vec<ItemMenu>),
    /// Pergunta Sim/Não (padrão: Não). "Sim" volta em `Pagina::confirmado(codigo)`.
    Confirmar { titulo: String, texto: String, codigo: u32 },
    /// Ação no sistema; o erro volta em `Pagina::concluido(codigo)`.
    // shortcut: no Windows roda na thread da janela e a bloqueia; para ação demorada, use uma thread (como no Linux)
    Executar { codigo: u32, acao: Box<dyn FnOnce() -> Option<String> + Send> },
    /// Troca de aba (índice em `paginas::ABAS`).
    Aba(usize),
    /// Troca de aba e entrega `item` em `Pagina::receber`.
    Abrir { aba: usize, item: u32 },
    /// Vai para Processos com o processo selecionado.
    SelecionarPid(u32),
    /// Muda as opções salvas e aplica.
    Ajustar(Box<dyn FnOnce(&mut Ajustes)>),
}

pub trait Pagina {
    fn desenhar(&mut self, ui: &mut Ui, area: Rect, d: &Dados);

    fn clicar(&mut self, _id: Id, _d: &Dados) -> Efeito {
        Efeito::Nada
    }
    fn duplo(&mut self, id: Id, d: &Dados) -> Efeito {
        self.clicar(id, d)
    }
    /// Botão direito: os itens do menu (vazio = sem menu). Pode selecionar a linha.
    fn menu(&mut self, _id: Id, _d: &Dados) -> Vec<ItemMenu> {
        Vec::new()
    }
    fn escolher(&mut self, _item: u32, _d: &Dados) -> Efeito {
        Efeito::Nada
    }
    fn confirmado(&mut self, _codigo: u32, _d: &Dados) -> Efeito {
        Efeito::Nada
    }
    fn concluido(&mut self, _codigo: u32, _erro: Option<String>) {}
    /// Tecla (VK_*). `None` = não tratou.
    fn tecla(&mut self, _vk: u16, _ctrl: bool, _d: &Dados) -> Option<Efeito> {
        None
    }
    /// WM_CHAR, só nas páginas sem busca (com busca, o texto vai para `busca`).
    fn caractere(&mut self, _ch: u32) {}
    /// Roda do mouse, em pixels (positivo desce).
    fn roda(&mut self, _delta: f32, _x: f32, _y: f32) {}
    /// Arrasto começado num `Id::Barra`.
    fn arrastar(&mut self, _id: Id, _x: f32, _y: f32) {}

    /// Texto apagado da caixa de busca.
    fn dica_busca(&self) -> Option<&'static str> {
        None
    }
    /// O texto da busca desta página; a janela digita nele.
    fn busca(&mut self) -> Option<&mut String> {
        None
    }
    /// A busca mudou.
    fn buscou(&mut self) {}
    fn botoes(&self, _d: &Dados) -> Vec<BotaoBarra> {
        Vec::new()
    }
    /// As opções salvas mudaram (ou a janela abriu).
    fn aplicar_ajustes(&mut self, _a: &Ajustes) {}
    /// Depois de um clique: o que a página quer que continue assim na próxima vez.
    fn lembrar(&self, _a: &mut Ajustes) {}
    /// Amostra nova (a cada intervalo, em todas as páginas; não chega pausado).
    fn amostra(&mut self, _d: &Dados) {}
    fn receber(&mut self, _item: u32, _d: &Dados) {}
    fn selecionar_pid(&mut self, _pid: u32, _d: &Dados) {}
    /// Só para o `--snapshot`: enche a página com dados inventados. O snapshot
    /// nunca chama `amostra`, e `Default` não pode ler nada do sistema.
    fn dados_falsos(&mut self) {}
}
