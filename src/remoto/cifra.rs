//! Pareamento por código e sessão cifrada (Noise). Quem não está pareado não recebe resposta.

use super::PACOTE;
use snow::{Builder, HandshakeState, StatelessTransportState};

const CONECTAR: &str = "Noise_IK_25519_AESGCM_SHA256";
const PAREAR: &str = "Noise_XXpsk0_25519_AESGCM_SHA256";
const PROLOGO: &[u8] = b"ilhota-remoto-1";

/// Sem I, O, 0 e 1, que se confundem. 32 símbolos: 5 bits cada.
const ALFABETO: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";
const CODIGO: usize = 12;

/// tipo + sessão + contador.
pub const CABECA: usize = 13;
/// tipo + sessão, nos apertos de mão.
const CABECA_APERTO: usize = 5;
const SELO: usize = 16;
/// O que cabe de conteúdo num pacote de dados.
pub const CONTEUDO: usize = PACOTE - CABECA - SELO;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tipo {
    Conectar1 = 1,
    Conectar2 = 2,
    Parear1 = 3,
    Parear2 = 4,
    Parear3 = 5,
    Dados = 6,
}

/// (tipo, sessão) de um pacote; `None` = não é nosso.
pub fn cabeca(p: &[u8]) -> Option<(Tipo, u32)> {
    let t = match *p.first()? {
        1 => Tipo::Conectar1,
        2 => Tipo::Conectar2,
        3 => Tipo::Parear1,
        4 => Tipo::Parear2,
        5 => Tipo::Parear3,
        6 => Tipo::Dados,
        _ => return None,
    };
    Some((t, u32::from_le_bytes(p.get(1..5)?.try_into().ok()?)))
}

type Res<T> = Result<T, String>;

fn erro(e: snow::Error) -> String {
    format!("cifra: {e}")
}

/// Par de chaves deste PC. A secreta vai para o cofre do sistema.
pub struct Chaves {
    pub secreta: Vec<u8>,
    pub publica: Vec<u8>,
}

impl Chaves {
    pub fn novas() -> Res<Chaves> {
        let k = Builder::new(CONECTAR.parse().map_err(erro)?).generate_keypair().map_err(erro)?;
        Ok(Chaves { secreta: k.private, publica: k.public })
    }
}

/// Número de sessão, imprevisível.
pub fn sorteio() -> Res<u32> {
    Ok(u32::from_le_bytes(Chaves::novas()?.secreta[4..8].try_into().unwrap()))
}

/// Código novo para mostrar no anfitrião, já com os hífens: "K7QF-2MXP-9TWA".
pub fn codigo_novo() -> Res<String> {
    // 256 é múltiplo de 32: o resto não favorece nenhum símbolo
    let b = Chaves::novas()?.secreta;
    let c: Vec<char> = b[1..=CODIGO].iter().map(|x| ALFABETO[*x as usize % 32] as char).collect();
    Ok(c.chunks(4).map(|p| p.iter().collect::<String>()).collect::<Vec<_>>().join("-"))
}

/// O que a pessoa digitou → chave do pareamento. Aceita minúsculas, espaços e hífens.
fn psk(codigo: &str) -> Res<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let c: String = codigo.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
    if c.len() != CODIGO || !c.bytes().all(|b| ALFABETO.contains(&b)) {
        return Err("O código tem 12 letras e números.".into());
    }
    Ok(Sha256::new().chain_update(b"ilhota-parear").chain_update(c).finalize().into())
}

/// Aperto de mão em andamento.
pub struct Aperto {
    h: HandshakeState,
    pub sessao: u32,
}

impl Aperto {
    /// Visitante conectando a um anfitrião já pareado.
    pub fn conectar(eu: &Chaves, anfitriao: &[u8], sessao: u32) -> Res<Aperto> {
        let b = Builder::new(CONECTAR.parse().map_err(erro)?).prologue(PROLOGO).map_err(erro)?;
        let h = b.local_private_key(&eu.secreta).and_then(|b| b.remote_public_key(anfitriao)).and_then(|b| b.build_initiator()).map_err(erro)?;
        Ok(Aperto { h, sessao })
    }

    pub fn atender(eu: &Chaves, sessao: u32) -> Res<Aperto> {
        let b = Builder::new(CONECTAR.parse().map_err(erro)?).prologue(PROLOGO).map_err(erro)?;
        let h = b.local_private_key(&eu.secreta).and_then(|b| b.build_responder()).map_err(erro)?;
        Ok(Aperto { h, sessao })
    }

