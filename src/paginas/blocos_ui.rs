//! Parte pura do desenho dos blocos novos (alternar, chamada, código, página), do recuo
//! por nível e da árvore de subpáginas da barra lateral. Nada aqui toca o `Renderer`
//! (menos `seta`): `desenho.rs` usa estas contas para medir e pintar.

use super::blocos::TipoBloco;
use super::modelo::{Editor, Pagina, Pos};
use crate::render::{Color, Renderer};
use std::collections::{HashMap, HashSet};

/// Recuo (antes da escala) de cada nível de `Bloco::nivel`.
pub const RECUO_NIVEL: f32 = 28.0;
/// Quanto cada nível de subpágina recua na barra lateral.
pub const RECUO_BARRA: f32 = 14.0;
pub const ALTURA_PAGINA: f32 = 28.0;

pub const CHAMADA_FUNDO: Color = [0.945, 0.945, 0.937, 1.0];
pub const CODIGO_FUNDO: Color = [0.969, 0.965, 0.953, 1.0];

/// Folgas de um bloco, antes da escala: `esq` e `dir` dentro da coluna (somam ao recuo do
/// nível), `topo` e `baixo` entre a borda do bloco e o texto.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Medidas {
    pub esq: f32,
    pub dir: f32,
    pub topo: f32,
    pub baixo: f32,
}

/// `liga_antes`/`liga_depois`: o vizinho visível também é `Codigo` (a caixa continua).
pub fn medidas(t: TipoBloco, liga_antes: bool, liga_depois: bool) -> Medidas {
    let m = Medidas::default();
    match t {
        TipoBloco::Marcador | TipoBloco::Numerada | TipoBloco::Tarefa | TipoBloco::Alternar => Medidas { esq: 28.0, ..m },
        TipoBloco::Citacao => Medidas { esq: 18.0, ..m },
        TipoBloco::Chamada => Medidas { esq: 46.0, dir: 12.0, topo: 10.0, baixo: 10.0 },
        TipoBloco::Codigo => Medidas { esq: 14.0, dir: 14.0, topo: if liga_antes { 0.0 } else { 10.0 }, baixo: if liga_depois { 0.0 } else { 10.0 } },
        _ => m,
    }
}

/// Em cada linha: está à vista? (falso dentro de um `Alternar` fechado). Numa passada só;
/// vale o mesmo que `Editor::visivel`, que é O(n) por linha.
pub fn visiveis(ed: &Editor) -> Vec<bool> {
    // fechado: o nível do `Alternar` fechado cujos filhos estão sendo pulados
    let mut fechado: Option<u8> = None;
    (0..ed.linhas())
        .map(|l| {
            let nv = ed.nivel(l);
            if fechado.is_some_and(|f| nv > f) {
                return false;
            }
            fechado = (l >= 1 && ed.tipo(l) == TipoBloco::Alternar && !ed.aberto(l)).then_some(nv);
            true
        })
        .collect()
}

/// Número de cada linha numerada, contado entre irmãos (mesmo nível) como `Editor::numero`;
/// 0 nas outras. A entrada começa na linha 0.
pub fn numeros(blocos: impl Iterator<Item = (TipoBloco, u8)>) -> Vec<usize> {
    let mut cont = [0usize; 8];
    blocos
        .map(|(t, nv)| {
            let nv = usize::from(nv).min(cont.len() - 1);
            // um bloco de nível menor interrompe as sequências mais fundas
            cont[nv + 1..].fill(0);
            cont[nv] = if t == TipoBloco::Numerada { cont[nv] + 1 } else { 0 };
            if t == TipoBloco::Numerada { cont[nv] } else { 0 }
        })
        .collect()
}

/// Marcador da lista por nível: •, ◦, ▪ e de novo.
pub fn marcador(nivel: u8) -> &'static str {
    ["•", "◦", "▪"][usize::from(nivel) % 3]
}

/// A linha visível mais próxima de `linha` (sem contá-la), para baixo ou para cima.
pub fn vizinha_visivel(vis: &[bool], linha: usize, desce: bool) -> Option<usize> {
    if desce {
        (linha + 1..vis.len()).find(|&l| vis[l])
    } else {
        (0..linha).rev().find(|&l| vis[l])
    }
}

/// Se `p` caiu numa linha escondida (seta para o lado, apagar), põe numa visível: para a
/// frente, no começo da próxima; para trás, no fim da anterior (o próprio `Alternar`).
pub fn tirar_do_escondido(ed: &Editor, p: Pos, para_frente: bool) -> Pos {
    let vis = visiveis(ed);
    if vis.get(p.linha).copied().unwrap_or(true) {
        return p;
    }
    let fim = |l: usize| Pos { linha: l, car: ed.texto(l).chars().count() };
    if para_frente {
        vizinha_visivel(&vis, p.linha, true).map_or_else(|| vizinha_visivel(&vis, p.linha, false).map_or(p, fim), |l| Pos { linha: l, car: 0 })
    } else {
        vizinha_visivel(&vis, p.linha, false).map_or(p, fim)
    }
}

