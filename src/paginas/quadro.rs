//! Modelo puro da página de desenho: formas, câmera, hit-test, ligações de seta e desfazer.
//! Coordenadas das formas são do "mundo"; a tela só aparece na `Camera`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub type Ponto = (f32, f32);
/// Dois cantos. Em `caixa` e `caixa_sel` vêm como (mínimo, máximo).
pub type Caixa = (Ponto, Ponto);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Figura {
    #[default]
    Retangulo,
    Elipse,
    Losango,
    Linha,
    Seta,
    Caneta,
    Texto,
    Nota,
    /// Arquivo de imagem em `Forma::arquivo`; `pontos` como nas figuras de caixa.
    Imagem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Traco {
    #[default]
    Continuo,
    Tracejado,
    Pontilhado,
}

/// `pontos`: figuras de caixa e Texto = [canto, canto oposto]; Linha/Seta = [a, b]; Caneta = todos.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)] // campo ausente vem do `Default` abaixo
pub struct Forma {
    pub id: u64,
    pub figura: Figura,
    pub pontos: Vec<Ponto>,
    /// 0xRRGGBB
    pub cor: u32,
    pub fundo: Option<u32>,
    pub espessura: f32,
    pub texto: String,
    /// Só em `Imagem`: nome do arquivo (sem caminho) na pasta de imagens da página.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub arquivo: String,
    /// Traço "à mão".
    pub rabisco: bool,
    pub arredondado: bool,
    pub traco: Traco,
    pub opacidade: f32,
    /// Forma presa na primeira ponta (Linha/Seta).
    pub liga_a: Option<u64>,
    /// Forma presa na última ponta.
    pub liga_b: Option<u64>,
    /// Formas com o mesmo número se selecionam e se movem juntas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grupo: Option<u64>,
    /// Giro em radianos em torno do centro (positivo = horário na tela). Só nas formas de
    /// caixa: Linha, Seta e Caneta giram os próprios pontos.
    #[serde(skip_serializing_if = "sem_angulo")]
    pub angulo: f32,
}

fn sem_angulo(a: &f32) -> bool {
    *a == 0.0
}

impl Default for Forma {
    fn default() -> Self {
        Forma {
            id: 0,
            figura: Figura::Retangulo,
            pontos: Vec::new(),
            cor: 0x1E1E1E,
            fundo: None,
            espessura: 2.0,
            texto: String::new(),
            arquivo: String::new(),
            rabisco: true,
            arredondado: true,
            traco: Traco::Continuo,
            opacidade: 1.0,
            liga_a: None,
            liga_b: None,
            grupo: None,
            angulo: 0.0,
        }
    }
}

/// O JSON pode vir de fora: só um nome simples (nada de caminho, `..` ou `:`) e de imagem.
pub fn nome_de_imagem_ok(nome: &str) -> bool {
    let simples = nome.len() <= 80 && nome.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let Some((base, ext)) = nome.rsplit_once('.') else { return false };
    // `CON.png`, `COM1.png`... são aparelhos no Windows
    let aparelho = ["con", "prn", "aux", "nul"].iter().any(|d| base.eq_ignore_ascii_case(d))
        || (base.len() == 4 && base.is_char_boundary(3) && ["com", "lpt"].iter().any(|d| base[..3].eq_ignore_ascii_case(d)));
    simples && !base.is_empty() && !nome.starts_with('.') && !nome.contains("..") && !aparelho && e_extensao_de_imagem(ext)
}

pub fn e_extensao_de_imagem(ext: &str) -> bool {
    ["png", "jpg", "jpeg", "bmp", "gif"].iter().any(|e| ext.eq_ignore_ascii_case(e))
}

pub const ZOOM_MIN: f32 = 0.1;
pub const ZOOM_MAX: f32 = 30.0;
/// Distância entre a ponta presa e a borda da forma.
const FOLGA: f32 = 4.0;
/// A que distância da borda uma ponta solta ainda se prende.
const ALCANCE: f32 = 10.0;
/// A caneta ignora pontos mais perto que isto do anterior.
const PASSO_CANETA: f32 = 1.5;
/// Memória aproximada do desfazer (de 10 a 200 passos), como no editor de texto.
const LIMITE_BYTES: usize = 16 * 1024 * 1024;
/// Começo do texto de formas na área de transferência.
pub const MARCA: &str = "ilhota-formas:";
/// Teto do que se copia e se cola.
const COLAR_BYTES: usize = 8 * 1024 * 1024;
const COLAR_FORMAS: usize = 5000;
/// Teto, em caracteres, do texto que vem de fora: o layout de um texto enorme travaria.
pub const TEXTO_COLADO: usize = 20_000;

impl Figura {
    fn e_linha(self) -> bool {
        matches!(self, Figura::Linha | Figura::Seta)
    }

    /// Forma de caixa: aceita texto dentro e ponta de seta presa.
    fn e_caixa(self) -> bool {
        !self.e_linha() && self != Figura::Caneta
    }
}

/// `origem` é o ponto do mundo no canto da área de desenho. "Tela" são unidades lógicas
/// a partir desse canto: quem desenha soma o canto e aplica a escala do monitor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub origem: Ponto,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { origem: (0.0, 0.0), zoom: 1.0 }
    }
}

impl Camera {
    pub fn tela(&self, p: Ponto) -> Ponto {
        ((p.0 - self.origem.0) * self.zoom, (p.1 - self.origem.1) * self.zoom)
    }

    pub fn mundo(&self, p: Ponto) -> Ponto {
        (p.0 / self.zoom + self.origem.0, p.1 / self.zoom + self.origem.1)
    }

    /// Multiplica o zoom mantendo parado o que está sob `p` (ponto de tela).
    pub fn zoom_em(&mut self, p: Ponto, fator: f32) {
        if !fator.is_finite() {
            return;
        }
        let fixo = self.mundo(p);
        self.zoom = (self.zoom * fator).clamp(ZOOM_MIN, ZOOM_MAX);
        self.origem = (fixo.0 - p.0 / self.zoom, fixo.1 - p.1 / self.zoom);
    }
}

/// Retângulo que envolve os pontos da forma, como (mínimo, máximo).
pub fn caixa(f: &Forma) -> Caixa {
    envolver(f.pontos.iter().copied()).unwrap_or_default()
}

fn envolver(pontos: impl Iterator<Item = Ponto>) -> Option<Caixa> {
    pontos.fold(None, |c, p| {
        let (a, b) = c.unwrap_or((p, p));
        Some(((a.0.min(p.0), a.1.min(p.1)), (b.0.max(p.0), b.1.max(p.1))))
    })
}

fn centro(f: &Forma) -> Ponto {
    let (a, b) = caixa(f);
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
}

/// O giro que vale para a forma.
pub fn angulo_de(f: &Forma) -> f32 {
    if f.figura.e_caixa() && f.angulo.is_finite() { f.angulo } else { 0.0 }
}

/// `p` girado de `angulo` em torno de `c`.
pub fn girar(p: Ponto, c: Ponto, angulo: f32) -> Ponto {
    let (s, co) = angulo.sin_cos();
    let (x, y) = (p.0 - c.0, p.1 - c.1);
    (c.0 + x * co - y * s, c.1 + x * s + y * co)
}

/// Em [-PI, PI); o quase zero vira zero (e não vai para o JSON).
fn normalizar(a: f32) -> f32 {
    use std::f32::consts::{PI, TAU};
    let a = (a + PI).rem_euclid(TAU) - PI;
    if a.abs() < 1e-4 { 0.0 } else { a }
}

/// Caixa alinhada aos eixos em volta da forma como ela aparece (girada).
pub fn caixa_girada(f: &Forma) -> Caixa {
    let (a, b) = caixa(f);
    let angulo = angulo_de(f);
    if angulo == 0.0 {
        return (a, b);
    }
    let c = centro(f);
    let (hx, hy) = ((b.0 - a.0) / 2.0, (b.1 - a.1) / 2.0);
    let (s, co) = angulo.sin_cos();
    let (s, co) = (s.abs(), co.abs());
    let (x, y) = match f.figura {
        Figura::Elipse => ((hx * co).hypot(hy * s), (hx * s).hypot(hy * co)),
        Figura::Losango => ((hx * co).max(hy * s), (hx * s).max(hy * co)),
        Figura::Retangulo | Figura::Linha | Figura::Seta | Figura::Caneta | Figura::Texto | Figura::Nota | Figura::Imagem => {
            (hx * co + hy * s, hx * s + hy * co)
        }
    };
    ((c.0 - x, c.1 - y), (c.0 + x, c.1 + y))
}

fn distancia(a: Ponto, b: Ponto) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

fn entre(a: Ponto, b: Ponto, t: f32) -> Ponto {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn distancia_ao_segmento(p: Ponto, a: Ponto, b: Ponto) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let c = dx * dx + dy * dy;
    let t = if c > 0.0 { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / c).clamp(0.0, 1.0) } else { 0.0 };
    distancia(p, entre(a, b, t))
}

fn distancia_ao_contorno(f: &Forma, p: Ponto) -> f32 {
    let mut menor = f32::INFINITY;
    for (v, fechado) in contorno(f, 1.0) {
        if let [unico] = v[..] {
            menor = menor.min(distancia(p, unico));
        }
        let volta = fechado.then(|| (v[v.len() - 1], v[0]));
        for (a, b) in v.windows(2).map(|w| (w[0], w[1])).chain(volta) {
            menor = menor.min(distancia_ao_segmento(p, a, b));
        }
    }
    menor
}

/// `p` está na área de uma forma de caixa (cantos arredondados não contam).
fn dentro(f: &Forma, p: Ponto) -> bool {
    let (a, b) = caixa(f);
    // no referencial da forma, sem o giro
    let p = girar(p, centro(f), -angulo_de(f));
    if !f.figura.e_caixa() || p.0 < a.0 || p.0 > b.0 || p.1 < a.1 || p.1 > b.1 {
        return false;
    }
    let c = centro(f);
    let x = (p.0 - c.0).abs() / ((b.0 - a.0) / 2.0).max(f32::EPSILON);
    let y = (p.1 - c.1).abs() / ((b.1 - a.1) / 2.0).max(f32::EPSILON);
    match f.figura {
        Figura::Elipse => x * x + y * y <= 1.0,
        Figura::Losango => x + y <= 1.0,
        _ => true,
    }
}