    /// Pareamento: `visitante` começa a conversa; o anfitrião mostrou o código.
    pub fn parear(eu: &Chaves, codigo: &str, visitante: bool, sessao: u32) -> Res<Aperto> {
        let k = psk(codigo)?;
        let b = Builder::new(PAREAR.parse().map_err(erro)?).prologue(PROLOGO).map_err(erro)?;
        let b = b.local_private_key(&eu.secreta).and_then(|b| b.psk(0, &k)).map_err(erro)?;
        let h = if visitante { b.build_initiator() } else { b.build_responder() }.map_err(erro)?;
        Ok(Aperto { h, sessao })
    }

    pub fn escrever(&mut self, tipo: Tipo, dados: &[u8]) -> Res<Vec<u8>> {
        let mut p = vec![0; PACOTE];
        p[0] = tipo as u8;
        p[1..5].copy_from_slice(&self.sessao.to_le_bytes());
        let n = self.h.write_message(dados, &mut p[CABECA_APERTO..]).map_err(erro)?;
        p.truncate(CABECA_APERTO + n);
        Ok(p)
    }

    /// Erro = pacote falso, código errado ou chave trocada: quem chama só ignora.
    pub fn ler(&mut self, p: &[u8]) -> Res<Vec<u8>> {
        let mut o = vec![0; PACOTE];
        let n = self.h.read_message(p.get(CABECA_APERTO..).ok_or("curto")?, &mut o).map_err(erro)?;
        o.truncate(n);
        Ok(o)
    }

    /// Chave pública do outro lado, depois que ela chegou.
    pub fn outro(&self) -> Option<Vec<u8>> {
        self.h.get_remote_static().map(<[u8]>::to_vec)
    }

    pub fn pronto(&self) -> bool {
        self.h.is_handshake_finished()
    }

    pub fn sessao(self) -> Res<Sessao> {
        Ok(Sessao { id: self.sessao, t: self.h.into_stateless_transport_mode().map_err(erro)?, proximo: 0, janela: Janela::default() })
    }
}

/// Sessão aberta: cada pacote se decifra sozinho, em qualquer ordem.
pub struct Sessao {
    pub id: u32,
    t: StatelessTransportState,
    proximo: u64,
    janela: Janela,
}

impl Sessao {
    /// Cifra `conteudo` em `saida` (reaproveitada entre pacotes).
    pub fn fechar(&mut self, conteudo: &[u8], saida: &mut Vec<u8>) -> Res<()> {
        saida.resize(CABECA + conteudo.len() + SELO, 0);
        saida[0] = Tipo::Dados as u8;
        saida[1..5].copy_from_slice(&self.id.to_le_bytes());
        saida[5..13].copy_from_slice(&self.proximo.to_le_bytes());
        self.t.write_message(self.proximo, conteudo, &mut saida[CABECA..]).map_err(erro)?;
        self.proximo += 1; // nunca repete: é o nonce
        Ok(())
    }

    /// Decifra em `saida`. Falso, repetido ou velho demais dá erro.
    pub fn abrir(&mut self, p: &[u8], saida: &mut Vec<u8>) -> Res<()> {
        let n = u64::from_le_bytes(p.get(5..CABECA).ok_or("curto")?.try_into().unwrap());
        if !self.janela.cabe(n) {
            return Err("repetido".into());
        }
        saida.resize(p.len(), 0);
        let t = self.t.read_message(n, &p[CABECA..], saida).map_err(erro)?;
        saida.truncate(t);
        self.janela.marca(n); // só depois de provar que é verdadeiro
        Ok(())
    }
}

const JANELA: u64 = 1024;

/// Contadores já vistos entre os últimos 1024.
#[derive(Default)]
struct Janela {
    /// Maior visto + 1.
    topo: u64,
    vistos: [u64; (JANELA / 64) as usize],
}

impl Janela {
    fn casa(n: u64) -> (usize, u64) {
        ((n % JANELA / 64) as usize, 1 << (n % 64))
    }

    fn cabe(&self, n: u64) -> bool {
        let (i, b) = Self::casa(n);
        n < u64::MAX && (n >= self.topo || (self.topo - n <= JANELA && self.vistos[i] & b == 0))
    }

