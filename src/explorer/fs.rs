//! Sistema de arquivos para o explorador: a parte comum (itens, ordem e formatação).
//! Listar, pastas conhecidas e unidades ficam no arquivo de cada sistema.

use std::path::PathBuf;

pub use super::fs_sis::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cloud {
    /// Não está numa pasta do OneDrive.
    None,
    /// Só na nuvem: abrir baixa o arquivo.
    Online,
    /// Disponível neste PC.
    Local,
    /// "Sempre manter neste dispositivo".
    Pinned,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
    /// 100 ns desde 1601 (UTC).
    pub modified: u64,
    pub attrs: u32,
    pub ext: String,
    pub cloud: Cloud,
}

impl Entry {
    pub fn hidden(&self) -> bool {
        self.attrs & ATTR_HIDDEN != 0 || self.attrs & ATTR_SYSTEM != 0 && self.name.starts_with('$')
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Type,
    Size,
}

/// Pastas primeiro (menos por data, onde pastas e arquivos se misturam);
/// nomes em ordem "natural" (arquivo2 antes de arquivo10).
pub fn sort<'a>(items: &mut [Entry], key: SortKey, desc: bool, type_of: &dyn Fn(&Entry) -> &'a str) {
    items.sort_by(|a, b| {
        let dirs = b.is_dir.cmp(&a.is_dir);
        if key != SortKey::Modified && dirs != std::cmp::Ordering::Equal {
            return dirs;
        }
        let o = match key {
            SortKey::Name => natural_cmp(&a.name, &b.name),
            SortKey::Modified => a.modified.cmp(&b.modified),
            SortKey::Type => cmp_sem_caixa(type_of(a), type_of(b)).then_with(|| natural_cmp(&a.name, &b.name)),
            SortKey::Size => a.size.cmp(&b.size).then_with(|| natural_cmp(&a.name, &b.name)),
        };
        if desc {
            o.reverse()
        } else {
            o
        }
    });
}

/// Compara sem distinguir maiúsculas (sem alocar), com acento: "Árvore" cai entre
/// "Abacaxi" e "Zebra", como no Explorer.
fn cmp_sem_caixa(a: &str, b: &str) -> std::cmp::Ordering {
    a.chars().flat_map(char::to_lowercase).cmp(b.chars().flat_map(char::to_lowercase))
}

/// Letra minúscula sem acento: primeiro critério da ordenação natural.
fn letra_base(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    match c.to_lowercase().next().unwrap_or(c) {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        m => m,
    }
}

/// Ordenação natural: primeiro sem acento e sem caixa; só empata assim, o acento.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    natural_por(a, b, letra_base).then_with(|| natural_por(a, b, |c| c.to_lowercase().next().unwrap_or(c)))
}

fn natural_por(mut a: &str, mut b: &str, f: fn(char) -> char) -> std::cmp::Ordering {
    // o número do começo e o resto (sem alocar: isto roda milhões de vezes numa pasta grande)
    fn numero(s: &str) -> (&str, &str) {
        s.split_at(s.bytes().take_while(u8::is_ascii_digit).count())
    }
    loop {
        match (a.chars().next(), b.chars().next()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let ((na, ra), (nb, rb)) = (numero(a), numero(b));
                (a, b) = (ra, rb);
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                if f(x) != f(y) {
                    return f(x).cmp(&f(y));
                }
                (a, b) = (&a[x.len_utf8()..], &b[y.len_utf8()..]);
            }
        }
    }
}

/// O nome (já em minúsculas) bate com a busca? Com `*` ou `?` o nome inteiro precisa
/// bater ("*.pdf"); sem eles, basta conter.
pub fn casa_busca(nome: &str, busca: &str) -> bool {
    if !busca.contains(['*', '?']) {
        return nome.contains(busca);
    }
    let (n, b): (Vec<char>, Vec<char>) = (nome.chars().collect(), busca.chars().collect());
    let (mut i, mut j) = (0, 0);
    let mut volta = None; // último `*`: (posição depois dele, até onde ele já engoliu)
    while i < n.len() {
        if b.get(j) == Some(&'*') {
            j += 1;
            volta = Some((j, i));
        } else if b.get(j).is_some_and(|c| *c == '?' || *c == n[i]) {
            (i, j) = (i + 1, j + 1);
        } else if let Some((depois, ate)) = volta {
            volta = Some((depois, ate + 1));
            (i, j) = (ate + 1, depois);
        } else {
            return false;
        }
    }
    b[j..].iter().all(|c| *c == '*')
}

