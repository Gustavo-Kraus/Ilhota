//! A rede do visitante até a sessão abrir: parear e conectar.

use super::cifra::{cabeca, sorteio, Aperto, Chaves, Tipo};
use super::enlace::Enlace;
use super::servidor::{nome_limpo, Pareado};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

const DESISTE: Duration = Duration::from_secs(6);
const REPETE: Duration = Duration::from_millis(300);

type Res<T> = Result<T, String>;

/// "192.168.0.10, casa.exemplo.net:5000" → todos os endereços; ganha o que responder primeiro.
pub fn enderecos(host: &str, porta: u16) -> Res<Vec<SocketAddr>> {
    let mut o: Vec<SocketAddr> = Vec::new();
    for h in host.split(',').map(str::trim).filter(|h| !h.is_empty()) {
        // com porta, sem porta, ou IPv6 puro
        let r = match h.parse::<std::net::IpAddr>() {
            Ok(ip) => Ok(vec![SocketAddr::new(ip, porta)]),
            Err(_) => h.to_socket_addrs().or_else(|_| (h, porta).to_socket_addrs()).map(|i| i.collect()),
        };
        o.extend(r.unwrap_or_default());
    }
    if o.is_empty() {
        return Err(format!("Não achei o endereço \"{host}\"."));
    }
    Ok(o)
}

/// Um socket por família: IPv4 e IPv6 podem ser tentados juntos.
fn sockets(end: &[SocketAddr]) -> Res<Vec<Arc<UdpSocket>>> {
    let mut v = Vec::new();
    for (tem, local) in [(end.iter().any(|e| e.is_ipv4()), "0.0.0.0:0"), (end.iter().any(|e| e.is_ipv6()), "[::]:0")] {
        if tem {
            if let Ok(s) = UdpSocket::bind(local) {
                s.set_read_timeout(Some(Duration::from_millis(20))).map_err(|e| e.to_string())?;
                v.push(Arc::new(s));
            }
        }
    }
    if v.is_empty() { Err("Sem rede.".into()) } else { Ok(v) }
}

fn mandar(socks: &[Arc<UdpSocket>], end: &[SocketAddr], p: &[u8]) {
    for s in socks {
        let v4 = s.local_addr().is_ok_and(|a| a.is_ipv4());
        end.iter().filter(|e| e.is_ipv4() == v4).for_each(|e| drop(s.send_to(p, e)));
    }
}

/// Repete `p` até chegar um pacote que `serve` aceite.
fn perguntar<T>(socks: &[Arc<UdpSocket>], end: &[SocketAddr], p: &[&[u8]], ate: Instant, mut serve: impl FnMut(&[u8], SocketAddr, &Arc<UdpSocket>) -> Option<T>) -> Option<T> {
    let mut b = [0; 2048];
    while Instant::now() < ate {
        p.iter().for_each(|p| mandar(socks, end, p));
        let volta = Instant::now();
        while volta.elapsed() < REPETE {
            for s in socks {
                if let Ok((n, de)) = s.recv_from(&mut b) {
                    if let Some(t) = serve(&b[..n], de, s) {
                        return Some(t);
                    }
                }
            }
        }
    }
    None
}

/// Troca as chaves usando o código mostrado no anfitrião.
pub fn parear(eu: &Chaves, codigo: &str, host: &str, porta: u16, nome: &str) -> Res<Pareado> {
    let end = enderecos(host, porta)?;
    let socks = sockets(&end)?;
    let id = sorteio()?;
    let mut a = Aperto::parear(eu, codigo, true, id)?;
    let p1 = a.escrever(Tipo::Parear1, b"")?;
    let ate = Instant::now() + DESISTE;
    let dele = perguntar(&socks, &end, &[&p1], ate, |p, _, _| (cabeca(p) == Some((Tipo::Parear2, id))).then(|| a.ler(p).ok()).flatten())
        .ok_or("O PC não respondeu. Confira o endereço, o código (vale 2 minutos) e se o acesso está ligado nele.")?;
    let chave = a.outro().ok_or("cifra: sem chave")?;
    let p3 = a.escrever(Tipo::Parear3, nome.as_bytes())?;
    // a conexão responder prova que o outro lado guardou a nossa chave
    abrir(eu, &chave, &socks, &end, &[&p3], ate + DESISTE)?;
    Ok(Pareado { nome: nome_limpo(&dele), chave })
}

pub fn conectar(eu: &Chaves, anfitriao: &[u8], host: &str, porta: u16) -> Res<Enlace> {
    let end = enderecos(host, porta)?;
    abrir(eu, anfitriao, &sockets(&end)?, &end, &[], Instant::now() + DESISTE)
}

