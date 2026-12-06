//! Grade com a linha do tempo: cada grupo de data tem um título na largura toda
//! e os seus cartões começam numa linha nova. Só contas, sem desenho, para dar
//! para testar.

/// Um grupo: primeiro item, quantos itens e o topo do título.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grupo {
    start: usize,
    len: usize,
    head_y: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GradeGrupos {
    cols: usize,
    tile_h: f32,
    head_h: f32,
    grupos: Vec<Grupo>,
    height: f32,
}

impl GradeGrupos {
    /// `sizes`: itens de cada grupo, em ordem; `top`: margem antes do primeiro título.
    pub fn new(sizes: &[usize], cols: usize, tile_h: f32, head_h: f32, top: f32) -> Self {
        let cols = cols.max(1);
        let mut grupos = Vec::with_capacity(sizes.len());
        let (mut start, mut y) = (0usize, top);
        for &len in sizes {
            grupos.push(Grupo { start, len, head_y: y });
            y += head_h + len.div_ceil(cols) as f32 * tile_h;
            start += len;
        }
        GradeGrupos { cols, tile_h, head_h, grupos, height: y }
    }

    /// Tamanhos dos grupos a partir dos inícios (`starts` crescente) e do total de itens.
    pub fn sizes(starts: &[usize], count: usize) -> Vec<usize> {
        starts.iter().enumerate().map(|(g, &s)| starts.get(g + 1).copied().unwrap_or(count).max(s).min(count).saturating_sub(s.min(count))).collect()
    }

    /// Altura total (com a margem de cima).
    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn count(&self) -> usize {
        self.grupos.last().map_or(0, |g| g.start + g.len)
    }

