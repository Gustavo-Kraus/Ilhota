//! Modo mapa: os itens da pasta em blocos do tamanho do que ocupam no disco. São os mesmos
//! itens da lista (`Hit::Row` e índices de `view`), então menu, arrastar e excluir valem aqui.

use super::*;
use crate::render::{with_alpha, Align};

/// Bloco menor que isso (em pontos quadrados) não dá para ver nem clicar: entra no "menores".
const MENOR: f32 = 480.0;

impl Explorer {
    /// O mapa está à mostra?
    pub(super) fn no_mapa(&self) -> bool {
        self.mapa && self.pode_mapa()
    }

    /// Busca nas subpastas, celular, modo de escolha e "Este Computador" ficam no modo normal.
    pub(super) fn pode_mapa(&self) -> bool {
        self.deep.is_none() && self.pick.is_none() && self.path.as_deref().is_some_and(|p| !fs::is_shell(p))
    }

    pub(super) fn alternar_mapa(&mut self) {
        if !self.pode_mapa() {
            return;
        }
        self.mapa = !self.mapa;
        self.scroll = 0.0;
        // a conta da lista para num limite: a do mapa recomeça sem ele
        if let Some(c) = self.sizes_job.take() {
            c.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.icones_de_novo();
        self.resort();
        self.start_sizes();
        self.ensure_visible();
        self.invalidate();
    }

    /// Ainda somando as pastas?
    pub(super) fn medindo(&self) -> bool {
        self.sizes_job.as_ref().is_some_and(|j| std::sync::Arc::strong_count(j) > 1)
    }

    /// Quanto o item ocupa neste disco (o que só está na nuvem não ocupa).
    pub(super) fn peso(&self, e: &Entry) -> u64 {
        if e.is_dir {
            sizes::get(&e.path).map_or(0, |z| z.disco)
        } else if e.cloud == Cloud::Online {
            0
        } else {
            e.size
        }
    }

    /// Barra de status: o bloco embaixo do mouse, ou o total.
    pub(super) fn texto_do_mapa(&self) -> String {
        let total: u64 = self.view.iter().map(|&k| self.peso(&self.all[k])).sum();
        if let Some(e) = self.hover.and_then(|h| if let Hit::Row(i) = h { self.view.get(i) } else { None }).map(|&k| &self.all[k]) {
            let p = self.peso(e);
            return format!("{}   ·   {}   ·   {:.0}% do que está aqui", e.name, fs::size_text(p), p as f64 * 100.0 / total.max(1) as f64);
        }
        let mut t = format!("{}   ·   {} no disco", plural(self.view.len(), "item", "itens"), fs::size_text(total));
        if self.medindo() {
            t.push_str("   ·   Medindo as pastas…");
        } else if self.busca().vazia() {
            // na raiz dá para saber quanto ficou de fora (pastas sem permissão)
            let d = self.side_drives.iter().find(|d| d.total > 0 && self.path.as_ref() == Some(&d.root));
            let fora = d.map_or(0, |d| d.total.saturating_sub(d.free).saturating_sub(total));
            if fora > 1 << 30 {
                t.push_str(&format!("   ·   {} sem acesso ou do sistema", fs::size_text(fora)));
            }
        }
        t
    }

    /// Seta no mapa: o bloco mais perto naquela direção.
    pub(super) fn bloco_vizinho(&self, dx: f32, dy: f32) -> Option<usize> {
        let Some((i, a)) = self.mapa_lugares.iter().find(|(i, _)| Some(*i) == self.sel).copied() else {
            return self.mapa_lugares.first().map(|b| b.0);
        };
        let meio = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let (ax, ay) = meio(a);
        let custo = |r: Rect| {
            let (x, y) = meio(r);
            let (x, y) = (x - ax, y - ay);
            let frente = x * dx + y * dy;
            (frente > 1.0).then(|| frente + 2.0 * (x * dy + y * dx).abs())
        };
        let perto = self.mapa_lugares.iter().filter_map(|(i, r)| Some((*i, custo(*r)?))).min_by(|a, b| a.1.total_cmp(&b.1));
        Some(perto.map_or(i, |p| p.0))
    }

    pub(super) fn desenhar_mapa(&mut self, l: &Layout, soltando: Option<&PathBuf>, hits: &mut Vec<(Rect, Hit)>, drop_map: &mut Vec<(Rect, PathBuf)>) {
        let s = self.s;
        let (fg, dim, accent, fundo) = (self.pal.fg, self.pal.dim, self.pal.accent, self.pal.panel);
        self.mapa_lugares.clear();
        let area = Rect::new(l.list.x + 8.0 * s, l.list.y + 8.0 * s, l.list.w - 16.0 * s, l.list.h - 14.0 * s);
        // shortcut: refaz a conta a cada desenho; guardar o resultado se pastas com dezenas de milhares de itens engasgarem
        let mut v: Vec<(usize, u64)> = self.view.iter().enumerate().map(|(i, &k)| (i, self.peso(&self.all[k]))).collect();
        v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        let total: u64 = v.iter().map(|x| x.1).sum();
        if v.is_empty() || area.w <= 0.0 || area.h <= 0.0 {
            return;
        }
        if total == 0 {
            let t = if self.medindo() { "Medindo as pastas…" } else { "Nada aqui ocupa espaço neste disco" };
            return self.r.text(t, Rect::new(l.list.x, l.list.y + 40.0 * s, l.list.w, 30.0 * s), 13.0 * s, dim, Align::Center, false);
        }
        let minimo = total as f64 * (MENOR * s * s / (area.w * area.h)) as f64;
        let corte = v.partition_point(|x| x.1 as f64 >= minimo);
        let (n_resto, resto) = (v.len() - corte, v[corte..].iter().map(|x| x.1).sum::<u64>());
        let mut blocos: Vec<(Option<usize>, u64)> = v[..corte].iter().map(|x| (Some(x.0), x.1)).collect();
        if resto > 0 {
            blocos.insert(blocos.partition_point(|b| b.1 >= resto), (None, resto));
        }
        let maior = blocos[0].1 as f32;
        let lugares = ladrilhos(&blocos.iter().map(|b| b.1 as f64).collect::<Vec<_>>(), area);
        for (&(item, peso), lugar) in blocos.iter().zip(lugares) {
            let r = Rect::new(lugar.x + 1.5 * s, lugar.y + 1.5 * s, lugar.w - 3.0 * s, lugar.h - 3.0 * s);
            if r.w <= 0.0 || r.h <= 0.0 {
                continue;
            }
            let raio = (6.0 * s).min(r.w.min(r.h) / 3.0);
            let Some(i) = item else {
                self.r.round_rect(r, raio, mistura(fundo, fg, 0.08));
                if r.w > 70.0 * s && r.h > 24.0 * s {
                    let t = format!("+{} · {}", plural(n_resto, "menor", "menores"), fs::size_text(resto));
                    self.r.text(&t, Rect::new(r.x + 8.0 * s, r.y + 4.0 * s, r.w - 16.0 * s, 18.0 * s), 11.5 * s, dim, Align::Left, false);
                }
                continue;
            };
            let e = self.all[self.view[i]].clone();
            let em_cima = self.hover == Some(Hit::Row(i));
            // quanto maior, mais forte a cor
            let forca = 0.20 + 0.30 * (peso as f32 / maior).sqrt() + if em_cima { 0.12 } else { 0.0 };
            let tom = if e.is_dir { cor_da_pasta(&e.name) } else { filtros::cor_do_tipo(&e).unwrap_or([0.62, 0.66, 0.74, 1.0]) };
            let cor = mistura(fundo, tom, forca);
            if self.multi.contains(&i) || soltando == Some(&e.path) {
                self.r.round_rect(r, raio, if self.sel == Some(i) { fg } else { accent });
                let b = (2.0 * s).min(r.w.min(r.h) / 3.0);
                self.r.round_rect(Rect::new(r.x + b, r.y + b, r.w - 2.0 * b, r.h - 2.0 * b), (raio - b).max(0.0), cor);
            } else {
                self.r.round_rect(r, raio, cor);
            }
            if r.w > 46.0 * s && r.h > 24.0 * s {
                let mut x = r.x + 8.0 * s;
                if r.w > 96.0 * s {
                    let key = desenho::icon_key(&e);
                    self.pedir_icone(&key, &e.path, e.is_dir, None);
                    self.desenhar_icone(&key, Rect::new(x, r.y + 6.0 * s, 16.0 * s, 16.0 * s), if e.hidden() { 0.5 } else { 1.0 });
                    x += 22.0 * s;
                }
                let grande = r.w > 180.0 * s && r.h > 90.0 * s;
                self.r.text(&e.name, Rect::new(x, r.y + 5.0 * s, r.x + r.w - 6.0 * s - x, 18.0 * s), if grande { 13.0 } else { 11.5 } * s, fg, Align::Left, grande);
                if r.h > 42.0 * s {
                    let parcial = e.is_dir && sizes::get(&e.path).is_some_and(|z| !z.complete);
                    let t = format!("{}{}", if parcial { "+" } else { "" }, fs::size_text(peso));
                    self.r.text(&t, Rect::new(r.x + 8.0 * s, r.y + 24.0 * s, r.w - 14.0 * s, 16.0 * s), 11.5 * s, with_alpha(fg, 0.72), Align::Left, false);
                }
            }
            if let Some(c) = batch::tag_of(&e.path).filter(|_| r.w > 20.0 * s && r.h > 20.0 * s) {
                self.r.circle(r.x + r.w - 9.0 * s, r.y + r.h - 9.0 * s, 4.0 * s, batch::TAGS[c as usize].1);
            }
            self.mapa_lugares.push((i, r));
            hits.push((r, Hit::Row(i)));
            if e.is_dir {
                drop_map.push((r, e.path));
            }
        }
        // renomear: o bloco pode ser menor que o nome (ou estar entre os menores)
        if let Some(Edit::Rename(i)) = self.edit {
            let visto = self.mapa_lugares.iter().any(|x| x.0 == i);
            let b = self.mapa_lugares.iter().find(|x| x.0 == i).map_or(Rect::new(area.x, area.y + area.h, 0.0, 0.0), |x| x.1);
            let w = b.w.max(260.0 * s).min(area.w);
            let caixa = Rect::new(b.x.min(area.x + area.w - w), b.y.min(area.y + area.h - 28.0 * s), w, 28.0 * s);
            // sem bloco à vista, diz de quem é a caixa: embaixo dela está o bloco de outro
            if let Some(e) = self.view.get(i).filter(|_| !visto).map(|&k| &self.all[k]) {
                let t = format!("Renomear {}", e.name);
                let aviso = Rect::new(caixa.x, caixa.y - 24.0 * s, caixa.w, 26.0 * s);
                self.r.round_rect(aviso, 5.0 * s, mistura(fundo, accent, 0.35));
                self.r.text(&t, Rect::new(aviso.x + 8.0 * s, aviso.y, aviso.w - 16.0 * s, 24.0 * s), 11.5 * s, fg, Align::Left, true);
            }
            self.r.round_rect(caixa, 5.0 * s, mistura(fundo, [0.0, 0.0, 0.0, 1.0], 0.6));
            self.r.round_rect(Rect::new(caixa.x, caixa.y + caixa.h - 2.0 * s, caixa.w, 2.0 * s), s, accent);
            desenho::draw_edit(&mut self.r, &self.text, self.caret, Rect::new(caixa.x + 8.0 * s, caixa.y, caixa.w - 16.0 * s, caixa.h), 12.5 * s, fg, accent, false);
            hits.push((caixa, Hit::Row(i)));
        }
    }
}

/// Cada pasta tem sempre a mesma cor, tirada do nome: numa cor só, os blocos se confundem.
fn cor_da_pasta(nome: &str) -> Color {
    const TONS: [Color; 7] = [[0.36, 0.62, 1.0, 1.0], [0.62, 0.50, 1.0, 1.0], [0.26, 0.78, 0.70, 1.0], [0.96, 0.52, 0.66, 1.0], [1.0, 0.66, 0.34, 1.0], [0.48, 0.80, 0.42, 1.0], [0.34, 0.76, 0.94, 1.0]];
    let h = nome.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    TONS[(h ^ (h >> 15)) as usize % TONS.len()]
}

fn mistura(a: Color, b: Color, t: f32) -> Color {
    let m = |k: usize| a[k] + (b[k] - a[k]) * t;
    [m(0), m(1), m(2), 1.0]
}

/// Divide `r` em retângulos com área proporcional a cada peso (do maior para o menor, todos
/// acima de zero), o mais quadrados que der: cada faixa cresce enquanto o pior dela melhora.
fn ladrilhos(pesos: &[f64], r: Rect) -> Vec<Rect> {
    let (mut x, mut y, mut w, mut h) = (r.x as f64, r.y as f64, r.w as f64, r.h as f64);
    let escala = w * h / pesos.iter().sum::<f64>();
    let areas: Vec<f64> = pesos.iter().map(|p| p * escala).collect();
    let mut fora = Vec::with_capacity(areas.len());
    let mut i = 0;
    while i < areas.len() {
        let lado = w.min(h).max(1e-6);
        let (mut j, mut soma, mut pior) = (i, 0.0, f64::INFINITY);
        while j < areas.len() {
            let grossura = (soma + areas[j]) / lado;
            let p = (areas[i] / (grossura * grossura)).max(grossura * grossura / areas[j]);
            if p > pior {
                break;
            }
            (soma, pior, j) = (soma + areas[j], p, j + 1);
        }
        let grossura = soma / lado;
        let mut ao_longo = 0.0;
        for a in &areas[i..j] {
            let c = a / grossura;
            let (bx, by, bw, bh) = if w >= h { (x, y + ao_longo, grossura, c) } else { (x + ao_longo, y, c, grossura) };
            fora.push(Rect::new(bx as f32, by as f32, bw as f32, bh as f32));
            ao_longo += c;
        }
        if w >= h {
            (x, w) = (x + grossura, w - grossura);
        } else {
            (y, h) = (y + grossura, h - grossura);
        }
        i = j;
    }
    fora
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocos_proporcionais_dentro_e_sem_sobrepor() {
        let area = Rect::new(10.0, 20.0, 600.0, 400.0);
        for pesos in [vec![5.0], vec![600.0, 600.0, 400.0, 300.0, 200.0, 200.0, 100.0], vec![1e12, 3e9, 2e9, 2e9, 1e9], vec![1.0; 90]] {
            let total: f64 = pesos.iter().sum();
            let b = ladrilhos(&pesos, area);
            assert_eq!(b.len(), pesos.len());
            for (k, r) in b.iter().enumerate() {
                let certo = pesos[k] / total * 240_000.0;
                assert!(((r.w * r.h) as f64 - certo).abs() < 1.0 + certo * 0.01, "{k}: {} no lugar de {certo}", r.w * r.h);
                assert!(r.x >= 9.9 && r.y >= 19.9 && r.x + r.w <= 610.1 && r.y + r.h <= 420.1);
                for o in &b[..k] {
                    let (lx, ly) = ((r.x + r.w).min(o.x + o.w) - r.x.max(o.x), (r.y + r.h).min(o.y + o.h) - r.y.max(o.y));
                    assert!(lx < 0.1 || ly < 0.1, "sobrepôs");
                }
            }
        }
        assert!(ladrilhos(&[], area).is_empty());
    }
}
