//! Confete da ilha: um estouro curto de partículas coloridas que sai do centro
//! e cai com a gravidade. Puro e determinístico (semente fixa): a posição é só
//! função do tempo, então não guarda estado e some sozinho depois de `DURACAO`.

/// Quanto o confete dura, em segundos.
pub const DURACAO: f32 = 1.5;
/// Quantas partículas.
pub const N: usize = 36;
/// Gravidade em px lógicos/s².
const GRAVIDADE: f32 = 380.0;
const CORES: [[f32; 3]; 6] = [[1.0, 0.82, 0.3], [1.0, 0.45, 0.6], [0.45, 0.86, 1.0], [0.5, 0.95, 0.6], [0.75, 0.6, 1.0], [1.0, 0.6, 0.3]];

pub struct Particula {
    /// Deslocamento a partir do centro da ilha (px lógicos).
    pub x: f32,
    pub y: f32,
    /// 1 = inteira, some até 0 no fim.
    pub alfa: f32,
    pub cor: [f32; 3],
    /// Lado do quadradinho (px lógicos).
    pub tam: f32,
}

/// Número pseudo-aleatório fixo de 0..1 para a partícula `i` e o "canal" `k`.
fn ruido(i: usize, k: u32) -> f32 {
    let mut x = (i as u32 + 1).wrapping_mul(0x9E37_79B9) ^ k.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

/// Ângulo e velocidade de lançamento da partícula `i`.
fn lancamento(i: usize) -> (f32, f32) {
    (std::f32::consts::TAU * (i as f32 + ruido(i, 1) * 0.8) / N as f32, 110.0 + ruido(i, 2) * 150.0)
}

/// Partícula `i` no instante `t` (s); `None` depois de `DURACAO`.
pub fn particula(i: usize, t: f32) -> Option<Particula> {
    if !(0.0..DURACAO).contains(&t) {
        return None;
    }
    let (ang, vel) = lancamento(i);
    Some(Particula {
        x: ang.cos() * vel * t,
        y: ang.sin() * vel * t - 60.0 * t + 0.5 * GRAVIDADE * t * t,
        alfa: ((DURACAO - t) / (DURACAO * 0.4)).min(1.0),
        cor: CORES[i % CORES.len()],
        tam: 2.5 + ruido(i, 3) * 2.5,
    })
}

/// Todas as partículas vivas em `t`.
pub fn todas(t: f32) -> impl Iterator<Item = Particula> {
    (0..N).filter_map(move |i| particula(i, t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posicao_e_deterministica_e_segue_a_fisica() {
        let (ang, vel) = lancamento(3);
        let t = 0.5;
        let p = particula(3, t).unwrap();
        assert_eq!(particula(3, t).map(|q| (q.x, q.y)), Some((p.x, p.y)));
        assert!((p.x - ang.cos() * vel * t).abs() < 1e-3);
        assert!((p.y - (ang.sin() * vel * t - 60.0 * t + 0.5 * GRAVIDADE * t * t)).abs() < 1e-3);
        let p0 = particula(3, 0.0).unwrap();
        assert_eq!((p0.x, p0.y), (0.0, 0.0));
    }

    #[test]
    fn some_depois_da_duracao() {
        assert_eq!(todas(0.5).count(), N);
        assert_eq!(todas(DURACAO - 0.01).count(), N);
        assert_eq!(todas(DURACAO).count(), 0);
        assert_eq!(todas(-0.1).count(), 0);
        assert!(particula(0, DURACAO - 0.01).unwrap().alfa < 0.05);
    }
}