fn abrir(eu: &Chaves, anfitriao: &[u8], socks: &[Arc<UdpSocket>], end: &[SocketAddr], antes: &[&[u8]], ate: Instant) -> Res<Enlace> {
    while Instant::now() < ate {
        // aperto novo a cada tentativa: a resposta perdida não prende a sessão
        let id = sorteio()?;
        let mut a = Aperto::conectar(eu, anfitriao, id)?;
        let p = a.escrever(Tipo::Conectar1, b"")?;
        let mut todos = antes.to_vec();
        todos.push(&p);
        let r = perguntar(socks, end, &todos, Instant::now() + REPETE, |p, de, s| (cabeca(p) == Some((Tipo::Conectar2, id)) && a.ler(p).is_ok()).then(|| (de, s.clone())));
        if let Some((de, s)) = r {
            return Ok(Enlace::novo(s, de, a.sessao()?));
        }
    }
    Err("O PC não respondeu. Ele está ligado, com o acesso remoto ativado?".into())
}

#[cfg(test)]
mod testes {
    use super::super::enlace::Msg;
    use super::super::mensagens::{Controle, Item, VERSAO};
    use super::super::servidor::{Evento, Servidor};
    use super::super::video::Montador;
    use super::*;
    use std::sync::mpsc::channel;

    fn comecar(versao: u32) -> Item {
        Item::Controle(Controle::Comecar { versao, largura: 1920, altura: 1080, hz: 60, kbps: 50_000, hevc: true })
    }

    #[test]
    fn enderecos_com_e_sem_porta() {
        let e = enderecos("127.0.0.1, 10.0.0.2:99, ::1, [::1]:7", 47810).unwrap();
        assert_eq!(e.iter().map(|e| e.to_string()).collect::<Vec<_>>(), ["127.0.0.1:47810", "10.0.0.2:99", "[::1]:47810", "[::1]:7"]);
        assert!(enderecos(" , ", 1).is_err());
    }

    /// Parear, conectar, ver, controlar, reconectar e sair, pela rede local de verdade.
    #[test]
    fn sessao_inteira() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let host = s.local_addr().unwrap().to_string();
        let srv = Servidor::novo(s, Chaves::novas().unwrap(), "Principal".into(), vec![]).unwrap();
        let (tx, ev) = channel();
        let (s2, laco) = (srv.clone(), std::thread::spawn({
            let srv = srv.clone();
            move || srv.rodar(|e| tx.send(e).unwrap())
        }));
        let espera = || ev.recv_timeout(Duration::from_secs(3)).unwrap();
        let eu = Chaves::novas().unwrap();

        let cod = srv.abrir_pareamento().unwrap();
        let p = parear(&eu, &cod, &host, 1, "Note\nbook").unwrap();
        assert_eq!(p.nome, "Principal");
        assert_eq!(espera(), Evento::Pareou(Pareado { nome: "Notebook".into(), chave: eu.publica.clone() }));

        let e = conectar(&eu, &p.chave, &host, 1).unwrap();
        e.sock.set_read_timeout(Some(Duration::from_millis(5))).unwrap();
        // antes do começo a entrada não vale
        e.item(&Item::Tecla(30, true));
        e.item(&comecar(VERSAO));
        e.item(&Item::Mouse(3, -4));
        assert!(matches!(espera(), Evento::Comecou { nome, hz: 60, .. } if nome == "Notebook"));
        assert_eq!(espera(), Evento::Item(Item::Mouse(3, -4)));

        let dados: Vec<u8> = (0..200_000u32).map(|i| (i * 7) as u8).collect();
        s2.controle(Controle::Video { hevc: true, largura: 1920, altura: 1080, hz: 60 });
        s2.som(&[5; 960]);
        s2.quadro(&dados, true);
        let (mut m, mut b, mut som, mut video, mut quadro) = (Montador::default(), [0; 2048], 0, false, None);
        let ate = Instant::now() + Duration::from_secs(3);
        while (quadro.is_none() || e.rtt() == 20_000) && Instant::now() < ate {
            if let Ok((n, de)) = e.sock.recv_from(&mut b) {
                match e.receber(&b[..n], de) {
                    Some(Msg::Video(p)) => drop(m.parte(&p, e.agora()).is_some()),
                    Some(Msg::Som(p)) => som = p.len(),
                    Some(Msg::Itens(v)) => video |= v.iter().any(|i| matches!(i, Item::Controle(Controle::Video { .. }))),
                    _ => {}
                }
            }
            e.tique();
            m.faltas(e.agora(), e.rtt()).iter().for_each(|p| e.enviar(p));
            quadro = m.pronto().or(quadro);
        }
        assert_eq!(quadro.unwrap().dados, dados);
        assert!(video && som == 965);
        assert!(e.rtt() < 20_000, "{}", e.rtt());

        // outra sessão do mesmo PC toma o lugar da primeira
        let e2 = conectar(&eu, &p.chave, &host, 1).unwrap();
        e2.item(&comecar(VERSAO));
        assert_eq!(espera(), Evento::Acabou);
        assert!(matches!(espera(), Evento::Comecou { .. }));
        e2.item(&Item::Controle(Controle::Adeus));
        assert_eq!(espera(), Evento::Acabou);