    fn marca(&mut self, n: u64) {
        if n >= self.topo {
            // limpa o que o salto deixou para trás
            for k in self.topo.max((n + 1).saturating_sub(JANELA))..=n {
                let (i, b) = Self::casa(k);
                self.vistos[i] &= !b;
            }
            self.topo = n + 1;
        }
        let (i, b) = Self::casa(n);
        self.vistos[i] |= b;
    }
}

#[cfg(test)]
pub(crate) mod testes {
    use super::*;

    /// Duas pontas conectadas, sem rede.
    pub fn par() -> (Sessao, Sessao) {
        let (v, a) = (Chaves::novas().unwrap(), Chaves::novas().unwrap());
        let mut hv = Aperto::conectar(&v, &a.publica, 7).unwrap();
        let mut ha = Aperto::atender(&a, 7).unwrap();
        ha.ler(&hv.escrever(Tipo::Conectar1, b"").unwrap()).unwrap();
        assert_eq!(ha.outro().unwrap(), v.publica);
        hv.ler(&ha.escrever(Tipo::Conectar2, b"").unwrap()).unwrap();
        (hv.sessao().unwrap(), ha.sessao().unwrap())
    }

    #[test]
    fn parear_troca_as_chaves_e_codigo_errado_falha() {
        let (v, a) = (Chaves::novas().unwrap(), Chaves::novas().unwrap());
        let cod = codigo_novo().unwrap();
        assert_eq!(cod.len(), 14);
        let mut hv = Aperto::parear(&v, &cod.to_lowercase().replace('-', " "), true, 1).unwrap();
        let mut ha = Aperto::parear(&a, &cod, false, 1).unwrap();
        ha.ler(&hv.escrever(Tipo::Parear1, b"").unwrap()).unwrap();
        hv.ler(&ha.escrever(Tipo::Parear2, b"PC").unwrap()).unwrap();
        ha.ler(&hv.escrever(Tipo::Parear3, b"notebook").unwrap()).unwrap();
        assert!(hv.pronto() && ha.pronto());
        assert_eq!((hv.outro().unwrap(), ha.outro().unwrap()), (a.publica.clone(), v.publica.clone()));

        let mut errado = Aperto::parear(&v, &codigo_novo().unwrap(), true, 2).unwrap();
        let mut ha = Aperto::parear(&a, &cod, false, 2).unwrap();
        assert!(ha.ler(&errado.escrever(Tipo::Parear1, b"").unwrap()).is_err());
        assert!(psk("curto").is_err());
    }

    #[test]
    fn anfitriao_trocado_nao_entende() {
        let (v, a, falso) = (Chaves::novas().unwrap(), Chaves::novas().unwrap(), Chaves::novas().unwrap());
        let mut hv = Aperto::conectar(&v, &a.publica, 1).unwrap();
        assert!(Aperto::atender(&falso, 1).unwrap().ler(&hv.escrever(Tipo::Conectar1, b"").unwrap()).is_err());
    }

    #[test]
    fn fora_de_ordem_abre_repetido_e_mexido_nao() {
        let (mut v, mut a) = par();
        let (mut p1, mut p2, mut o) = (vec![], vec![], vec![]);
        v.fechar(b"um", &mut p1).unwrap();
        v.fechar(b"dois", &mut p2).unwrap();
        a.abrir(&p2, &mut o).unwrap();
        assert_eq!(o, b"dois");
        a.abrir(&p1, &mut o).unwrap();
        assert_eq!(o, b"um");
        assert!(a.abrir(&p1, &mut o).is_err(), "repetido");
        v.fechar(b"tres", &mut p1).unwrap();
        p1[CABECA] ^= 1;
        assert!(a.abrir(&p1, &mut o).is_err(), "mexido");
        p1[CABECA] ^= 1;
        assert!(a.abrir(&p1, &mut o).is_ok(), "o falso não gasta o contador");
        assert!(a.abrir(b"\x06abc", &mut o).is_err());
        // o mesmo pacote não volta como se fosse do outro lado
        assert!(v.abrir(&p2, &mut o).is_err());
    }

    #[test]
    fn janela_anda_e_esquece_os_velhos() {
        let mut j = Janela::default();
        for n in [0, 5, 3, 2000] {
            assert!(j.cabe(n), "{n}");
            j.marca(n);
        }
        assert!(!j.cabe(3) && !j.cabe(2000) && !j.cabe(900));
        assert!(j.cabe(1500) && j.cabe(977) && j.cabe(2001) && !j.cabe(976));
    }
}