/// Ponto da borda de `f` (mais a folga) no rumo de `alvo`, partindo do centro.
fn na_borda(f: &Forma, alvo: Ponto) -> Ponto {
    let (a, b) = caixa(f);
    let c = centro(f);
    let (hx, hy) = ((b.0 - a.0) / 2.0, (b.1 - a.1) / 2.0);
    let angulo = angulo_de(f);
    let alvo = girar(alvo, c, -angulo);
    let (dx, dy) = (alvo.0 - c.0, alvo.1 - c.1);
    let d = dx.hypot(dy);
    if hx <= 0.0 || hy <= 0.0 || d <= 0.0 {
        return c;
    }
    let (x, y) = (dx.abs() / hx, dy.abs() / hy);
    let t = 1.0
        / match f.figura {
            Figura::Elipse => x.hypot(y),
            Figura::Losango => x + y,
            _ => x.max(y),
        };
    let t = t + FOLGA / d;
    girar((c.0 + dx * t, c.1 + dy * t), c, angulo)
}

/// Troca cada quina por uma curva.
fn arredondar(v: &[Ponto], raio: f32) -> Vec<Ponto> {
    let n = v.len();
    let mut r = Vec::with_capacity(n * 7);
    for i in 0..n {
        let (antes, quina, depois) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
        let recuo = |p: Ponto| {
            let l = distancia(quina, p);
            if l > 0.0 { entre(quina, p, raio.min(l / 2.0) / l) } else { quina }
        };
        let (de, ate) = (recuo(antes), recuo(depois));
        for k in 0..=6 {
            let t = k as f32 / 6.0;
            r.push(entre(entre(de, quina, t), entre(quina, ate, t), t));
        }
    }
    r
}

/// A forma como polilinhas limpas, em coordenadas do mundo e já girada: `(pontos, fechado)`. `zoom` só
/// decide quantos pontos a elipse tem. Texto não tem contorno. O traço à mão é à parte
/// (`rabisco`).
pub fn contorno(f: &Forma, zoom: f32) -> Vec<(Vec<Ponto>, bool)> {
    let mut v = contorno_sem_giro(f, zoom);
    let angulo = angulo_de(f);
    if angulo != 0.0 {
        let c = centro(f);
        for p in v.iter_mut().flat_map(|(pontos, _)| pontos) {
            *p = girar(*p, c, angulo);
        }
    }
    v
}

fn contorno_sem_giro(f: &Forma, zoom: f32) -> Vec<(Vec<Ponto>, bool)> {
    let (Some(&p0), Some(&pn)) = (f.pontos.first(), f.pontos.last()) else { return Vec::new() };
    let (a, b) = caixa(f);
    let (w, h) = (b.0 - a.0, b.1 - a.1);
    let c = centro(f);
    let poligono = |v: Vec<Ponto>| {
        let v = if f.arredondado { arredondar(&v, (w.min(h) * 0.15).min(24.0)) } else { v };
        vec![(v, true)]
    };
    match f.figura {
        Figura::Retangulo | Figura::Nota => poligono(vec![a, (b.0, a.1), b, (a.0, b.1)]),
        Figura::Losango => poligono(vec![(c.0, a.1), (b.0, c.1), (c.0, b.1), (a.0, c.1)]),
        Figura::Elipse => {
            let n = ((std::f32::consts::PI * (w + h) / 2.0 * zoom / 6.0) as usize).clamp(24, 256);
            let ponto = |i| {
                let (s, co) = (std::f32::consts::TAU * i as f32 / n as f32).sin_cos();
                (c.0 + co * w / 2.0, c.1 + s * h / 2.0)
            };
            vec![((0..n).map(ponto).collect(), true)]
        }
        Figura::Linha => vec![(vec![p0, pn], false)],
        Figura::Seta => {
            let mut v = vec![(vec![p0, pn], false)];
            let l = distancia(p0, pn);
            if l > 0.0 {
                let cabeca = (16.0 + f.espessura * 2.0).min(l / 2.0);
                let rumo = (p0.1 - pn.1).atan2(p0.0 - pn.0);
                let asa = |giro: f32| {
                    let (s, co) = (rumo + giro).sin_cos();
                    (pn.0 + co * cabeca, pn.1 + s * cabeca)
                };
                v.push((vec![asa(0.45), pn, asa(-0.45)], false));
            }
            v
        }
        Figura::Caneta => vec![(f.pontos.clone(), false)],
        Figura::Texto => Vec::new(),
        Figura::Imagem => vec![(vec![a, (b.0, a.1), b, (a.0, b.1)], true)],
    }
}