        s2.parar();
        laco.join().unwrap();
        assert!(ev.try_recv().is_err());
    }

    /// Remover quem está vendo avisa uma vez só; remover outro de mesmo nome não derruba ninguém.
    #[test]
    fn esquecer_durante_a_sessao() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let host = s.local_addr().unwrap().to_string();
        let (a, eu, outro) = (Chaves::novas().unwrap(), Chaves::novas().unwrap(), Chaves::novas().unwrap());
        let publica = a.publica.clone();
        let p = |c: &Chaves| Pareado { nome: "Notebook".into(), chave: c.publica.clone() };
        let srv = Servidor::novo(s, a, "P".into(), vec![p(&outro), p(&eu)]).unwrap();
        let (tx, ev) = channel();
        let laco = std::thread::spawn({
            let srv = srv.clone();
            move || srv.rodar(|e| tx.send(e).unwrap())
        });
        let espera = || ev.recv_timeout(Duration::from_secs(3)).unwrap();
        let entra = || {
            let e = conectar(&eu, &publica, &host, 1).unwrap();
            e.item(&comecar(VERSAO));
            assert!(matches!(espera(), Evento::Comecou { .. }));
            e
        };
        let e = entra();
        srv.esquecer(&outro.publica);
        e.item(&Item::Tecla(30, true));
        assert_eq!(espera(), Evento::Item(Item::Tecla(30, true)));
        srv.desconectar();
        assert_eq!(espera(), Evento::Acabou);
        // desconectado ainda pode voltar; esquecido, não
        let e = entra();
        srv.esquecer(&eu.publica);
        assert_eq!(espera(), Evento::Acabou);
        e.item(&Item::Tecla(30, true));
        std::thread::sleep(Duration::from_millis(60));
        srv.parar();
        laco.join().unwrap();
        assert!(ev.try_recv().is_err());
    }

    /// Desligar o acesso com alguém vendo encerra a sessão dos dois lados.
    #[test]
    fn parar_com_sessao_aberta() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let host = s.local_addr().unwrap().to_string();
        let (a, eu) = (Chaves::novas().unwrap(), Chaves::novas().unwrap());
        let publica = a.publica.clone();
        let srv = Servidor::novo(s, a, "P".into(), vec![Pareado { nome: "N".into(), chave: eu.publica.clone() }]).unwrap();
        let (tx, ev) = channel();
        let laco = std::thread::spawn({
            let srv = srv.clone();
            move || srv.rodar(|e| tx.send(e).unwrap())
        });
        let e = conectar(&eu, &publica, &host, 1).unwrap();
        e.sock.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
        e.item(&comecar(VERSAO));
        assert!(matches!(ev.recv_timeout(Duration::from_secs(3)).unwrap(), Evento::Comecou { .. }));
        srv.parar();
        laco.join().unwrap();
        assert_eq!(ev.try_iter().collect::<Vec<_>>(), [Evento::Acabou]);
        let (mut b, ate) = ([0; 2048], Instant::now() + Duration::from_secs(2));
        let mut tchau = false;
        while !tchau && Instant::now() < ate {
            if let Ok((n, de)) = e.sock.recv_from(&mut b) {
                tchau = matches!(e.receber(&b[..n], de), Some(Msg::Itens(v)) if v.contains(&Item::Controle(Controle::Adeus)));
            }
        }
        assert!(tchau);
    }

    #[test]
    fn estranho_nao_recebe_resposta() {
        let s = UdpSocket::bind("127.0.0.1:0").unwrap();
        let host = s.local_addr().unwrap();
        let (a, eu) = (Chaves::novas().unwrap(), Chaves::novas().unwrap());
        let publica = a.publica.clone();
        let srv = Servidor::novo(s, a, "P".into(), vec![]).unwrap();
        let laco = std::thread::spawn({
            let srv = srv.clone();
            move || srv.rodar(|e| panic!("{e:?}"))
        });
        srv.abrir_pareamento().unwrap();
        let u = UdpSocket::bind("127.0.0.1:0").unwrap();
        u.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let mut errado = Aperto::parear(&eu, "AAAA-AAAA-AAAA", true, 5).unwrap();
        let mut estranho = Aperto::conectar(&eu, &publica, 6).unwrap();
        for p in [errado.escrever(Tipo::Parear1, b"").unwrap(), estranho.escrever(Tipo::Conectar1, b"").unwrap(), b"\x06\0\0\0\0lixo".to_vec(), vec![]] {
            u.send_to(&p, host).unwrap();
        }
        assert!(u.recv_from(&mut [0; 2048]).is_err());
        srv.parar();
        laco.join().unwrap();
    }
}