/// A seta do `Alternar`: ▸ fechado, ▾ aberto, centrada em (cx, cy).
pub fn seta(r: &mut Renderer, cx: f32, cy: f32, aberto: bool, cor: Color) {
    let s = r.scale;
    let p = |dx: f32, dy: f32| (cx + dx * s, cy + dy * s);
    if aberto {
        r.fill_poly(&[p(-4.5, -2.5), p(4.5, -2.5), p(0.0, 3.0)], cor);
    } else {
        r.fill_poly(&[p(-2.5, -4.5), p(3.0, 0.0), p(-2.5, 4.5)], cor);
    }
}

/// Linhas da barra lateral: (índice em `paginas`, profundidade, tem subpáginas). Subpáginas
/// vêm logo abaixo do pai, na ordem da lista; as de uma página recolhida não entram. Pai
/// que não existe (ou ciclo) vale como página solta.
pub fn arvore(paginas: &[Pagina], recolhidas: &HashSet<String>) -> Vec<(usize, u8, bool)> {
    let indice: HashMap<&str, usize> = paginas.iter().enumerate().map(|(i, p)| (p.id.as_str(), i)).collect();
    let pai_de = |i: usize| paginas[i].pai.as_deref().and_then(|p| indice.get(p).copied()).filter(|&j| j != i);
    let mut filhos = vec![Vec::new(); paginas.len()];
    for i in 0..paginas.len() {
        if let Some(j) = pai_de(i) {
            filhos[j].push(i);
        }
    }
    let mut saida = Vec::new();
    let mut visto = vec![false; paginas.len()];
    // quem não tem pai achável começa uma árvore; o que sobrar está num ciclo: a primeira de cada vira raiz
    let mut raizes: Vec<usize> = (0..paginas.len()).filter(|&i| pai_de(i).is_none()).collect();
    while !raizes.is_empty() {
        for raiz in raizes {
            // (página, profundidade, escondida)
            let mut pilha = vec![(raiz, 0u8, false)];
            while let Some((i, prof, oculta)) = pilha.pop() {
                if std::mem::replace(&mut visto[i], true) {
                    continue;
                }
                if !oculta {
                    saida.push((i, prof, !filhos[i].is_empty()));
                }
                let esconde = oculta || recolhidas.contains(&paginas[i].id);
                pilha.extend(filhos[i].iter().rev().map(|&f| (f, prof.saturating_add(1), esconde)));
            }
        }
        raizes = (0..paginas.len()).filter(|&i| !visto[i]).take(1).collect();
    }
    saida
}

/// Ids de todas as subpáginas (filhas, netas...) de `id`; o próprio `id` fica de fora.
pub fn descendentes(paginas: &[Pagina], id: &str) -> Vec<String> {
    let mut fora = vec![id.to_string()];
    let mut i = 0;
    while i < fora.len() {
        let pai = fora[i].clone();
        for p in paginas.iter().filter(|p| p.pai.as_deref() == Some(pai.as_str())) {
            if !fora.contains(&p.id) {
                fora.push(p.id.clone());
            }
        }
        i += 1;
    }
    fora.remove(0);
    fora
}

