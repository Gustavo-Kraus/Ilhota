//! Lado do Windows no PC remoto (`docs/remoto.md`): o processo `--anfitriao`, que a ilha abre e vigia
//! (`anfitriao/ilha.rs`). Fica à parte porque o codificador é código da placa: se cair, a ilha segue.
//! Conversa por linhas: a ilha manda `Pedido` na entrada padrão e lê `Aviso` na saída.

mod captura;
mod entrada;
pub mod ilha;
mod nvenc;
mod som;

use std::io::{BufRead, Write};
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::cifra::Chaves;
use super::mensagens::{Controle, Item};
use super::servidor::{Evento, Pareado, Servidor};
use crate::phone::{hex, unhex};
use captura::{Captura, Falha};

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pedido {
    Parear,
    Esquecer(String),
    Desconectar,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Aviso {
    Codigo(String),
    Pareou(String),
    Comecou(String),
    Acabou,
    Erro(String),
}

/// Aparelho pareado, como fica em `remoto.json` (a chave é a pública).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Aparelho {
    pub nome: String,
    pub chave: String,
}

pub fn arquivo() -> PathBuf {
    crate::platform::config_dir().join("remoto.json")
}

pub fn aparelhos(p: &Path) -> Vec<Aparelho> {
    std::fs::read(p).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn guardar(p: &Path, l: &[Aparelho]) -> Result<(), String> {
    let pasta = p.parent().ok_or("sem pasta")?;
    let nome = p.file_name().and_then(|n| n.to_str()).ok_or("sem nome")?;
    let j = serde_json::to_vec_pretty(l).map_err(|e| e.to_string())?;
    crate::papel::modelo::gravar_atomico(pasta, nome, &j).map_err(|e| e.to_string())
}

/// A chave deste PC, criada uma vez e guardada no cofre do Windows: "secreta publica".
fn chaves() -> Result<Chaves, String> {
    use crate::conexoes::cofre::{Cofre, WinCofre};
    const COFRE: &str = "pc-anfitriao";
    let lida = WinCofre.ler(COFRE).and_then(|s| {
        let (a, b) = s.split_once(' ')?;
        Some(Chaves { secreta: unhex(a)?, publica: unhex(b)? })
    });
    if let Some(k) = lida {
        return Ok(k);
    }
    let k = Chaves::novas()?;
    WinCofre.gravar(COFRE, &format!("{} {}", hex(&k.secreta), hex(&k.publica)))?;
    Ok(k)
}

/// `ilhota --anfitriao`: roda até a ilha fechar a entrada padrão.
pub fn rodar() -> i32 {
    let avisar = |a: Aviso| {
        let mut o = std::io::stdout().lock();
        let _ = writeln!(o, "{}", serde_json::to_string(&a).unwrap_or_default());
        let _ = o.flush();
    };
    let montar = || -> Result<Arc<Servidor>, String> {
        // shortcut: só IPv4 (rede local e VPN); IPv6 e UPnP quando for usar pela internet sem VPN
        // desligar e ligar rápido: o processo anterior ainda pode estar saindo
        let mut s = UdpSocket::bind(("0.0.0.0", super::PORTA));
        for _ in 0..20 {
            if s.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
            s = UdpSocket::bind(("0.0.0.0", super::PORTA));
        }
        let s = s.map_err(|e| format!("a porta {} está ocupada ({e})", super::PORTA))?;
        let pareados = aparelhos(&arquivo()).into_iter().filter_map(|a| Some(Pareado { chave: unhex(&a.chave)?, nome: a.nome })).collect();
        let nome = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
        Servidor::novo(s, chaves()?, nome, pareados).map_err(|e| e.to_string())
    };
    let srv = match montar() {
        Ok(s) => s,
        Err(e) => {
            crate::log(&format!("remoto: {e}"));
            avisar(Aviso::Erro(e));
            return 1;
        }
    };
    let s = srv.clone();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            match serde_json::from_str(&l) {
                Ok(Pedido::Parear) => avisar(s.abrir_pareamento().map_or_else(Aviso::Erro, Aviso::Codigo)),
                Ok(Pedido::Esquecer(c)) => {
                    let mut v = aparelhos(&arquivo());
                    v.retain(|a| a.chave != c);
                    // da memória sai de qualquer jeito
                    unhex(&c).iter().for_each(|c| s.esquecer(c));
                    if let Err(e) = guardar(&arquivo(), &v) {
                        avisar(Aviso::Erro(format!("não consegui gravar a lista de aparelhos: {e}")));
                    }
                }
                Ok(Pedido::Desconectar) => s.desconectar(),
                Err(_) => {}
            }
        }
        s.parar();
    });
    servir(&srv, &arquivo(), avisar);
    0
}