/// Traço "à mão": reamostra a polilinha e a entorta um pouco. A mesma `semente` (use o id)
/// dá o mesmo traço, que acompanha a forma ao movê-la. Para um contorno fechado, repita o
/// primeiro ponto no fim. A caneta já é à mão: não passa por aqui.
pub fn rabisco(pontos: &[Ponto], semente: u64) -> Vec<Ponto> {
    if pontos.len() < 2 {
        return pontos.to_vec();
    }
    // quatro fases tiradas da semente (splitmix64)
    let mut s = semente;
    let fase: [f32; 4] = std::array::from_fn(|_| {
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let z = (s ^ (s >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 40) as f32 / (1u64 << 24) as f32 * std::f32::consts::TAU
    });
    // o desvio depende só do comprimento já andado, não de quantos pontos vieram
    let torto = |p: Ponto, t: f32| {
        let onda = |i: usize| (t * 0.083 + fase[i]).sin() + 0.5 * (t * 0.21 + fase[i + 1]).sin();
        (p.0 + onda(0), p.1 + onda(2))
    };
    let mut r = Vec::new();
    let mut t = 0.0;
    for w in pontos.windows(2) {
        let l = distancia(w[0], w[1]);
        // teto por trecho: coordenada absurda num arquivo não trava o desenho
        let n = ((l / 8.0).ceil() as usize).clamp(1, 512);
        for i in 0..n {
            let f = i as f32 / n as f32;
            r.push(torto(entre(w[0], w[1], f), t + l * f));
        }
        t += l;
    }
    r.push(torto(pontos[pontos.len() - 1], t));
    r
}

/// Fecha a proporção de `para` com a de `de` (Shift no redimensionar): vale a maior escala.
fn proporcional(de: Caixa, para: Caixa) -> Caixa {
    let (lx, ly) = (de.1 .0 - de.0 .0, de.1 .1 - de.0 .1);
    let (nx, ny) = (para.1 .0 - para.0 .0, para.1 .1 - para.0 .1);
    let escala = |antes: f32, depois: f32| if antes.abs() < 1e-3 { 0.0 } else { (depois / antes).abs() };
    let k = escala(lx, nx).max(escala(ly, ny));
    if k == 0.0 {
        return para;
    }
    (para.0, (para.0 .0 + lx.abs() * k * nx.signum(), para.0 .1 + ly.abs() * k * ny.signum()))
}

/// Arrasto da alça `alca` (0 NO, 1 N, 2 NE, 3 L, 4 SE, 5 S, 6 SO, 7 O) da `caixa` (mínimo,
/// máximo) por `delta`: os `(de, para)` de `redimensionar_sel`, cada um (canto fixo, canto da alça).
pub fn arrasto_alca(alca: u8, caixa: Caixa, delta: Ponto) -> (Caixa, Caixa) {
    // o lado que a alça puxa em cada eixo: -1 o mínimo, 1 o máximo, 0 nenhum
    const LADOS: [(i8, i8); 8] = [(-1, -1), (0, -1), (1, -1), (1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0)];
    let (lx, ly) = LADOS[usize::from(alca % 8)];
    // (fixo, alça antes, alça depois)
    let eixo = |lado: i8, min: f32, max: f32, d: f32| match lado {
        -1 => (max, min, min + d),
        1 => (min, max, max + d),
        _ => (min, max, max),
    };
    let x = eixo(lx, caixa.0 .0, caixa.1 .0, delta.0);
    let y = eixo(ly, caixa.0 .1, caixa.1 .1, delta.1);
    (((x.0, y.0), (x.1, y.1)), ((x.0, y.0), (x.2, y.2)))
}

/// Leva `b` para o múltiplo de 15 graus mais perto, visto de `a`, sem mudar o comprimento.
fn travar_angulo(a: Ponto, b: Ponto) -> Ponto {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let passo = std::f32::consts::PI / 12.0;
    let (s, c) = ((dy.atan2(dx) / passo).round() * passo).sin_cos();
    let l = dx.hypot(dy);
    (a.0 + l * c, a.1 + l * s)
}

/// As formas como texto, para a área de transferência. `None`: nada, ou grande demais
/// para colar de volta (aí não se pode recortar).
pub fn para_texto(formas: &[Forma]) -> Option<String> {
    if formas.is_empty() || formas.len() > COLAR_FORMAS {
        return None;
    }
    let t = format!("{MARCA}{}", serde_json::to_string(formas).ok()?);
    (t.len() <= COLAR_BYTES).then_some(t)
}

/// O contrário de `para_texto`. O texto vem de fora: o que não serve é recusado.
pub fn de_texto(t: &str) -> Option<Vec<Forma>> {
    let json = t.trim_start().strip_prefix(MARCA).filter(|j| j.len() <= COLAR_BYTES)?;
    let mut v: Vec<Forma> = serde_json::from_str(json).ok()?;
    // coordenada absurda (ou infinita) estraga a câmera e o desenho
    v.retain(|f| !f.pontos.is_empty() && f.pontos.iter().all(|p| p.0.abs() <= 1e7 && p.1.abs() <= 1e7));
    for f in &mut v {
        f.espessura = f.espessura.clamp(0.5, 32.0);
        f.opacidade = f.opacidade.clamp(0.0, 1.0);
        if !f.angulo.is_finite() {
            f.angulo = 0.0;
        }
        if let Some((i, _)) = f.texto.char_indices().nth(TEXTO_COLADO) {
            f.texto.truncate(i);
        }
    }
    (!v.is_empty() && v.len() <= COLAR_FORMAS).then_some(v)
}

pub struct Quadro {
    /// A última é a de cima.
    pub formas: Vec<Forma>,
    pub sel: Vec<u64>,
    passado: Vec<Vec<Forma>>,
    futuro: Vec<Vec<Forma>>,
    /// As formas como estavam no começo do gesto em andamento.
    antes: Option<Vec<Forma>>,
}

impl Quadro {
    pub fn novo(mut formas: Vec<Forma>) -> Quadro {
        let ids: Vec<u64> = formas.iter().map(|f| f.id).collect();
        for f in &mut formas {
            f.liga_a = f.liga_a.filter(|id| ids.contains(id));
            f.liga_b = f.liga_b.filter(|id| ids.contains(id));
        }
        Quadro { formas, sel: Vec::new(), passado: Vec::new(), futuro: Vec::new(), antes: None }
    }

    /// Começo de um gesto (botão ou tecla apertada): tudo até `terminar` é um passo só.
    pub fn comecar(&mut self) {
        if self.antes.is_none() {
            self.antes = Some(self.formas.clone());
        }
    }

    /// Fim do gesto; se nada mudou, não gasta o histórico.
    pub fn terminar(&mut self) {
        let Some(antes) = self.antes.take().filter(|a| *a != self.formas) else { return };
        let tamanho: usize = antes.iter().map(|f| size_of::<Forma>() + f.pontos.len() * size_of::<Ponto>() + f.texto.len()).sum();
        let teto = (LIMITE_BYTES / tamanho.max(1)).clamp(10, 200);
        self.passado.drain(..(self.passado.len() + 1).saturating_sub(teto));
        self.passado.push(antes);
        self.futuro.clear();
    }

    /// Põe por cima uma cópia do modelo com um id novo.
    pub fn criar(&mut self, modelo: &Forma) -> u64 {
        let id = self.formas.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        self.formas.push(Forma { id, ..modelo.clone() });
        id
    }

    fn forma_mut(&mut self, id: u64) -> Option<&mut Forma> {
        self.formas.iter_mut().find(|f| f.id == id)
    }

    /// Arrasto de criação de `a` (onde apertou) até `b`. Shift: lados iguais nas formas de
    /// caixa, ângulo de 15 em 15 graus em linha e seta.
    pub fn esticar(&mut self, id: u64, a: Ponto, mut b: Ponto, shift: bool) {
        let Some(f) = self.forma_mut(id) else { return };
        if f.figura == Figura::Caneta {
            return;
        }
        if shift {
            b = if f.figura.e_linha() {
                travar_angulo(a, b)
            } else {
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let l = dx.abs().max(dy.abs());
                (a.0 + l * dx.signum(), a.1 + l * dy.signum())
            };
        }
        f.pontos = vec![a, b];
        self.religar();
    }

    /// Dá ao Texto `id` o tamanho `w` x `h` (da caixa sem giro) mantendo o meio do topo parado
    /// no mundo, mesmo girado.
    pub fn medir_texto_forma(&mut self, id: u64, w: f32, h: f32) {
        let Some(f) = self.forma_mut(id) else { return };
        let ((a, b), angulo) = (caixa(f), angulo_de(f));
        let meio = (a.0 + b.0) / 2.0;
        let fixo = girar((meio, a.1), centro(f), angulo);
        f.pontos = vec![(meio - w / 2.0, a.1), (meio + w / 2.0, a.1 + h)];
        let agora = girar((meio, a.1), centro(f), angulo);
        for p in &mut f.pontos {
            *p = (p.0 + fixo.0 - agora.0, p.1 + fixo.1 - agora.1);
        }
        self.religar();
    }

    /// Arrasta uma ponta de linha ou seta (`qual`: 0 a primeira, 1 a última), soltando a ligação
    /// dela. Shift: ângulo de 15 em 15 graus em relação à outra ponta.
    pub fn mover_ponta(&mut self, id: u64, qual: u8, mut p: Ponto, shift: bool) {
        let Some(f) = self.forma_mut(id).filter(|f| f.figura.e_linha() && f.pontos.len() > 1) else { return };
        let ultimo = f.pontos.len() - 1;
        let (esta, outra) = if qual == 0 { (0, ultimo) } else { (ultimo, 0) };
        if shift {
            p = travar_angulo(f.pontos[outra], p);
        }
        if qual == 0 {
            f.liga_a = None;
        } else {
            f.liga_b = None;
        }
        f.pontos[esta] = p;
        self.religar();
    }

    /// Ponto novo no traço da caneta.
    pub fn acrescentar_ponto(&mut self, id: u64, p: Ponto) {
        let Some(f) = self.forma_mut(id) else { return };
        if f.pontos.last().is_none_or(|&u| distancia(u, p) >= PASSO_CANETA) {
            f.pontos.push(p);
        }
    }

    /// A forma de cima sob `p`. `tol` em unidades do mundo (pixels divididos pelo zoom).
    /// Sem fundo, só perto do traço; com fundo, texto e nota, também por dentro.
    pub fn em(&self, p: Ponto, tol: f32) -> Option<u64> {
        self.formas
            .iter()
            .rev()
            .find(|f| {
                let cheia = f.fundo.is_some() || matches!(f.figura, Figura::Texto | Figura::Nota | Figura::Imagem);
                (cheia && dentro(f, p)) || distancia_ao_contorno(f, p) <= tol + f.espessura / 2.0
            })
            .map(|f| f.id)
    }

    /// A forma de caixa de cima que contém `p` (ou passa a `tol` dele), com ou sem fundo:
    /// para escrever dentro dela e para prender setas.
    pub fn sobre(&self, p: Ponto, tol: f32) -> Option<u64> {
        let serve = |f: &&Forma| f.figura.e_caixa() && (dentro(f, p) || distancia_ao_contorno(f, p) <= tol);
        self.formas.iter().rev().find(serve).map(|f| f.id)
    }

    /// Imagem não tem texto dentro.
    pub fn e_imagem(&self, id: u64) -> bool {
        self.formas.iter().any(|f| f.id == id && f.figura == Figura::Imagem)
    }

    /// Laço: seleciona o que está inteiro dentro do retângulo de cantos `a` e `b`.
    pub fn marcar_area(&mut self, a: Ponto, b: Ponto) {
        let (min, max) = ((a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1)));
        let cabe = |f: &&Forma| {
            let (de, ate) = caixa_girada(f);
            !f.pontos.is_empty() && de.0 >= min.0 && de.1 >= min.1 && ate.0 <= max.0 && ate.1 <= max.1
        };
        self.sel = self.formas.iter().filter(cabe).map(|f| f.id).collect();
        self.completar_grupos();
    }

    /// As formas do grupo de `id` (sem grupo, só ela).
    pub fn membros(&self, id: u64) -> Vec<u64> {
        match self.formas.iter().find(|f| f.id == id).and_then(|f| f.grupo) {
            Some(g) => self.formas.iter().filter(|f| f.grupo == Some(g)).map(|f| f.id).collect(),
            None => vec![id],
        }
    }

    /// Completa a seleção com o resto dos grupos dela.
    pub fn completar_grupos(&mut self) {
        let grupos: Vec<u64> = self.formas.iter().filter(|f| self.sel.contains(&f.id)).filter_map(|f| f.grupo).collect();
        for f in &self.formas {
            if f.grupo.is_some_and(|g| grupos.contains(&g)) && !self.sel.contains(&f.id) {
                self.sel.push(f.id);
            }
        }
    }

    fn novo_grupo(&self) -> u64 {
        self.formas.iter().filter_map(|f| f.grupo).max().unwrap_or(0).saturating_add(1)
    }

    /// Há duas ou mais selecionadas que ainda não são um grupo só.
    pub fn pode_agrupar(&self) -> bool {
        let mut grupos = self.formas.iter().filter(|f| self.sel.contains(&f.id)).map(|f| f.grupo);
        let primeiro = grupos.next().flatten();
        self.sel.len() > 1 && (primeiro.is_none() || grupos.any(|g| g != primeiro))
    }

    pub fn agrupar(&mut self) {
        if !self.pode_agrupar() {
            return;
        }
        let g = self.novo_grupo();
        for f in self.formas.iter_mut().filter(|f| self.sel.contains(&f.id)) {
            f.grupo = Some(g);
        }
    }

    pub fn desagrupar(&mut self) {
        for f in self.formas.iter_mut().filter(|f| self.sel.contains(&f.id)) {
            f.grupo = None;
        }
    }

    /// As selecionadas, na ordem das camadas.
    pub fn copia_sel(&self) -> Vec<Forma> {
        self.formas.iter().filter(|f| self.sel.contains(&f.id)).cloned().collect()
    }

    /// Põe `formas` por cima, deslocadas de `d`, e as seleciona. Ids e grupos são novos;
    /// ligação de seta só vale entre as que vieram juntas.
    pub fn inserir(&mut self, formas: Vec<Forma>, d: Ponto) {
        if formas.is_empty() {
            return;
        }
        let primeiro = self.formas.iter().map(|f| f.id).max().unwrap_or(0) + 1;
        let ids: HashMap<u64, u64> = formas.iter().zip(primeiro..).filter(|(f, _)| f.figura.e_caixa()).map(|(f, id)| (f.id, id)).collect();
        let mut proximo = self.novo_grupo();
        let mut grupos = HashMap::new();
        self.sel.clear();
        for (mut f, id) in formas.into_iter().zip(primeiro..) {
            f.id = id;
            f.liga_a = f.liga_a.and_then(|a| ids.get(&a).copied());
            f.liga_b = f.liga_b.and_then(|b| ids.get(&b).copied());
            f.grupo = f.grupo.map(|g| {
                *grupos.entry(g).or_insert_with(|| {
                    proximo += 1;
                    proximo - 1
                })
            });
            for p in &mut f.pontos {
                *p = (p.0 + d.0, p.1 + d.1);
            }
            self.sel.push(id);
            self.formas.push(f);
        }
        self.religar();
    }

    pub fn duplicar_sel(&mut self) {
        self.inserir(self.copia_sel(), (10.0, 10.0));
    }

    /// A seleção em blocos que andam juntos (índices em `formas`): cada grupo e cada forma
    /// solta. Seta presa fora de grupo não conta: quem a leva é a ligação.
    pub fn unidades(&self) -> Vec<Vec<usize>> {
        let mut r: Vec<(Option<u64>, Vec<usize>)> = Vec::new();
        for (i, f) in self.formas.iter().enumerate() {
            let presa = f.grupo.is_none() && (f.liga_a.is_some() || f.liga_b.is_some());
            if presa || f.pontos.is_empty() || !self.sel.contains(&f.id) {
                continue;
            }
            match r.iter_mut().find(|u| f.grupo.is_some() && u.0 == f.grupo) {
                Some(u) => u.1.push(i),
                None => r.push((f.grupo, vec![i])),
            }
        }
        r.into_iter().map(|u| u.1).collect()
    }

    /// `modo`: 0 esquerda, 1 centro, 2 direita, 3 topo, 4 meio, 5 base.
    pub fn alinhar(&mut self, modo: u8) {
        let unidades = self.unidades();
        if unidades.len() < 2 || modo > 5 {
            return;
        }
        let caixas: Vec<Caixa> = unidades
            .iter()
            .map(|u| envolver(u.iter().flat_map(|&i| <[Ponto; 2]>::from(caixa_girada(&self.formas[i])))).unwrap_or_default())
            .collect();
        let total = envolver(caixas.iter().flat_map(|c| [c.0, c.1])).unwrap_or_default();
        let vertical = modo >= 3;
        // 0 o começo, 0.5 o meio, 1 o fim da caixa no eixo
        let t = f32::from(modo % 3) / 2.0;
        let linha = |c: Caixa| if vertical { c.0 .1 + (c.1 .1 - c.0 .1) * t } else { c.0 .0 + (c.1 .0 - c.0 .0) * t };
        for (u, c) in unidades.iter().zip(caixas) {
            let d = linha(total) - linha(c);
            for &i in u {
                for p in &mut self.formas[i].pontos {
                    if vertical {
                        p.1 += d;
                    } else {
                        p.0 += d;
                    }
                }
            }
        }
        self.religar();
    }

    /// Linha selecionada que sai do lugar solta as pontas presas em quem ficou.
    fn soltar_da_selecao(&mut self) {
        let sel = &self.sel;
        for f in self.formas.iter_mut().filter(|f| f.figura.e_linha() && sel.contains(&f.id)) {
            f.liga_a = f.liga_a.filter(|id| sel.contains(id));
            f.liga_b = f.liga_b.filter(|id| sel.contains(id));
        }
    }

    pub fn mover_sel(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        self.soltar_da_selecao();
        for f in self.formas.iter_mut().filter(|f| self.sel.contains(&f.id)) {
            for p in &mut f.pontos {
                *p = (p.0 + dx, p.1 + dy);
            }
        }
        self.religar();
    }

    fn marcadas(&self) -> impl Iterator<Item = &Forma> {
        self.formas.iter().filter(|f| self.sel.contains(&f.id) && !f.pontos.is_empty())
    }

    /// A moldura da seleção. Uma forma sozinha: a caixa dela sem o giro (o referencial das
    /// alças, ver `angulo_sel`); várias: `limites_sel`.
    pub fn caixa_sel(&self) -> Option<Caixa> {
        let mut m = self.marcadas();
        match (m.next(), m.next()) {
            (Some(f), None) => Some(caixa(f)),
            _ => self.limites_sel(),
        }
    }

    /// Caixa alinhada aos eixos em volta de tudo o que está selecionado, como aparece.
    pub fn limites_sel(&self) -> Option<Caixa> {
        envolver(self.marcadas().flat_map(|f| <[Ponto; 2]>::from(caixa_girada(f))))
    }

    /// O giro da moldura: o da forma selecionada sozinha; várias, zero.
    pub fn angulo_sel(&self) -> f32 {
        let mut m = self.marcadas();
        match (m.next(), m.next()) {
            (Some(f), None) => angulo_de(f),
            _ => 0.0,
        }
    }

    /// Redimensionar só mantendo a proporção: imagem não distorce, e escala desigual não
    /// existe para uma forma girada no meio de várias.
    pub fn so_proporcional(&self) -> bool {
        let varias = self.marcadas().nth(1).is_some();
        self.marcadas().any(|f| f.figura == Figura::Imagem || (varias && angulo_de(f) != 0.0))
    }

    /// Dentro de um gesto, a seleção volta a como estava no `comecar`.
    fn voltar_ao_comeco(&mut self) {
        let Some(antes) = &self.antes else { return };
        for f in self.formas.iter_mut().filter(|f| self.sel.contains(&f.id)) {
            if let Some(original) = antes.iter().find(|o| o.id == f.id) {
                f.clone_from(original);
            }
        }
    }

    /// Arrasto da alça `alca` por `delta` (do mundo), partindo de `caixa` = `caixa_sel` do
    /// começo do gesto. Numa forma girada o arrasto vale no referencial dela.
    pub fn arrastar_alca(&mut self, alca: u8, caixa: Caixa, delta: Ponto, shift: bool) {
        let delta = girar(delta, (0.0, 0.0), -self.angulo_sel());
        let (de, para) = arrasto_alca(alca, caixa, delta);
        self.redimensionar_sel(de, para, shift);
    }

    /// Gira a seleção de `angulo` em torno de `c`. Dentro de um gesto parte das formas como
    /// estavam no `comecar`: passe sempre o giro total.
    pub fn girar_sel(&mut self, c: Ponto, angulo: f32) {
        self.voltar_ao_comeco();
        if angulo != 0.0 {
            self.soltar_da_selecao();
            for f in self.formas.iter_mut().filter(|f| self.sel.contains(&f.id)) {
                if f.figura.e_caixa() {
                    let m = centro(f);
                    let n = girar(m, c, angulo);
                    for p in &mut f.pontos {
                        *p = (p.0 + n.0 - m.0, p.1 + n.1 - m.1);
                    }
                    f.angulo = normalizar(f.angulo + angulo);
                } else {
                    for p in &mut f.pontos {
                        *p = girar(*p, c, angulo);
                    }
                }
            }
        }
        self.religar();
    }

    /// Leva a seleção da caixa `de` para a caixa `para` (cada uma: canto fixo e canto da
    /// alça; passar do canto fixo espelha). Dentro de um gesto, parte das formas como
    /// estavam no `comecar`: passe sempre a caixa do começo em `de`. Com uma forma girada
    /// sozinha, `de` e `para` são no referencial dela, e o canto fixo não sai do lugar.
    pub fn redimensionar_sel(&mut self, de: Caixa, para: Caixa, shift: bool) {
        // o gesto recomeça das formas originais: arrastar de volta desfaz o arrasto
        self.voltar_ao_comeco();
        if de != para {
            let shift = shift || self.so_proporcional();
            let angulo = self.angulo_sel();
            let para = if shift { proporcional(de, para) } else { para };
            let eixo = |v: f32, d0: f32, d1: f32, p0: f32, p1: f32| {
                // seleção sem largura (linha em pé): só desloca
                if (d1 - d0).abs() < 1e-3 { v + p0 - d0 } else { p0 + (v - d0) * (p1 - p0) / (d1 - d0) }
            };
            self.soltar_da_selecao();
            for f in self.formas.iter_mut().filter(|f| self.sel.contains(&f.id)) {
                // onde o canto fixo aparece antes
                let fixo = girar(de.0, centro(f), angulo);
                for p in &mut f.pontos {
                    *p = (eixo(p.0, de.0 .0, de.1 .0, para.0 .0, para.1 .0), eixo(p.1, de.0 .1, de.1 .1, para.0 .1, para.1 .1));
                }
                // o centro mudou, e com ele o eixo do giro: devolve o canto fixo ao lugar
                if angulo != 0.0 {
                    let agora = girar(para.0, centro(f), angulo);
                    for p in &mut f.pontos {
                        *p = (p.0 + fixo.0 - agora.0, p.1 + fixo.1 - agora.1);
                    }
                }
            }
        }
        self.religar();
    }

    pub fn apagar_sel(&mut self) {
        let sel = std::mem::take(&mut self.sel);
        self.formas.retain(|f| !sel.contains(&f.id));
        for f in &mut self.formas {
            f.liga_a = f.liga_a.filter(|id| !sel.contains(id));
            f.liga_b = f.liga_b.filter(|id| !sel.contains(id));
        }
    }

    /// `ligar_tol` com o alcance padrão (em unidades do mundo).
    pub fn ligar(&mut self, id: u64) {
        self.ligar_tol(id, ALCANCE);
    }

    /// Prende as pontas soltas da linha ou seta que caem a até `tol` de uma forma de caixa.
    /// Ponta já presa fica como está (com zoom alto a folga da borda passa de `tol`).
    pub fn ligar_tol(&mut self, id: u64, tol: f32) {
        let Some(f) = self.formas.iter().find(|f| f.id == id && f.figura.e_linha()) else { return };
        let (Some(&a), Some(&b)) = (f.pontos.first(), f.pontos.last()) else { return };
        let (presa_a, presa_b) = (f.liga_a, f.liga_b);
        // as duas pontas na mesma forma encolheriam a seta a nada
        let la = presa_a.or_else(|| self.sobre(a, tol).filter(|id| Some(*id) != presa_b));
        let lb = presa_b.or_else(|| self.sobre(b, tol).filter(|id| Some(*id) != la));
        if let Some(f) = self.forma_mut(id) {
            (f.liga_a, f.liga_b) = (la, lb);
        }
        self.religar();
    }

    /// Recalcula as pontas presas na borda das formas.
    fn religar(&mut self) {
        for i in 0..self.formas.len() {
            let f = &self.formas[i];
            if f.liga_a.is_none() && f.liga_b.is_none() {
                continue;
            }
            let (Some(&a), Some(&b)) = (f.pontos.first(), f.pontos.last()) else { continue };
            let achar = |id: Option<u64>| id.and_then(|id| self.formas.iter().find(|g| g.id == id));
            let (sa, sb) = (achar(f.liga_a), achar(f.liga_b));
            let na = sa.map(|s| na_borda(s, sb.map_or(b, centro)));
            let nb = sb.map(|s| na_borda(s, sa.map_or(a, centro)));
            let pontos = &mut self.formas[i].pontos;
            if let Some(p) = na {
                pontos[0] = p;
            }
            if let (Some(p), Some(ultimo)) = (nb, pontos.last_mut()) {
                *ultimo = p;
            }
        }
    }

    /// Ordem das camadas: um passo para cima, ou direto para a `frente`.
    pub fn subir(&mut self, frente: bool) {
        let sel = &self.sel;
        if frente {
            self.formas.sort_by_key(|f| sel.contains(&f.id));
            return;
        }
        for i in (1..self.formas.len()).rev() {
            if sel.contains(&self.formas[i - 1].id) && !sel.contains(&self.formas[i].id) {
                self.formas.swap(i - 1, i);
            }
        }
    }

    /// Um passo para baixo, ou direto para o `fundo`.
    pub fn descer(&mut self, fundo: bool) {
        let sel = &self.sel;
        if fundo {
            self.formas.sort_by_key(|f| !sel.contains(&f.id));
            return;
        }
        for i in 1..self.formas.len() {
            if sel.contains(&self.formas[i].id) && !sel.contains(&self.formas[i - 1].id) {
                self.formas.swap(i - 1, i);
            }
        }
    }

    fn limpar_sel(&mut self) {
        let formas = &self.formas;
        self.sel.retain(|id| formas.iter().any(|f| f.id == *id));
    }

    pub fn desfazer(&mut self) -> bool {
        self.terminar();
        let Some(v) = self.passado.pop() else { return false };
        self.futuro.push(std::mem::replace(&mut self.formas, v));
        self.limpar_sel();
        true
    }

    pub fn refazer(&mut self) -> bool {
        self.terminar();
        let Some(v) = self.futuro.pop() else { return false };
        self.passado.push(std::mem::replace(&mut self.formas, v));
        self.limpar_sel();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn forma(figura: Figura, a: Ponto, b: Ponto) -> Forma {
        Forma { figura, pontos: vec![a, b], ..Default::default() }
    }

    fn ret(a: Ponto, b: Ponto) -> Forma {
        forma(Figura::Retangulo, a, b)
    }

    fn perto(a: Ponto, b: Ponto) {
        assert!((a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05, "{a:?} != {b:?}");
    }

    fn pontos(q: &Quadro, id: u64) -> Vec<Ponto> {
        q.formas.iter().find(|f| f.id == id).unwrap().pontos.clone()
    }

    fn finitos(v: &[Ponto]) -> bool {
        v.iter().all(|p| p.0.is_finite() && p.1.is_finite())
    }

    #[test]
    fn camera_ida_e_volta_e_zoom_em_torno_do_ponto() {
        let mut c = Camera { origem: (10.0, -20.0), zoom: 2.0 };
        perto(c.tela((15.0, -10.0)), (10.0, 20.0));
        perto(c.mundo(c.tela((3.5, 7.25))), (3.5, 7.25));
        let antes = c.mundo((300.0, 200.0));
        c.zoom_em((300.0, 200.0), 1.5);
        assert_eq!(c.zoom, 3.0);
        perto(c.mundo((300.0, 200.0)), antes);
        c.zoom_em((0.0, 0.0), 1e9);
        assert_eq!(c.zoom, ZOOM_MAX);
        c.zoom_em((0.0, 0.0), 0.0);
        assert_eq!(c.zoom, ZOOM_MIN);
        c.zoom_em((5.0, 5.0), f32::NAN);
        assert_eq!(c.zoom, ZOOM_MIN);
        assert!(finitos(&[c.origem]));
        assert_eq!(Camera::default().zoom, 1.0);
    }

    #[test]
    fn esticar_com_shift_faz_quadrado_e_trava_o_angulo() {
        let mut q = Quadro::novo(vec![]);
        let r = q.criar(&ret((0.0, 0.0), (0.0, 0.0)));
        q.esticar(r, (10.0, 10.0), (40.0, 0.0), false);
        assert_eq!(pontos(&q, r), [(10.0, 10.0), (40.0, 0.0)]);
        q.esticar(r, (10.0, 10.0), (40.0, 0.0), true);
        assert_eq!(pontos(&q, r), [(10.0, 10.0), (40.0, -20.0)]);
        let l = q.criar(&forma(Figura::Linha, (0.0, 0.0), (0.0, 0.0)));
        q.esticar(l, (0.0, 0.0), (100.0, 4.0), true);
        perto(pontos(&q, l)[1], (100.08, 0.0));
        // de 15 em 15 graus
        q.esticar(l, (0.0, 0.0), (100.0, 28.0), true);
        let b = pontos(&q, l)[1];
        assert!((b.1.atan2(b.0).to_degrees() - 15.0).abs() < 0.01, "{b:?}");
    }

    #[test]
    fn caneta_ignora_pontos_colados() {
        let mut q = Quadro::novo(vec![]);
        let c = q.criar(&Forma { figura: Figura::Caneta, ..Default::default() });
        for p in [(0.0, 0.0), (1.0, 0.0), (2.0, 0.0), (2.5, 0.5), (4.0, 0.0)] {
            q.acrescentar_ponto(c, p);
        }
        assert_eq!(pontos(&q, c), [(0.0, 0.0), (2.0, 0.0), (4.0, 0.0)]);
    }

    fn girada(figura: Figura, a: Ponto, b: Ponto, graus: f32) -> Forma {
        Forma { angulo: graus.to_radians(), arredondado: false, ..forma(figura, a, b) }
    }

    #[test]
    fn forma_girada_no_contorno_no_clique_e_na_caixa() {
        // 100x20 deitada, de pé a 90 graus em torno de (50, 10)
        let r = Forma { fundo: Some(0), ..girada(Figura::Retangulo, (0.0, 0.0), (100.0, 20.0), 90.0) };
        let c = contorno(&r, 1.0).remove(0).0;
        perto(c[0], (60.0, -40.0));
        perto(c[2], (40.0, 60.0));
        let (a, b) = caixa_girada(&r);
        perto(a, (40.0, -40.0));
        perto(b, (60.0, 60.0));
        assert!(dentro(&r, (50.0, 50.0)) && !dentro(&r, (90.0, 10.0)));
        let borda = na_borda(&r, (50.0, 500.0));
        perto(borda, (50.0, 60.0 + FOLGA));
        let mut q = Quadro::novo(vec![]);
        let id = q.criar(&r);
        assert_eq!((q.em((50.0, -35.0), 1.0), q.em((5.0, 10.0), 1.0), q.sobre((50.0, 55.0), 1.0)), (Some(id), None, Some(id)));
        // laço: vale a caixa girada
        q.marcar_area((-1.0, -1.0), (101.0, 21.0));
        assert!(q.sel.is_empty());
        q.marcar_area((39.0, -41.0), (61.0, 61.0));
        assert_eq!(q.sel, [id]);
        // sozinha: moldura sem giro; os limites, com
        assert_eq!(q.caixa_sel(), Some(((0.0, 0.0), (100.0, 20.0))));
        perto(q.limites_sel().unwrap().0, (40.0, -40.0));
        let outra = q.criar(&ret((70.0, 0.0), (80.0, 10.0)));
        q.sel.push(outra);
        perto(q.caixa_sel().unwrap().0, (40.0, -40.0));
        assert_eq!(q.angulo_sel(), 0.0);
        q.alinhar(0);
        perto(caixa_girada(&q.formas[1]).0, (40.0, 0.0));
        // elipse e losango têm caixa própria; linha ignora o campo
        let e = caixa_girada(&girada(Figura::Elipse, (0.0, 0.0), (100.0, 100.0), 45.0));
        perto(e.0, (0.0, 0.0));
        perto(e.1, (100.0, 100.0));
        let l = caixa_girada(&girada(Figura::Losango, (0.0, 0.0), (100.0, 100.0), 45.0));
        perto(l.0, (14.645, 14.645));
        assert_eq!(caixa_girada(&girada(Figura::Linha, (0.0, 0.0), (10.0, 0.0), 90.0)), ((0.0, 0.0), (10.0, 0.0)));
    }

    #[test]
    fn girar_a_selecao_num_passo_so() {
        let mut q = Quadro::novo(vec![]);
        let r = q.criar(&ret((0.0, 0.0), (10.0, 10.0)));
        let l = q.criar(&forma(Figura::Linha, (90.0, 5.0), (110.0, 5.0)));
        q.sel = vec![r, l];
        q.comecar();
        q.girar_sel((55.0, 5.0), 1.0);
        q.girar_sel((55.0, 5.0), std::f32::consts::FRAC_PI_2);
        q.terminar();
        // o total vale, não a soma; a caixa muda de lugar e guarda o ângulo, a linha gira os pontos
        perto(pontos(&q, r)[0], (50.0, -50.0));
        perto(pontos(&q, r)[1], (60.0, -40.0));
        perto(pontos(&q, l)[0], (55.0, 40.0));
        perto(pontos(&q, l)[1], (55.0, 60.0));
        assert!((q.formas[0].angulo - std::f32::consts::FRAC_PI_2).abs() < 1e-6 && q.formas[1].angulo == 0.0);
        assert!(q.desfazer() && !q.desfazer());
        assert_eq!(pontos(&q, r), [(0.0, 0.0), (10.0, 10.0)]);
        // a volta completa não deixa resto
        q.sel = vec![r];
        q.girar_sel((5.0, 5.0), std::f32::consts::TAU);
        assert_eq!(q.formas[0].angulo, 0.0);
    }

    #[test]
    fn redimensionar_girada_deixa_o_canto_oposto_parado() {
        let canto = |q: &Quadro, qual: fn(Caixa) -> Ponto| {
            let f = &q.formas[0];
            girar(qual(caixa(f)), centro(f), f.angulo)
        };
        let no: fn(Caixa) -> Ponto = |c| c.0;
        let se: fn(Caixa) -> Ponto = |c| c.1;
        let so: fn(Caixa) -> Ponto = |c| (c.0 .0, c.1 .1);
        for graus in [90.0, 30.0, -135.0] {
            for figura in [Figura::Retangulo, Figura::Imagem] {
                // alça, o canto que fica parado
                for (alca, fixo) in [(4, no), (0, se), (2, so), (1, so), (3, no)] {
                    // imagem não tem alça de lado
                    if figura == Figura::Imagem && alca % 2 == 1 {
                        continue;
                    }
                    let mut q = Quadro::novo(vec![]);
                    let id = q.criar(&girada(figura, (0.0, 0.0), (100.0, 40.0), graus));
                    q.sel = vec![id];
                    let antes = canto(&q, fixo);
                    let de = q.caixa_sel().unwrap();
                    q.comecar();
                    q.arrastar_alca(alca, de, (13.0, 7.0), false);
                    q.arrastar_alca(alca, de, (30.0, 20.0), false);
                    perto(canto(&q, fixo), antes);
                    assert_ne!(caixa(&q.formas[0]), de, "{graus} {alca}");
                }
            }
        }
        // a 90 graus, descer o mouse alarga a forma
        let mut q = Quadro::novo(vec![]);
        let id = q.criar(&girada(Figura::Retangulo, (0.0, 0.0), (100.0, 40.0), 90.0));
        q.sel = vec![id];
        q.arrastar_alca(4, ((0.0, 0.0), (100.0, 40.0)), (0.0, 50.0), false);
        let (a, b) = caixa(&q.formas[0]);
        perto((b.0 - a.0, b.1 - a.1), (150.0, 40.0));
        // várias com uma girada: só proporcional
        let outra = q.criar(&ret((200.0, 0.0), (210.0, 10.0)));
        assert!(!q.so_proporcional());
        q.sel.push(outra);
        assert!(q.so_proporcional());
    }

    #[test]
    fn texto_girado_cresce_com_o_topo_parado() {
        let mut q = Quadro::novo(vec![]);
        let id = q.criar(&girada(Figura::Texto, (0.0, 0.0), (20.0, 10.0), 90.0));
        let topo = |q: &Quadro| {
            let f = &q.formas[0];
            let (a, b) = caixa(f);
            girar(((a.0 + b.0) / 2.0, a.1), centro(f), f.angulo)
        };
        let antes = topo(&q);
        q.medir_texto_forma(id, 80.0, 12.0);
        perto(topo(&q), antes);
        let (a, b) = caixa(&q.formas[0]);
        perto((b.0 - a.0, b.1 - a.1), (80.0, 12.0));
    }

    #[test]
    fn angulo_no_json_na_copia_e_no_colar() {
        let r = girada(Figura::Nota, (0.0, 0.0), (10.0, 10.0), 30.0);
        let t = para_texto(std::slice::from_ref(&r)).unwrap();
        assert_eq!(de_texto(&t).unwrap()[0].angulo, r.angulo);
        let reta = serde_json::to_string(&Forma::default()).unwrap();
        assert!(!reta.contains("\"angulo\"") && !reta.contains("grupo"), "{reta}");
        let ruim = format!("{MARCA}[{{\"pontos\":[[0,0],[1,1]],\"angulo\":1e300}}]");
        assert_eq!(de_texto(&ruim).unwrap()[0].angulo, 0.0);
        let mut q = Quadro::novo(vec![]);
        q.sel = vec![q.criar(&r)];
        q.duplicar_sel();
        assert_eq!(q.formas[1].angulo, r.angulo);
    }

    #[test]
    fn contorno_de_cada_figura() {
        let mut r = ret((100.0, 50.0), (0.0, 0.0));
        r.arredondado = false;
        assert_eq!(caixa(&r), ((0.0, 0.0), (100.0, 50.0)));
        let c = contorno(&r, 1.0);
        assert_eq!(c, [(vec![(0.0, 0.0), (100.0, 0.0), (100.0, 50.0), (0.0, 50.0)], true)]);
        r.figura = Figura::Losango;
        assert_eq!(contorno(&r, 1.0)[0].0, [(50.0, 0.0), (100.0, 25.0), (50.0, 50.0), (0.0, 25.0)]);
        // cantos redondos: mais pontos, sem passar da caixa nem encostar no canto
        r.arredondado = true;
        for figura in [Figura::Retangulo, Figura::Losango] {
            r.figura = figura;
            let v = &contorno(&r, 1.0)[0].0;
            assert!(v.len() > 8);
            assert!(v.iter().all(|p| (-0.01..=100.01).contains(&p.0) && (-0.01..=50.01).contains(&p.1)));
            assert!(!v.contains(&(0.0, 0.0)) && !v.contains(&(50.0, 0.0)), "quina viva");
        }
        r.figura = Figura::Elipse;
        let (v, fechado) = contorno(&r, 1.0).remove(0);
        assert!(fechado && v.len() >= 24);
        assert!(v.iter().all(|p| (((p.0 - 50.0) / 50.0).powi(2) + ((p.1 - 25.0) / 25.0).powi(2) - 1.0).abs() < 0.001));
        assert!(contorno(&r, 8.0)[0].0.len() > v.len(), "mais zoom, mais pontos");
        let s = contorno(&forma(Figura::Seta, (0.0, 0.0), (100.0, 0.0)), 1.0);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0], (vec![(0.0, 0.0), (100.0, 0.0)], false));
        assert_eq!((s[1].0.len(), s[1].0[1], s[1].1), (3, (100.0, 0.0), false));
        assert!(s[1].0[0].0 < 100.0 && s[1].0[0].1 * s[1].0[2].1 < 0.0);
        // seta sem tamanho, texto e forma sem pontos
        assert!(contorno(&forma(Figura::Seta, (1.0, 1.0), (1.0, 1.0)), 1.0).iter().all(|(v, _)| finitos(v)));
        assert!(contorno(&forma(Figura::Texto, (0.0, 0.0), (10.0, 10.0)), 1.0).is_empty());
        assert!(contorno(&Forma::default(), 1.0).is_empty());
    }

    #[test]
    fn hit_test_pelo_traco_ou_pelo_preenchimento() {
        let mut cheia = ret((200.0, 0.0), (300.0, 100.0));
        cheia.fundo = Some(0xFF0000);
        let mut q = Quadro::novo(vec![]);
        let vazia = q.criar(&ret((0.0, 0.0), (100.0, 100.0)));
        let cheia = q.criar(&cheia);
        assert_eq!(q.em((50.0, 50.0), 4.0), None);
        assert_eq!(q.em((50.0, 3.0), 4.0), Some(vazia));
        assert_eq!(q.em((250.0, 50.0), 4.0), Some(cheia));
        let el = q.criar(&forma(Figura::Elipse, (400.0, 0.0), (500.0, 100.0)));
        assert_eq!(q.em((400.0, 0.0), 4.0), None);
        assert_eq!(q.em((400.0, 50.0), 4.0), Some(el));
        let lo = q.criar(&Forma { fundo: Some(0), ..forma(Figura::Losango, (600.0, 0.0), (700.0, 100.0)) });
        assert_eq!(q.em((610.0, 10.0), 4.0), None);
        assert_eq!(q.em((650.0, 50.0), 4.0), Some(lo));
        // texto e nota pegam por dentro; a de cima ganha
        let nota = q.criar(&forma(Figura::Nota, (220.0, 20.0), (280.0, 80.0)));
        assert_eq!(q.em((250.0, 50.0), 4.0), Some(nota));
        let texto = q.criar(&forma(Figura::Texto, (240.0, 40.0), (260.0, 60.0)));
        assert_eq!(q.em((250.0, 50.0), 4.0), Some(texto));
        let um_ponto = q.criar(&Forma { figura: Figura::Caneta, pontos: vec![(800.0, 0.0)], ..Default::default() });
        assert_eq!(q.em((802.0, 0.0), 4.0), Some(um_ponto));
    }

    #[test]
    fn nome_de_imagem_so_simples() {
        for ok in ["a.png", "18f-0.JPG", "foto_1.jpeg", "x.bmp", "x.gif", "console.png"] {
            assert!(nome_de_imagem_ok(ok), "{ok}");
        }
        let longo = format!("{}.png", "a".repeat(80));
        for ruim in ["", ".png", "a", "a.exe", "..\\a.png", "../a.png", "a/b.png", "a\\b.png", "C:x.png", "x:fluxo.png", "a..png", ".a.png", "CON.png", "com1.png", "a.png ", "ç.png", &longo] {
            assert!(!nome_de_imagem_ok(ruim), "{ruim}");
        }
    }

    #[test]
    fn imagem_nao_distorce_ao_redimensionar_nem_pelo_json_antigo() {
        let mut q = Quadro::novo(vec![]);
        let i = q.criar(&forma(Figura::Imagem, (0.0, 0.0), (40.0, 20.0)));
        assert_eq!(q.em((20.0, 10.0), 1.0), Some(i), "pega por dentro");
        q.sel = vec![i];
        let de = q.caixa_sel().unwrap();
        q.redimensionar_sel(de, ((0.0, 0.0), (80.0, 30.0)), false);
        assert_eq!(pontos(&q, i), [(0.0, 0.0), (80.0, 40.0)]);
        // JSON sem o campo continua abrindo, e forma comum não o grava
        let f: Forma = serde_json::from_str("{}").unwrap();
        assert!(f.arquivo.is_empty() && !serde_json::to_string(&f).unwrap().contains("arquivo"));
    }

    #[test]
    fn laco_pega_so_o_que_esta_inteiro_dentro() {
        let mut q = Quadro::novo(vec![]);
        let a = q.criar(&ret((10.0, 10.0), (20.0, 20.0)));
        let _fora = q.criar(&ret((40.0, 10.0), (90.0, 20.0)));
        let c = q.criar(&forma(Figura::Linha, (45.0, 45.0), (5.0, 30.0)));
        // arrastado de baixo para cima
        q.marcar_area((50.0, 50.0), (0.0, 0.0));
        assert_eq!(q.sel, [a, c]);
        assert_eq!(q.caixa_sel(), Some(((5.0, 10.0), (45.0, 45.0))));
        q.marcar_area((0.0, 0.0), (1.0, 1.0));
        assert!(q.sel.is_empty());
        assert_eq!(q.caixa_sel(), None);
    }

    #[test]
    fn mover_so_o_selecionado() {
        let mut q = Quadro::novo(vec![]);
        let a = q.criar(&ret((0.0, 0.0), (10.0, 10.0)));
        let b = q.criar(&ret((20.0, 0.0), (30.0, 10.0)));
        q.sel = vec![b];
        q.mover_sel(5.0, -2.0);
        assert_eq!(pontos(&q, a), [(0.0, 0.0), (10.0, 10.0)]);
        assert_eq!(pontos(&q, b), [(25.0, -2.0), (35.0, 8.0)]);
    }

    #[test]
    fn redimensionar_a_partir_do_comeco_do_gesto_com_e_sem_shift() {
        let mut q = Quadro::novo(vec![]);
        let a = q.criar(&ret((0.0, 0.0), (10.0, 10.0)));
        let b = q.criar(&ret((20.0, 10.0), (40.0, 20.0)));
        q.sel = vec![a, b];
        let de = q.caixa_sel().unwrap();
        assert_eq!(de, ((0.0, 0.0), (40.0, 20.0)));
        q.comecar();
        // passa por cima do canto oposto e volta: nada se perde
        q.redimensionar_sel(de, ((0.0, 0.0), (0.0, 0.0)), false);
        q.redimensionar_sel(de, ((0.0, 0.0), (-40.0, 20.0)), false);
        q.redimensionar_sel(de, de, false);
        assert_eq!(pontos(&q, b), [(20.0, 10.0), (40.0, 20.0)], "voltar ao começo desfaz o arrasto");
        q.redimensionar_sel(de, ((0.0, 0.0), (-40.0, 20.0)), false);
        assert_eq!(pontos(&q, b), [(-20.0, 10.0), (-40.0, 20.0)]);
        q.redimensionar_sel(de, ((0.0, 0.0), (80.0, 20.0)), false);
        assert_eq!(pontos(&q, b), [(40.0, 10.0), (80.0, 20.0)]);
        // Shift: a maior escala vale para os dois eixos
        q.redimensionar_sel(de, ((0.0, 0.0), (80.0, 20.0)), true);
        assert_eq!(pontos(&q, b), [(40.0, 20.0), (80.0, 40.0)]);
        q.redimensionar_sel(de, ((0.0, 0.0), (-80.0, 20.0)), true);
        assert_eq!(pontos(&q, b), [(-40.0, 20.0), (-80.0, 40.0)]);
        q.terminar();
        assert!(q.desfazer());
        assert_eq!(pontos(&q, b), [(20.0, 10.0), (40.0, 20.0)]);
    }

    #[test]
    fn redimensionar_linha_sem_largura_nao_gera_nan() {
        let mut q = Quadro::novo(vec![]);
        let l = q.criar(&forma(Figura::Linha, (5.0, 0.0), (5.0, 10.0)));
        q.sel = vec![l];
        let de = q.caixa_sel().unwrap();
        q.redimensionar_sel(de, ((8.0, 0.0), (20.0, 30.0)), false);
        assert_eq!(pontos(&q, l), [(8.0, 0.0), (8.0, 30.0)]);
        let de = q.caixa_sel().unwrap();
        q.redimensionar_sel(de, ((8.0, 0.0), (8.0, 60.0)), true);
        assert_eq!(pontos(&q, l), [(8.0, 0.0), (8.0, 60.0)]);
    }

    /// Dois quadrados e uma seta do centro de um ao centro do outro, já ligada.
    fn ligados() -> (Quadro, u64, u64, u64) {
        let mut q = Quadro::novo(vec![]);
        let a = q.criar(&ret((0.0, 0.0), (100.0, 100.0)));
        let b = q.criar(&ret((300.0, 0.0), (400.0, 100.0)));
        let s = q.criar(&forma(Figura::Seta, (50.0, 50.0), (350.0, 50.0)));
        q.ligar(s);
        (q, a, b, s)
    }

    fn seta(q: &Quadro, id: u64) -> (Option<u64>, Option<u64>) {
        let f = q.formas.iter().find(|f| f.id == id).unwrap();
        (f.liga_a, f.liga_b)
    }

    #[test]
    fn seta_prende_na_borda_e_acompanha() {
        let (mut q, a, b, s) = ligados();
        assert_eq!(seta(&q, s), (Some(a), Some(b)));
        assert_eq!(pontos(&q, s), [(104.0, 50.0), (296.0, 50.0)]);
        q.sel = vec![b];
        q.mover_sel(0.0, 300.0);
        perto(pontos(&q, s)[0], (102.83, 102.83));
        perto(pontos(&q, s)[1], (297.17, 297.17));
        let de = q.caixa_sel().unwrap();
        q.redimensionar_sel(de, ((300.0, 300.0), (500.0, 500.0)), false);
        perto(pontos(&q, s)[1], (297.17, 297.17));
        // esticar (criação) também religa
        q.esticar(b, (300.0, 0.0), (400.0, 100.0), false);
        assert_eq!(pontos(&q, s), [(104.0, 50.0), (296.0, 50.0)]);
    }

    #[test]
    fn ligar_perto_da_borda_e_nunca_nas_duas_pontas_da_mesma_forma() {
        let mut q = Quadro::novo(vec![]);
        let a = q.criar(&forma(Figura::Elipse, (0.0, 0.0), (100.0, 100.0)));
        let s = q.criar(&forma(Figura::Linha, (108.0, 50.0), (300.0, 50.0)));
        q.ligar(s);
        assert_eq!(seta(&q, s), (Some(a), None));
        assert_eq!(pontos(&q, s), [(104.0, 50.0), (300.0, 50.0)]);
        let d = q.criar(&forma(Figura::Seta, (20.0, 50.0), (80.0, 50.0)));
        q.ligar(d);
        assert_eq!(seta(&q, d), (Some(a), None));
        assert!(finitos(&pontos(&q, d)));
        assert_eq!(q.sobre((50.0, 50.0), 0.0), Some(a));
    }

    #[test]
    fn mover_a_seta_sozinha_solta_e_apagar_a_forma_tambem() {
        let (mut q, a, b, s) = ligados();
        q.sel = vec![s];
        q.mover_sel(0.0, 0.0);
        assert_eq!(seta(&q, s), (Some(a), Some(b)), "clique sem arrastar não solta");
        q.sel = vec![s, a];
        q.mover_sel(0.0, 10.0);
        assert_eq!(seta(&q, s), (Some(a), None));
        q.sel = vec![a];
        q.apagar_sel();
        assert_eq!(seta(&q, s), (None, None));
        assert_eq!(q.formas.len(), 2);
        assert!(q.sel.is_empty());
        // ligação órfã vinda do arquivo é descartada
        let mut orfa = forma(Figura::Seta, (0.0, 0.0), (1.0, 1.0));
        orfa.liga_a = Some(99);
        assert_eq!(Quadro::novo(vec![orfa]).formas[0].liga_a, None);
    }

    #[test]
    fn subir_e_descer_mantendo_a_ordem_da_selecao() {
        let mut q = Quadro::novo(vec![]);
        let id: Vec<u64> = (0..4).map(|_| q.criar(&ret((0.0, 0.0), (1.0, 1.0)))).collect();
        let ordem = |q: &Quadro| q.formas.iter().map(|f| id.iter().position(|&i| i == f.id).unwrap()).collect::<Vec<_>>();
        q.sel = vec![id[0], id[1]];
        q.subir(false);
        assert_eq!(ordem(&q), [2, 0, 1, 3]);
        q.subir(true);
        assert_eq!(ordem(&q), [2, 3, 0, 1]);
        q.subir(false);
        assert_eq!(ordem(&q), [2, 3, 0, 1]);
        q.descer(false);
        assert_eq!(ordem(&q), [2, 0, 1, 3]);
        q.descer(true);
        assert_eq!(ordem(&q), [0, 1, 2, 3]);
    }

    #[test]
    fn desfazer_um_passo_por_gesto() {
        let mut q = Quadro::novo(vec![Forma { id: 7, ..ret((0.0, 0.0), (1.0, 1.0)) }]);
        assert!(!q.desfazer());
        q.comecar();
        let a = q.criar(&ret((0.0, 0.0), (0.0, 0.0)));
        assert_eq!(a, 8, "id continua do maior já salvo");
        q.esticar(a, (0.0, 0.0), (5.0, 5.0), false);
        q.comecar(); // repetido não abre outro passo
        q.esticar(a, (0.0, 0.0), (9.0, 9.0), false);
        q.terminar();
        q.sel = vec![a];
        assert!(q.desfazer());
        assert_eq!(q.formas.len(), 1);
        assert!(q.sel.is_empty(), "seleção não aponta para o que sumiu");
        assert!(!q.desfazer());
        // gesto sem mudança não gasta o histórico nem o refazer
        q.comecar();
        q.sel = vec![7];
        q.terminar();
        assert!(q.refazer());
        assert_eq!(pontos(&q, a), [(0.0, 0.0), (9.0, 9.0)]);
        assert!(!q.refazer());
        assert!(q.desfazer());
        q.comecar();
        q.mover_sel(1.0, 1.0);
        q.terminar();
        assert!(!q.refazer());
        // desfazer no meio do gesto fecha o passo antes
        q.comecar();
        q.mover_sel(1.0, 1.0);
        assert!(q.desfazer());
        assert_eq!(pontos(&q, 7), [(1.0, 1.0), (2.0, 2.0)]);
    }

    #[test]
    fn historico_tem_teto() {
        let mut q = Quadro::novo(vec![ret((0.0, 0.0), (1.0, 1.0))]);
        q.sel = vec![q.formas[0].id];
        for _ in 0..205 {
            q.comecar();
            q.mover_sel(1.0, 0.0);
            q.terminar();
        }
        let mut n = 0;
        while q.desfazer() {
            n += 1;
        }
        assert_eq!(n, 200);
    }

    #[test]
    fn arrasto_das_oito_alcas() {
        let inicial = ((10.0, 20.0), (50.0, 60.0));
        let aplicar = |alca: u8, delta: Ponto| {
            let mut q = Quadro::novo(vec![]);
            let id = q.criar(&ret(inicial.0, inicial.1));
            q.sel = vec![id];
            q.comecar();
            let (de, para) = arrasto_alca(alca, q.caixa_sel().unwrap(), delta);
            q.redimensionar_sel(de, para, false);
            q.caixa_sel().unwrap()
        };
        let esperado = [
            ((0.0, 10.0), (50.0, 60.0)),
            ((10.0, 10.0), (50.0, 60.0)),
            ((10.0, 10.0), (40.0, 60.0)),
            ((10.0, 20.0), (40.0, 60.0)),
            ((10.0, 20.0), (40.0, 50.0)),
            ((10.0, 20.0), (50.0, 50.0)),
            ((0.0, 20.0), (50.0, 50.0)),
            ((0.0, 20.0), (50.0, 60.0)),
        ];
        for (i, fica) in esperado.into_iter().enumerate() {
            assert_eq!(aplicar(i as u8, (-10.0, -10.0)), fica, "alça {i}");
            let (de, para) = arrasto_alca(i as u8, inicial, (0.0, 0.0));
            assert_eq!(de, para, "alça {i}");
        }
        // passar do lado fixo espelha
        assert_eq!(aplicar(4, (-60.0, 0.0)), ((-10.0, 20.0), (10.0, 60.0)));
        assert_eq!(aplicar(0, (60.0, 0.0)), ((50.0, 20.0), (70.0, 60.0)));
    }

    #[test]
    fn mover_ponta_solta_so_aquela_e_trava_o_angulo() {
        let (mut q, a, b, s) = ligados();
        q.mover_ponta(s, 1, (200.0, 300.0), false);
        assert_eq!(seta(&q, s), (Some(a), None));
        assert_eq!(pontos(&q, s)[1], (200.0, 300.0));
        // a ponta presa continua presa mesmo com tolerância menor que a folga
        q.mover_ponta(s, 1, (299.0, 50.0), false);
        q.ligar_tol(s, 0.5);
        assert_eq!(seta(&q, s), (Some(a), None));
        q.ligar_tol(s, 2.0);
        assert_eq!(seta(&q, s), (Some(a), Some(b)));
        let l = q.criar(&forma(Figura::Linha, (0.0, 500.0), (10.0, 500.0)));
        q.mover_ponta(l, 0, (-90.0, 503.0), true);
        let p = pontos(&q, l)[0];
        assert!((p.1 - 500.0).abs() < 0.01 && p.0 < -89.0, "{p:?}");
    }

    #[test]
    fn rabisco_estavel() {
        let p = [(0.0, 0.0), (200.0, 0.0), (200.0, 100.0)];
        let a = rabisco(&p, 5);
        assert_eq!(a, rabisco(&p, 5));
        assert_ne!(a, rabisco(&p, 6));
        assert!(a.len() > 20 && finitos(&a));
        // treme pouco: perto do traço original
        assert!(a.iter().all(|q| q.1.abs() < 3.0 || (q.0 - 200.0).abs() < 3.0));
        // mover a forma leva o mesmo tremido junto
        let movido: Vec<Ponto> = p.iter().map(|q| (q.0 + 64.0, q.1 - 32.0)).collect();
        for (x, y) in rabisco(&movido, 5).iter().zip(&a) {
            perto(*x, (y.0 + 64.0, y.1 - 32.0));
        }
        assert_eq!(rabisco(&[(1.0, 2.0)], 1), [(1.0, 2.0)]);
        assert!(rabisco(&[(0.0, 0.0), (1e30, 0.0)], 1).len() <= 1000);
    }

    #[test]
    fn duplicar_religa_entre_as_copias_e_da_grupo_novo() {
        let (mut q, a, b, s) = ligados();
        q.sel = vec![a, b];
        q.agrupar();
        q.sel = vec![a, b, s];
        q.duplicar_sel();
        assert_eq!(q.formas.len(), 6);
        let c = q.sel.clone();
        assert!(c.len() == 3 && c.iter().all(|id| ![a, b, s].contains(id)));
        assert_eq!(seta(&q, c[2]), (Some(c[0]), Some(c[1])));
        assert_eq!(seta(&q, s), (Some(a), Some(b)), "a original fica como estava");
        assert_eq!(pontos(&q, c[0]), [(10.0, 10.0), (110.0, 110.0)]);
        assert_eq!(pontos(&q, c[2]), [(114.0, 60.0), (306.0, 60.0)]);
        assert_eq!(q.membros(c[0]), c[..2]);
        assert_eq!(q.membros(a), [a, b]);
        // seta copiada sozinha não volta a se prender nas originais
        q.sel = vec![s];
        q.duplicar_sel();
        assert_eq!(seta(&q, q.sel[0]), (None, None));
        assert_eq!(pontos(&q, q.sel[0])[0], (114.0, 60.0));
    }

    #[test]
    fn agrupar_e_desagrupar() {
        let mut q = Quadro::novo(vec![]);
        let id: Vec<u64> = (0..3).map(|_| q.criar(&ret((0.0, 0.0), (1.0, 1.0)))).collect();
        q.sel = vec![id[0]];
        assert!(!q.pode_agrupar());
        q.sel = vec![id[0], id[1]];
        assert!(q.pode_agrupar());
        q.agrupar();
        assert!(!q.pode_agrupar(), "já é um grupo só");
        assert_eq!(q.membros(id[1]), [id[0], id[1]]);
        assert_eq!(q.membros(id[2]), [id[2]]);
        // o laço que pega um membro leva o grupo todo
        q.formas[1].pontos = vec![(50.0, 50.0), (60.0, 60.0)];
        q.marcar_area((-1.0, -1.0), (2.0, 2.0));
        assert_eq!(q.sel.len(), 3);
        // reagrupar junta tudo num grupo só
        q.agrupar();
        assert_eq!(q.membros(id[2]), id);
        q.desagrupar();
        assert!(q.formas.iter().all(|f| f.grupo.is_none()));
    }

    #[test]
    fn alinhar_nos_seis_modos_com_grupos_juntos() {
        let base = || {
            let mut q = Quadro::novo(vec![]);
            let a = q.criar(&ret((0.0, 0.0), (10.0, 10.0)));
            let b = q.criar(&ret((20.0, 30.0), (60.0, 90.0)));
            let c = q.criar(&ret((70.0, 40.0), (100.0, 50.0)));
            q.sel = vec![b, c];
            q.agrupar();
            q.sel = vec![a, b, c];
            q
        };
        // (canto de `a`, canto de `b`, canto de `c`): o grupo b+c anda junto
        let esperado = [
            ((0.0, 0.0), (0.0, 30.0), (50.0, 40.0)),
            ((45.0, 0.0), (10.0, 30.0), (60.0, 40.0)),
            ((90.0, 0.0), (20.0, 30.0), (70.0, 40.0)),
            ((0.0, 0.0), (20.0, 0.0), (70.0, 10.0)),
            ((0.0, 40.0), (20.0, 15.0), (70.0, 25.0)),
            ((0.0, 80.0), (20.0, 30.0), (70.0, 40.0)),
        ];
        for (modo, e) in esperado.into_iter().enumerate() {
            let mut q = base();
            q.alinhar(modo as u8);
            assert_eq!((q.formas[0].pontos[0], q.formas[1].pontos[0], q.formas[2].pontos[0]), e, "modo {modo}");
        }
        // um grupo sozinho não tem com que se alinhar
        let mut q = base();
        q.sel.remove(0);
        q.alinhar(0);
        assert_eq!(q.formas[1].pontos[0], (20.0, 30.0));
        // a seta presa não conta como bloco: segue as formas e continua presa
        let (mut q, a, b, s) = ligados();
        q.formas[1].pontos = vec![(300.0, 200.0), (400.0, 300.0)];
        q.sel = vec![a, b, s];
        assert_eq!(q.unidades().len(), 2);
        q.alinhar(3);
        assert_eq!(seta(&q, s), (Some(a), Some(b)));
        assert_eq!(pontos(&q, s), [(104.0, 50.0), (296.0, 50.0)]);
    }

    #[test]
    fn formas_viram_texto_e_voltam() {
        let (mut q, a, b, s) = ligados();
        q.formas[0].texto = "linha 1\nação".into();
        q.sel = vec![a, b, s];
        q.agrupar();
        let t = para_texto(&q.copia_sel()).unwrap();
        assert!(t.starts_with(MARCA) && !t.contains('\n'));
        assert_eq!(de_texto(&t).unwrap(), q.formas);
        // colar num quadro que já usa os mesmos ids e grupo: tudo novo
        let mut outro = Quadro::novo(q.formas.clone());
        outro.inserir(de_texto(&t).unwrap(), (0.0, 0.0));
        let c = outro.sel.clone();
        assert!(outro.formas.len() == 6 && c.iter().all(|id| ![a, b, s].contains(id)));
        assert_eq!(seta(&outro, c[2]), (Some(c[0]), Some(c[1])));
        assert_eq!(outro.membros(c[0]), c);
        assert_eq!(outro.membros(a), [a, b, s]);
        assert_eq!(para_texto(&[]), None);
    }

    #[test]
    fn texto_de_fora_invalido_ou_enorme_e_recusado() {
        for ruim in ["", "oi", "ilhota-formas:", "ilhota-formas:{}", "ilhota-formas:[", "ilhota-formas:[]", "ilhota-formas:[{\"pontos\":[]}]", "ilhota-formas:[{\"pontos\":[[1e39,0]]}]"] {
            assert_eq!(de_texto(ruim), None, "{ruim}");
        }
        assert_eq!(de_texto(&format!("{MARCA}{}", "[".repeat(100_000))), None, "aninhamento fundo não estoura a pilha");
        assert_eq!(de_texto(&format!("{MARCA}[{{\"pontos\":[[0,0]]}}]{}", " ".repeat(COLAR_BYTES))), None);
        let muitas = vec![ret((0.0, 0.0), (1.0, 1.0)); COLAR_FORMAS + 1];
        assert_eq!(para_texto(&muitas), None);
        assert_eq!(de_texto(&format!("{MARCA}{}", serde_json::to_string(&muitas).unwrap())), None);
        let f = &de_texto("ilhota-formas:[{\"pontos\":[[0,0],[1,1]],\"espessura\":1e30,\"opacidade\":-2}]").unwrap()[0];
        assert_eq!((f.espessura, f.opacidade, f.grupo), (32.0, 0.0, None));
    }

    #[test]
    fn texto_colado_dentro_das_formas_tem_teto() {
        let longa = Forma { texto: "é".repeat(TEXTO_COLADO + 1), ..ret((0.0, 0.0), (10.0, 10.0)) };
        let v = de_texto(&para_texto(&[longa]).unwrap()).unwrap();
        assert_eq!(v[0].texto.chars().count(), TEXTO_COLADO);
    }

    #[test]
    fn json_incompleto_ou_com_campo_a_mais_abre() {
        let f: Forma = serde_json::from_str(r#"{"id":3,"figura":"Seta","pontos":[[0,1],[2,3]],"novidade":9}"#).unwrap();
        assert_eq!((f.id, f.figura, f.opacidade, f.liga_a), (3, Figura::Seta, 1.0, None));
        let volta: Forma = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(f, volta);
    }
}