/// Ids dos pais de `id`, do mais próximo ao mais longe.
pub fn ancestrais(paginas: &[Pagina], id: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    let mut atual = id.to_string();
    while let Some(pai) = paginas.iter().find(|p| p.id == atual).and_then(|p| p.pai.clone()) {
        if pai == id || v.contains(&pai) {
            break;
        }
        v.push(pai.clone());
        atual = pai;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paginas::modelo::Bloco;
    use TipoBloco::{Alternar, Codigo, Marcador, Numerada, Paragrafo};

    fn editor(blocos: &[(TipoBloco, u8, bool)]) -> Editor {
        let blocos = blocos.iter().map(|&(tipo, nivel, aberto)| Bloco { tipo, nivel, aberto, texto: "x".into(), ..Default::default() }).collect();
        Editor::novo(Pagina { id: "p".into(), blocos, ..Default::default() })
    }

    fn pg(id: &str, pai: Option<&str>) -> Pagina {
        Pagina { id: id.into(), pai: pai.map(Into::into), ..Default::default() }
    }

    #[test]
    fn visiveis_igual_ao_do_editor() {
        // fechado com netos, aberto dentro de fechado, fechado dentro de aberto, irmão depois
        let ed = editor(&[
            (Alternar, 0, false),
            (Paragrafo, 1, false),
            (Alternar, 1, true),
            (Paragrafo, 2, false),
            (Paragrafo, 0, false),
            (Alternar, 0, true),
            (Alternar, 1, false),
            (Paragrafo, 2, false),
            (Paragrafo, 1, false),
            (Paragrafo, 0, false),
        ]);
        let v = visiveis(&ed);
        assert_eq!(v.len(), ed.linhas());
        for l in 0..ed.linhas() {
            assert_eq!(v[l], ed.visivel(l), "linha {l}");
        }
        assert_eq!(v, [true, true, false, false, false, true, true, true, false, true, true]);
    }

    #[test]
    fn numeros_por_nivel_igual_ao_do_editor() {
        let ed = editor(&[
            (Numerada, 0, false),
            (Numerada, 1, false),
            (Numerada, 1, false),
            (Numerada, 2, false),
            (Numerada, 0, false),
            (Numerada, 1, false),
            (Marcador, 1, false),
            (Numerada, 1, false),
            (Numerada, 0, false),
            (Paragrafo, 0, false),
            (Numerada, 0, false),
        ]);
        let n = numeros((0..ed.linhas()).map(|l| (ed.tipo(l), ed.nivel(l))));
        for l in 1..ed.linhas() {
            assert_eq!(n[l], if ed.tipo(l) == Numerada { ed.numero(l) } else { 0 }, "linha {l}");
        }
        assert_eq!(n[1..], [1, 1, 2, 1, 2, 1, 0, 1, 3, 0, 1]);
    }

    #[test]
    fn marcadores_e_pular_linhas_escondidas() {
        assert_eq!([marcador(0), marcador(1), marcador(2), marcador(3)], ["•", "◦", "▪", "•"]);
        let ed = editor(&[(Alternar, 0, false), (Paragrafo, 1, false), (Paragrafo, 1, false), (Paragrafo, 0, false)]);
        let vis = visiveis(&ed);
        assert_eq!(vizinha_visivel(&vis, 1, true), Some(4));
        assert_eq!(vizinha_visivel(&vis, 4, false), Some(1));
        assert_eq!(vizinha_visivel(&vis, 0, false), None);
        // cursor que caiu num filho escondido: para a frente vai ao próximo, para trás ao fim do alternar
        assert_eq!(tirar_do_escondido(&ed, Pos { linha: 2, car: 1 }, true), Pos { linha: 4, car: 0 });
        assert_eq!(tirar_do_escondido(&ed, Pos { linha: 3, car: 0 }, false), Pos { linha: 1, car: 1 });
        assert_eq!(tirar_do_escondido(&ed, Pos { linha: 4, car: 1 }, false), Pos { linha: 4, car: 1 });
        // escondido até o fim: volta ao alternar
        let ed = editor(&[(Alternar, 0, false), (Paragrafo, 1, false)]);
        assert_eq!(tirar_do_escondido(&ed, Pos { linha: 2, car: 0 }, true), Pos { linha: 1, car: 1 });
    }

    #[test]
    fn medidas_do_codigo_ligam_a_caixa() {
        assert_eq!(medidas(Codigo, false, true).baixo, 0.0);
        assert_eq!(medidas(Codigo, true, true).topo, 0.0);
        assert!(medidas(Codigo, true, false).baixo > 0.0 && medidas(Codigo, false, false).topo > 0.0);
        assert_eq!(medidas(Paragrafo, false, false), Medidas::default());
    }

    #[test]
    fn arvore_aninha_recolhe_e_ignora_pai_inexistente_e_ciclo() {
        let ps = [pg("a", None), pg("b", Some("a")), pg("c", None), pg("d", Some("b")), pg("e", Some("a")), pg("f", Some("sumiu"))];
        let todas = arvore(&ps, &HashSet::new());
        assert_eq!(todas, [(0, 0, true), (1, 1, true), (3, 2, false), (4, 1, false), (2, 0, false), (5, 0, false)]);
        // recolher "a" esconde b, d e e; recolher "b" esconde só d
        let a: HashSet<String> = ["a".to_string()].into();
        assert_eq!(arvore(&ps, &a), [(0, 0, true), (2, 0, false), (5, 0, false)]);
        let b: HashSet<String> = ["b".to_string()].into();
        assert_eq!(arvore(&ps, &b).iter().map(|t| t.0).collect::<Vec<_>>(), [0, 1, 4, 2, 5]);
        // sem pai nenhum a lista é igual à de antes
        let soltas = [pg("x", None), pg("y", None)];
        assert_eq!(arvore(&soltas, &HashSet::new()), [(0, 0, false), (1, 0, false)]);
        // ciclo e pai de si mesmo não somem nem travam
        let ciclo = [pg("a", Some("b")), pg("b", Some("a")), pg("c", Some("c"))];
        let t = arvore(&ciclo, &HashSet::new());
        assert_eq!(t.len(), 3);
    }

    #[test]
    fn descendentes_e_ancestrais() {
        let ps = [pg("a", None), pg("b", Some("a")), pg("c", None), pg("d", Some("b")), pg("e", Some("d"))];
        assert_eq!(descendentes(&ps, "a"), ["b", "d", "e"]);
        assert_eq!(descendentes(&ps, "d"), ["e"]);
        assert!(descendentes(&ps, "c").is_empty());
        assert_eq!(ancestrais(&ps, "e"), ["d", "b", "a"]);
        assert!(ancestrais(&ps, "a").is_empty());
        let ciclo = [pg("a", Some("b")), pg("b", Some("a"))];
        assert_eq!(ancestrais(&ciclo, "a"), ["b"]);
        assert_eq!(descendentes(&ciclo, "a"), ["b"]);
    }
}