/// A rede e as sessões, até `srv.parar()`.
fn servir(srv: &Arc<Servidor>, lista: &Path, avisar: impl Fn(Aviso)) {
    unsafe { let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
    // sem isto as esperas de 5 ms viram 15,6 ms
    unsafe { windows::Win32::Media::timeBeginPeriod(1) };
    let mut sessao: Option<Sessao> = None;
    let mut entrada = entrada::Entrada::default();
    let mut presas: Vec<JoinHandle<()>> = Vec::new();
    srv.rodar(|e| match e {
        Evento::Pareou(p) => {
            let mut v = aparelhos(lista);
            let chave = hex(&p.chave);
            v.retain(|a| a.chave != chave);
            v.push(Aparelho { nome: p.nome.clone(), chave });
            match guardar(lista, &v) {
                Ok(()) => avisar(Aviso::Pareou(p.nome)),
                Err(e) => avisar(Aviso::Erro(format!("não consegui gravar a lista de aparelhos: {e}"))),
            }
        }
        Evento::Comecou { nome, largura, altura, hz, kbps, hevc } => {
            // pode vir de novo na mesma sessão: a captura anterior sai antes
            presas.extend(sessao.take().map(Sessao::parar).into_iter().flatten());
            if !hevc {
                return srv.controle(Controle::Erro { texto: "Este PC só manda vídeo em HEVC.".into() });
            }
            let q = Qualidade { max: (largura.clamp(320, 7680), altura.clamp(200, 4320)), hz: hz.clamp(10, 240), kbps: taxa(kbps) };
            sessao = Some(Sessao::nova(srv.clone(), q, std::mem::take(&mut presas)));
            avisar(Aviso::Comecou(nome));
        }
        Evento::Item(Item::Controle(c)) => {
            if let Some(s) = &sessao {
                match c {
                    Controle::QuadroChave => s.p.chave.store(true, Relaxed),
                    Controle::Taxa { kbps } => s.p.kbps.store(taxa(kbps), Relaxed),
                    _ => {}
                }
            }
        }
        Evento::Item(i) => {
            if sessao.is_some() {
                entrada.fazer(&i);
            }
        }
        Evento::Acabou => {
            entrada.soltar();
            presas.extend(sessao.take().map(Sessao::parar).into_iter().flatten());
            avisar(Aviso::Acabou);
        }
    });
    presas.extend(sessao.take().map(Sessao::parar).into_iter().flatten());
    presas.into_iter().for_each(|t| drop(t.join()));
    unsafe { windows::Win32::Media::timeEndPeriod(1) };
}

fn taxa(kbps: u32) -> u32 {
    kbps.clamp(1_000, 150_000)
}

#[derive(Clone, Copy)]
struct Qualidade {
    max: (u32, u32),
    hz: u32,
    kbps: u32,
}

/// O que a rede pede para a thread do vídeo.
struct Pedidos {
    parar: AtomicBool,
    chave: AtomicBool,
    kbps: AtomicU32,
}

struct Sessao {
    p: Arc<Pedidos>,
    threads: Vec<JoinHandle<()>>,
}

impl Sessao {
    fn nova(srv: Arc<Servidor>, q: Qualidade, antes: Vec<JoinHandle<()>>) -> Sessao {
        let p = Arc::new(Pedidos { parar: AtomicBool::new(false), chave: AtomicBool::new(false), kbps: AtomicU32::new(q.kbps) });
        let (p1, s1, p2) = (p.clone(), srv.clone(), p.clone());
        let video = std::thread::spawn(move || {
            // só uma captura da tela por processo: a anterior precisa ter saído
            antes.into_iter().for_each(|t| drop(t.join()));
            video(&s1, q, &p1);
        });
        let som = std::thread::spawn(move || som::rodar(&p2.parar, |b| srv.som(b)));
        Sessao { p, threads: vec![video, som] }
    }

    /// Não espera: quem chama é a thread da rede.
    fn parar(self) -> Vec<JoinHandle<()>> {
        self.p.parar.store(true, Relaxed);
        self.threads
    }
}

fn video(srv: &Servidor, q: Qualidade, p: &Pedidos) {
    use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
    unsafe {
        // a tela não apaga enquanto alguém usa o PC de longe
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    let mut dito = String::new();
    while !p.parar.load(Relaxed) {
        match transmitir(srv, q, p) {
            Ok(()) => {}
            Err(Falha::Passa(e)) => {
                if e != dito {
                    crate::log(&format!("remoto: vídeo: {e}"));
                    dito = e;
                }
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(Falha::Fim(e)) => {
                crate::log(&format!("remoto: vídeo: {e}"));
                srv.controle(Controle::Erro { texto: e });
                break;
            }
        }
    }
    unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
}

/// Captura, comprime e manda até `parar` ou a tela mudar.
fn transmitir(srv: &Servidor, q: Qualidade, p: &Pedidos) -> Result<(), Falha> {
    let mut c = Captura::nova(q.max)?;
    let (largura, altura) = c.tamanho();
    let mut kbps = p.kbps.load(Relaxed);
    let mut n = nvenc::Nvenc::novo(&c.dev, c.textura(), largura, altura, q.hz, kbps).map_err(Falha::Fim)?;
    srv.controle(Controle::Video { hevc: true, largura, altura, hz: q.hz });
    let quadro = Duration::from_secs(1) / q.hz;
    let (mut b, mut vez, mut tem) = (Vec::new(), Instant::now(), false);
    // quem acabou de abrir não tem nada antes
    p.chave.store(true, Relaxed);
    while !p.parar.load(Relaxed) {
        // no ritmo de quem vê: o Windows junta o que mudou e entrega só o mais novo
        std::thread::sleep(vez.saturating_duration_since(Instant::now()));
        let mudou = c.proximo(50)?;
        tem |= mudou;
        // tela parada: só manda de novo se pediram um quadro inteiro
        if !tem || !(mudou || p.chave.load(Relaxed)) {
            continue;
        }
        vez = (vez + quadro).max(Instant::now());
        let nova = p.kbps.load(Relaxed);
        if nova != kbps {
            kbps = nova;
            n.taxa(kbps).map_err(Falha::Passa)?;
        }
        let chave = p.chave.swap(false, Relaxed);
        n.quadro(chave, &mut b).map_err(Falha::Passa)?;
        srv.quadro(&b, chave);
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::remoto::cliente::{conectar, parear};
    use crate::remoto::enlace::Msg;
    use crate::remoto::mensagens::VERSAO;
    use crate::remoto::video::{Montador, Quadro};
    use std::sync::mpsc::channel;

    #[test]
    fn linhas_entre_a_ilha_e_o_anfitriao() {
        let ida = |p: Pedido| serde_json::to_string(&p).unwrap();
        assert_eq!((ida(Pedido::Parear), ida(Pedido::Esquecer("ab".into()))), ("\"parear\"".into(), "{\"esquecer\":\"ab\"}".into()));
        for a in [Aviso::Codigo("123".into()), Aviso::Comecou("Note\n\"x\"".into()), Aviso::Acabou] {
            let l = serde_json::to_string(&a).unwrap();
            assert!(!l.contains('\n'));
            assert_eq!(serde_json::from_str::<Aviso>(&l).unwrap(), a);
        }
    }

    /// Tipos das partes (NAL) de um quadro HEVC em Annex B.
    fn partes(b: &[u8]) -> Vec<u8> {
        b.windows(4).filter(|w| w[..3] == [0, 0, 1]).map(|w| w[3] >> 1 & 63).collect()
    }

    /// Transmite a tela e o som deste PC para um visitante em 127.0.0.1. Nada é gravado, e nenhuma
    /// tecla ou clique é mandado. Precisa de placa NVIDIA.
    #[test]
    #[ignore = "usa a tela e a placa de vídeo"]
    fn transmissao_ao_vivo() {
        let lista = std::env::temp_dir().join(format!("ilhota-remoto-{}", std::process::id())).join("remoto.json");
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let host = s.local_addr().unwrap().to_string();
        let srv = Servidor::novo(s, Chaves::novas().unwrap(), "Principal".into(), vec![]).unwrap();
        let (tx, avisos) = channel();
        let laco = std::thread::spawn({
            let (srv, lista) = (srv.clone(), lista.clone());
            move || servir(&srv, &lista, |a| tx.send(a).unwrap())
        });
        let espera = || avisos.recv_timeout(Duration::from_secs(3)).unwrap();
        let eu = Chaves::novas().unwrap();
        let p = parear(&eu, &srv.abrir_pareamento().unwrap(), &host, 1, "Notebook").unwrap();
        assert_eq!(espera(), Aviso::Pareou("Notebook".into()));
        assert_eq!(aparelhos(&lista), [Aparelho { nome: "Notebook".into(), chave: hex(&eu.publica) }]);

        let e = conectar(&eu, &p.chave, &host, 1).unwrap();
        e.sock.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
        let ver = |ms: u64| {
            let (mut m, mut b, mut q, mut som, mut ctl) = (Montador::default(), [0; 2048], Vec::<Quadro>::new(), 0, Vec::new());
            let ate = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < ate {
                if let Ok((n, de)) = e.sock.recv_from(&mut b) {
                    match e.receber(&b[..n], de) {
                        Some(Msg::Video(p)) => drop(m.parte(&p, e.agora()).is_some()),
                        Some(Msg::Som(_)) => som += 1,
                        Some(Msg::Itens(v)) => ctl.extend(v),
                        _ => {}
                    }
                }
                e.tique();
                m.faltas(e.agora(), e.rtt()).iter().for_each(|p| e.enviar(p));
                q.extend(std::iter::from_fn(|| m.pronto()));
            }
            println!("{} quadros ({} chave), {} KB, {som} blocos de som, {} perdidos, ida e volta {} us, {ctl:?}", q.len(), q.iter().filter(|q| q.chave).count(), q.iter().map(|q| q.dados.len()).sum::<usize>() / 1024, m.perdidos, e.rtt());
            (q, ctl)
        };
        let comecar = |largura, altura| e.item(&Item::Controle(Controle::Comecar { versao: VERSAO, largura, altura, hz: 60, kbps: 20_000, hevc: true }));
        let tamanho = |c: &[Item]| c.iter().rev().find_map(|i| if let Item::Controle(Controle::Video { largura, altura, .. }) = i { Some((*largura, *altura)) } else { None });

        comecar(1920, 1080);
        let (q, c) = ver(4000);
        assert_eq!(espera(), Aviso::Comecou("Notebook".into()));
        assert!(q[0].chave && partes(&q[0].dados).starts_with(&[32, 33, 34]), "{:?}", partes(&q[0].dados));
        assert!(q.iter().all(|q| partes(&q.dados).iter().all(|t| matches!(t, 1 | 19 | 20 | 32..=34 | 39 | 40))));
        assert!(tamanho(&c).is_some_and(|(w, h)| w <= 1920 && h <= 1080));

        // quadro inteiro a pedido, mesmo com a tela parada, e outra taxa
        e.item(&Item::Controle(Controle::Taxa { kbps: 5_000 }));
        e.item(&Item::Controle(Controle::QuadroChave));
        let (q, c) = ver(1500);
        assert!(q.iter().any(|q| q.chave) && !c.iter().any(|i| matches!(i, Item::Controle(Controle::Erro { .. }))));

        // recomeçar menor, na mesma sessão
        comecar(1280, 720);
        let (q, c) = ver(3000);
        assert!(q.iter().any(|q| q.chave));
        assert!(tamanho(&c).is_some_and(|(w, h)| w <= 1280 && h <= 720));
        assert_eq!(espera(), Aviso::Comecou("Notebook".into()));

        srv.desconectar();
        assert_eq!(espera(), Aviso::Acabou);
        srv.parar();
        laco.join().unwrap();
        let _ = std::fs::remove_dir_all(lista.parent().unwrap());
    }
}