pub fn size_text(n: u64) -> String {
    let units = ["bytes", "KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} bytes");
    }
    let mut v = n as f64;
    let mut u = 0;
    // compara já arredondado: 1023,998 KB sai como "1,0 MB", não "1024 KB"
    while v.round() >= 1024.0 && u < units.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    let s = if v < 10.0 { format!("{v:.1}") } else { format!("{v:.0}") };
    format!("{} {}", s.replace('.', ","), units[u])
}

/// Agora como FILETIME (100 ns desde 1601, UTC).
pub fn now_ft() -> u64 {
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64 / 100).unwrap_or(0);
    unix + 116_444_736_000_000_000
}

/// Dias desde 1970-01-01 (calendário civil).
pub(super) fn days(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

const MONTHS: [&str; 12] = ["Janeiro", "Fevereiro", "Março", "Abril", "Maio", "Junho", "Julho", "Agosto", "Setembro", "Outubro", "Novembro", "Dezembro"];

/// Grupo da linha do tempo: "Hoje", "Ontem", "Esta semana", "Semana passada",
/// "Este mês", "Mês passado", o nome do mês (este ano) ou o ano.
pub fn date_group(file: (i32, u32, u32), today: (i32, u32, u32)) -> String {
    let (fd, td) = (days(file.0, file.1, file.2), days(today.0, today.1, today.2));
    let diff = td - fd;
    let dow = (td + 3).rem_euclid(7); // 0 = segunda
    let label = if diff <= 0 {
        "Hoje"
    } else if diff == 1 {
        "Ontem"
    } else if diff <= dow {
        "Esta semana"
    } else if diff <= dow + 7 {
        "Semana passada"
    } else if file.0 == today.0 && file.1 == today.1 {
        "Este mês"
    } else if (today.1 == 1 && file.0 == today.0 - 1 && file.1 == 12) || (file.0 == today.0 && file.1 + 1 == today.1) {
        "Mês passado"
    } else if file.0 == today.0 {
        return MONTHS[(file.1.clamp(1, 12) - 1) as usize].to_string();
    } else {
        return file.0.to_string();
    };
    label.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mede ordenar 100 mil itens e listar uma pasta grande do próprio sistema:
    /// `cargo test --release mede_pasta_grande -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn mede_pasta_grande() {
        let exts = ["txt", "png", "docx", "rs", "pdf"];
        // embaralhado sempre igual
        let base: Vec<Entry> = (0..100_000u64)
            .map(|i| {
                let r = i.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
                let ext = exts[(r % 5) as usize];
                let name = format!("Relatório {} parte {}.{ext}", r % 5000, r % 97);
                Entry { path: PathBuf::from(r"C:\Dados").join(&name), name, is_dir: r % 11 == 0, size: r, modified: r * 77, attrs: 0, ext: ext.into(), cloud: Cloud::None }
            })
            .collect();
        let melhor = |f: &mut dyn FnMut()| (0..3).map(|_| { let t = std::time::Instant::now(); f(); t.elapsed() }).min().unwrap();
        for k in [SortKey::Name, SortKey::Modified, SortKey::Type, SortKey::Size] {
            let mut v = base.clone();
            let t = (0..3).map(|_| { v.clone_from(&base); let t = std::time::Instant::now(); sort(&mut v, k, false, &|e| exts.iter().find(|x| **x == e.ext).unwrap()); t.elapsed() }).min().unwrap();
            println!("ordenar por {k:?}: {t:?}");
        }
        let d = PathBuf::from(if cfg!(windows) { r"C:\Windows\WinSxS" } else { "/usr/bin" });
        for roots in [vec![], vec![PathBuf::from(r"C:\Users\x\OneDrive"), PathBuf::from(r"C:\Users\x\OneDrive - Empresa")]] {
            let mut n = 0;
            let t = melhor(&mut || n = list(&d, &roots).map_or(0, |l| l.len()));
            println!("listar {n} itens com {} contas do OneDrive: {t:?}", roots.len());
        }
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["arquivo10", "Arquivo2", "arquivo1", "b"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["arquivo1", "Arquivo2", "arquivo10", "b"]);
        // acento não joga a letra para o fim
        let mut v = vec!["Zebra.txt", "Árvore.txt", "Abacaxi.txt"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["Abacaxi.txt", "Árvore.txt", "Zebra.txt"]);
    }

    #[test]
    fn natural_com_numeros() {
        use std::cmp::Ordering::*;
        // maior que qualquer inteiro, zeros na frente, acento depois do número
        for (a, b, o) in [("v007", "v7", Equal), ("a99999999999999999999999", "a100000000000000000000000", Less), ("1é", "1f", Less), ("a1b2", "a1b10", Less), ("a1", "a", Greater), ("10", "9a", Greater)] {
            assert_eq!(natural_cmp(a, b), o, "{a} {b}");
            assert_eq!(natural_cmp(b, a), o.reverse(), "{b} {a}");
        }
    }

    #[test]
    fn busca_com_curinga() {
        for (n, b, r) in [("relatório.pdf", "tóri", true), ("a.pdf", "*.pdf", true), ("a.pdf.txt", "*.pdf", false), ("foto12.jpg", "foto??.*", true), ("foto1.jpg", "foto??.*", false), ("aab", "*ab", true), ("", "*", true), ("x", "", true), ("abc", "a*", true), ("abc", "a*d", false)] {
            assert_eq!(casa_busca(n, b), r, "{n} {b}");
        }
    }

    #[test]
    fn size_text_arredonda_a_unidade() {
        assert_eq!(size_text(1_048_570), "1,0 MB");
        assert_eq!(size_text(1536), "1,5 KB");
    }

    #[test]
    fn date_sort_mixes_folders() {
        let e = |name: &str, is_dir: bool, modified: u64| Entry { name: name.into(), path: name.into(), is_dir, size: 0, modified, attrs: 0, ext: String::new(), cloud: Cloud::None };
        let mut v = vec![e("velha", true, 1), e("novo.txt", false, 3), e("meio", true, 2)];
        sort(&mut v, SortKey::Modified, true, &|_| "");
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["novo.txt", "meio", "velha"]);
        sort(&mut v, SortKey::Name, false, &|_| "");
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["meio", "velha", "novo.txt"]);
    }

    #[test]
    fn timeline() {
        // 2026-12-05 é sábado
        let t = (2026, 12, 5);
        assert_eq!(date_group((2026, 12, 5), t), "Hoje");
        assert_eq!(date_group((2026, 12, 4), t), "Ontem");
        assert_eq!(date_group((2026, 11, 30), t), "Esta semana");
        assert_eq!(date_group((2026, 11, 29), t), "Semana passada");
        assert_eq!(date_group((2026, 11, 23), t), "Semana passada");
        assert_eq!(date_group((2026, 11, 22), t), "Mês passado");
        assert_eq!(date_group((2026, 3, 1), t), "Março");
        assert_eq!(date_group((2024, 3, 1), t), "2024");
        assert_eq!(date_group((2026, 1, 20), (2026, 1, 28)), "Semana passada");
        assert_eq!(date_group((2025, 12, 2), (2026, 1, 28)), "Mês passado");
    }

    #[test]
    fn sizes() {
        assert_eq!(size_text(512), "512 bytes");
        assert_eq!(size_text(1536), "1,5 KB");
        assert_eq!(size_text(50 * 1024 * 1024), "50 MB");
    }
}
