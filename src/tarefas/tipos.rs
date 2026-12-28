//! O que a coleta entrega às páginas: os mesmos tipos no Windows e no Linux.

use std::sync::Arc;

/// Ícone que a coleta manda para a janela: HICON (quem recebe destrói) ou arquivo do tema.
#[cfg(windows)]
pub type Icone = isize;
#[cfg(not(windows))]
pub type Icone = std::path::PathBuf;

/// Alvo de uma ação: (pid, exe, criação). O que não muda junto com o PID confere se ele ainda é o mesmo.
pub type Alvo = (u32, String, i64);

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub pid: u32,
    /// Nome do arquivo ("firefox.exe").
    pub exe: String,
    /// Nome bonito ("Firefox").
    pub titulo: String,
    pub caminho: String,
    /// 0..1 de todos os núcleos.
    pub cpu: f32,
    pub mem: u64,
    /// Tem janela aberta: vai em "Aplicativos".
    pub janela: bool,
    pub pai: u32,
    /// FILETIME da criação; distingue um PID reaproveitado.
    pub criado: i64,
    /// Tempo de CPU acumulado, em 100 ns.
    pub tempo_cpu: u64,
    pub ler: f64,
    pub gravar: f64,
    /// 0..1 no motor de vídeo mais ocupado.
    pub gpu: f32,
    pub suspenso: bool,
    pub eficiencia: bool,
    pub threads: u32,
    /// Linux: id do .desktop do aplicativo (ou `KERNEL`). Vazio = o exe é o grupo.
    pub app: String,
}

impl Proc {
    /// O que junta processos na visão Apps.
    pub fn grupo(&self) -> String {
        if self.app.is_empty() { self.exe.to_lowercase() } else { self.app.clone() }
    }

    pub fn chave_icone(&self) -> &str {
        if self.app.is_empty() { &self.caminho } else { &self.app }
    }

    pub fn alvo(&self) -> Alvo {
        (self.pid, self.exe.clone(), self.criado)
    }
}

/// `Proc::app` das threads do kernel do Linux.
#[cfg_attr(windows, allow(dead_code))]
pub const KERNEL: &str = "\0kernel";

#[derive(Clone, Debug, Default)]
pub struct Totais {
    pub cpu: f32,
    pub cpu_nome: String,
    pub nucleos: usize,
    /// Uso (0..1) de cada processador lógico.
    pub por_nucleo: Vec<f32>,
    pub mem_usada: u64,
    pub mem_total: u64,
    pub confirmada: u64,
    pub limite: u64,
    /// Cache do sistema e pool paginado do kernel.
    pub em_cache: u64,
    pub pool_paginado: u64,
    /// 0..1 do tempo em que o disco esteve ocupado.
    pub disco_ativo: f32,
    pub disco_ler: f64,
    pub disco_gravar: f64,
    pub net_baixar: f64,
    pub net_enviar: f64,
    pub gpu: Option<f32>,
    pub gpu_temp: Option<u32>,
    pub vram: Option<(u64, u64)>,
    pub processos: u32,
    pub threads: u32,
    pub identificadores: u32,
    pub ligado_ha: u64,
    /// Parte da CPU gasta no modo kernel (0..1).
    pub kernel: f32,
    pub cpu_ghz: f64,
    pub discos: Vec<Disco>,
    pub redes: Vec<Rede>,
    pub gpus: Vec<Gpu>,
    pub bateria: Option<Bateria>,
    pub composicao: Composicao,
    pub ficha: Arc<Ficha>,
    /// Linux: troca (swap) em uso e total.
    pub troca: Option<(u64, u64)>,
}

#[derive(Default)]
pub struct Amostra {
    pub procs: Vec<Proc>,
    pub tot: Totais,
    /// Ícones ainda não entregues, pela chave de `Proc::chave_icone`.
    pub icones: Vec<(String, Icone)>,
}