    /// Títulos: (primeiro item, quantos itens, topo do título).
    pub fn heads(&self) -> impl Iterator<Item = (usize, usize, f32)> + '_ {
        self.grupos.iter().map(|g| (g.start, g.len, g.head_y))
    }

    fn tiles_top(&self, g: &Grupo) -> f32 {
        g.head_y + self.head_h
    }

    fn rows(&self, g: &Grupo) -> usize {
        g.len.div_ceil(self.cols)
    }

    /// Grupo do item `i` (os vazios nunca contêm itens).
    fn group_of(&self, i: usize) -> Option<usize> {
        let g = self.grupos.partition_point(|g| g.start <= i).checked_sub(1)?;
        (i < self.grupos[g].start + self.grupos[g].len).then_some(g)
    }

    /// (grupo, linha dentro do grupo, coluna) do item `i`.
    pub fn cell(&self, i: usize) -> Option<(usize, usize, usize)> {
        let g = self.group_of(i)?;
        let local = i - self.grupos[g].start;
        Some((g, local / self.cols, local % self.cols))
    }

    /// Topo do cartão `i` e a coluna dele.
    pub fn pos(&self, i: usize) -> Option<(f32, usize)> {
        let (g, r, c) = self.cell(i)?;
        Some((self.tiles_top(&self.grupos[g]) + r as f32 * self.tile_h, c))
    }

    /// Topo que precisa aparecer para `i` ficar à vista: na primeira linha do grupo
    /// inclui o título, senão o título some ao subir com as setas.
    pub fn reveal_top(&self, i: usize) -> Option<f32> {
        let (g, r, _) = self.cell(i)?;
        Some(if r == 0 { self.grupos[g].head_y } else { self.pos(i)?.0 })
    }

    /// Itens com cartão entre `y0` e `y1` (faixa contínua de índices).
    pub fn visible(&self, y0: f32, y1: f32) -> std::ops::Range<usize> {
        // primeiro grupo que ainda não terminou em y0
        let g0 = self.grupos.partition_point(|g| self.tiles_top(g) + self.rows(g) as f32 * self.tile_h <= y0);
        let Some(a) = self.grupos.get(g0) else {
            let n = self.count();
            return n..n;
        };
        let r0 = ((y0 - self.tiles_top(a)) / self.tile_h).floor().max(0.0) as usize;
        let first = a.start + (r0 * self.cols).min(a.len);
        // último grupo cujo título começa antes de y1
        let Some(g1) = self.grupos.partition_point(|g| g.head_y < y1).checked_sub(1) else { return first..first };
        let b = &self.grupos[g1];
        let r1 = ((y1 - self.tiles_top(b)) / self.tile_h).ceil().max(0.0) as usize;
        let end = b.start + (r1 * self.cols).min(b.len);
        first..end.max(first)
    }

    /// Seta para cima: mesma coluna na linha de cima; passando de um grupo para o
    /// anterior vai para a coluna mais perto na última linha dele (como no Explorer).
    pub fn up(&self, i: usize) -> Option<usize> {
        let (g, r, c) = self.cell(i)?;
        if r > 0 {
            return Some(i - self.cols);
        }
        let p = self.grupos[..g].iter().rev().find(|p| p.len > 0)?;
        let last_row = self.rows(p) - 1;
        let row_len = p.len - last_row * self.cols;
        Some(p.start + last_row * self.cols + c.min(row_len - 1))
    }

    /// Seta para baixo: mesma coluna na linha de baixo (ou o último se ela é curta);
    /// passando para o próximo grupo vai para a coluna mais perto da primeira linha.
    pub fn down(&self, i: usize) -> Option<usize> {
        let (g, r, c) = self.cell(i)?;
        let cur = &self.grupos[g];
        if r + 1 < self.rows(cur) {
            return Some((i + self.cols).min(cur.start + cur.len - 1));
        }
        let n = self.grupos[g + 1..].iter().find(|n| n.len > 0)?;
        Some(n.start + c.min(n.len.min(self.cols) - 1))
    }

    /// Page Up/Down: anda `rows` linhas (para no começo/fim).
    pub fn page(&self, i: usize, rows: usize, down: bool) -> usize {
        let mut cur = i;
        for _ in 0..rows.max(1) {
            match if down { self.down(cur) } else { self.up(cur) } {
                Some(n) => cur = n,
                None => break,
            }
        }
        cur
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn um_grupo_so() {
        let g = GradeGrupos::new(&[10], 4, 100.0, 30.0, 6.0);
        assert_eq!(g.height(), 6.0 + 30.0 + 3.0 * 100.0);
        assert_eq!(g.pos(0), Some((36.0, 0)));
        assert_eq!(g.pos(5), Some((136.0, 1)));
        assert_eq!(g.pos(9), Some((236.0, 1)));
        assert_eq!(g.pos(10), None);
        assert_eq!(g.count(), 10);
        assert_eq!(g.down(5), Some(9));
        assert_eq!(g.down(6), Some(9)); // última linha curta: vai para o último
        assert_eq!(g.down(9), None);
        assert_eq!(g.up(9), Some(5));
        assert_eq!(g.up(2), None);
        assert_eq!(g.reveal_top(2), Some(6.0));
        assert_eq!(g.reveal_top(4), Some(136.0));
    }

    #[test]
    fn cada_grupo_comeca_numa_linha_nova() {
        // 5 itens em 4 colunas, depois 2, depois 4
        let g = GradeGrupos::new(&[5, 2, 4], 4, 100.0, 30.0, 0.0);
        assert_eq!(g.heads().collect::<Vec<_>>(), vec![(0, 5, 0.0), (5, 2, 230.0), (7, 4, 360.0)]);
        assert_eq!(g.pos(4), Some((130.0, 0)));
        assert_eq!(g.pos(5), Some((260.0, 0)));
        assert_eq!(g.pos(6), Some((260.0, 1)));
        assert_eq!(g.pos(7), Some((390.0, 0)));
        assert_eq!(g.height(), 490.0);
        assert_eq!(g.cell(8), Some((2, 0, 1)));
    }

    #[test]
    fn setas_entre_grupos_vao_para_a_coluna_mais_perto() {
        let g = GradeGrupos::new(&[5, 2, 4], 4, 100.0, 30.0, 0.0);
        // do 3 (linha 0, coluna 3) para baixo: linha 1 do grupo tem só o 4
        assert_eq!(g.down(3), Some(4));
        // do 4 para baixo: próximo grupo tem 2 itens, coluna 0
        assert_eq!(g.down(4), Some(5));
        // grupo 1 (2 itens) para baixo, coluna 1 -> coluna 1 do grupo 2
        assert_eq!(g.down(6), Some(8));
        // subir do 10 (coluna 3) para o grupo de 2 itens: o mais perto é a coluna 1
        assert_eq!(g.up(10), Some(6));
        assert_eq!(g.up(7), Some(5));
        // subir do 6 (coluna 1) para a última linha do grupo 0 (só o 4)
        assert_eq!(g.up(6), Some(4));
        assert_eq!(g.up(5), Some(4));
        assert_eq!(g.down(10), None);
        assert_eq!(g.page(0, 3, true), g.down(g.down(g.down(0).unwrap()).unwrap()).unwrap());
        assert_eq!(g.page(10, 99, false), 0);
        assert_eq!(g.page(10, 2, false), 4);
        assert_eq!(g.page(0, 5, false), 0);
    }

    #[test]
    fn grupos_vazios_so_tem_titulo() {
        let g = GradeGrupos::new(&[0, 3, 0, 2], 4, 100.0, 30.0, 0.0);
        assert_eq!(g.heads().collect::<Vec<_>>(), vec![(0, 0, 0.0), (0, 3, 30.0), (3, 0, 160.0), (3, 2, 190.0)]);
        assert_eq!(g.cell(0), Some((1, 0, 0)));
        assert_eq!(g.cell(3), Some((3, 0, 0)));
        assert_eq!(g.pos(3), Some((220.0, 0)));
        assert_eq!(g.down(2), Some(4)); // pula o grupo vazio
        assert_eq!(g.up(3), Some(0));
        assert_eq!(g.up(0), None);
        assert_eq!(g.height(), 320.0);
        let vazio = GradeGrupos::new(&[], 4, 100.0, 30.0, 0.0);
        assert_eq!(vazio.height(), 0.0);
        assert_eq!(vazio.visible(0.0, 500.0), 0..0);
        assert_eq!(vazio.pos(0), None);
        assert_eq!(vazio.count(), 0);
    }

    #[test]
    fn faixa_visivel() {
        let g = GradeGrupos::new(&[5, 2, 4], 4, 100.0, 30.0, 0.0);
        assert_eq!(g.visible(0.0, 1000.0), 0..11);
        assert_eq!(g.visible(0.0, 30.0), 0..0); // só o título
        assert_eq!(g.visible(0.0, 31.0), 0..4);
        assert_eq!(g.visible(131.0, 250.0), 4..5);
        // entre o fim do grupo 0 e o título do 1 não tem cartão
        assert_eq!(g.visible(230.0, 260.0), 5..5);
        assert_eq!(g.visible(240.0, 400.0), 5..11);
        assert_eq!(g.visible(500.0, 900.0), 11..11);
    }

    #[test]
    fn tamanhos_dos_inicios() {
        assert_eq!(GradeGrupos::sizes(&[0, 5, 7], 11), vec![5, 2, 4]);
        assert_eq!(GradeGrupos::sizes(&[0], 3), vec![3]);
        assert_eq!(GradeGrupos::sizes(&[], 3), Vec::<usize>::new());
        assert_eq!(GradeGrupos::sizes(&[0, 0, 2], 2), vec![0, 2, 0]);
    }
}