#[derive(Clone, Debug, Default)]
pub struct Disco {
    pub num: u32,
    /// "C:" ou "D: E:".
    pub letras: String,
    pub modelo: String,
    /// "SSD (NVMe)", "HD (SATA)"...
    pub tipo: String,
    pub capacidade: u64,
    /// 0..1 do tempo ocupado.
    pub ativo: f32,
    pub ler: f64,
    pub gravar: f64,
    pub resposta_ms: f32,
    pub fila: f32,
    pub temp: Option<u32>,
}

#[derive(Clone, Debug, Default)]
pub struct Rede {
    pub id: u64,
    /// "Ethernet", "Wi-Fi".
    pub nome: String,
    pub adaptador: String,
    pub tipo: String,
    pub baixar: f64,
    pub enviar: f64,
    /// bits por segundo.
    pub velocidade: u64,
    pub mac: String,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
}

/// Motores mostrados na página, na ordem de `Gpu::motores`.
pub const MOTORES: [(&str, &str); 4] = [("3D", "3D"), ("Copy", "Cópia"), ("VideoDecode", "Decodificação de vídeo"), ("VideoEncode", "Codificação de vídeo")];

#[derive(Clone, Debug, Default)]
pub struct Gpu {
    /// LUID do adaptador.
    pub id: u64,
    pub nome: String,
    pub uso: f32,
    pub motores: [f32; 4],
    pub dedicada: u64,
    pub dedicada_total: u64,
    pub compartilhada: u64,
    pub compartilhada_total: u64,
    pub temp: Option<u32>,
    pub driver: String,
}

#[derive(Clone, Debug, Default)]
pub struct Bateria {
    /// 0..1.
    pub carga: f32,
    pub na_tomada: bool,
    pub restante_s: Option<u32>,
    pub cheia_mwh: Option<u32>,
    pub projeto_mwh: Option<u32>,
    /// Positivo carregando, negativo descarregando.
    pub taxa_mw: Option<i32>,
}

/// Composição da memória física (bytes).
#[derive(Clone, Debug, Default)]
pub struct Composicao {
    pub modificada: u64,
    pub reserva: u64,
    pub livre: u64,
    /// Memória física do processo "Memory Compression".
    pub comprimida: u64,
}

/// O que não muda com o computador ligado.
#[derive(Clone, Debug, Default)]
pub struct Ficha {
    pub cpu_base_ghz: f64,
    pub soquetes: u32,
    pub nucleos: u32,
    /// (P, E) em processadores híbridos.
    pub hibrido: Option<(u32, u32)>,
    pub l1: u64,
    pub l2: u64,
    pub l3: u64,
    pub virtualizacao: bool,
    pub mem_mhz: Option<u32>,
    /// (usados, total).
    pub slots: Option<(u32, u32)>,
    pub formato: Option<&'static str>,
    /// Memória instalada que o Windows não usa (reservada pelo hardware).
    pub reservada: Option<u64>,
    pub sistema: String,
    pub computador: String,
}

/// A de mais memória própria; no empate, a que mais a usa.
pub fn gpu_principal(g: &[Gpu]) -> Option<&Gpu> {
    g.iter().max_by_key(|x| (x.dedicada_total, x.dedicada))
}

/// O que o painel lateral mostra além da amostra. `None`/vazio = sem permissão.
#[derive(Clone, Debug, Default)]
#[cfg_attr(windows, allow(dead_code))]
pub struct Detalhes {
    /// Do arquivo; quem chama lê uma vez por processo (`empresa`).
    pub empresa: String,
    /// FILETIME da criação: com o PID, diz de quem é a ficha.
    pub criado: i64,
    /// Data e hora locais em que começou.
    pub inicio: String,
    pub rodando_s: u64,
    pub usuario: String,
    pub integridade: Option<&'static str>,
    pub arquitetura: Option<&'static str>,
    /// Classe de prioridade do Windows.
    pub prioridade: Option<u32>,
    pub prio_es: Option<u32>,
    pub prio_memoria: Option<u32>,
    pub eficiencia: bool,
    pub linha: String,
    /// Linux: unidade do systemd em que ele roda.
    pub unidade: String,
    /// Linux: memória proporcional (PSS) em bytes; chega depois, de uma thread. 0 = sem leitura.
    pub pss: Arc<std::sync::atomic::AtomicU64>,
}
