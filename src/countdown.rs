//! Contagem regressiva: "Férias=2026-12-20 | Aniversário da mãe=05/12".
//! Data com ano = uma vez; só dia/mês = todo ano. Puro: sem nada do sistema.

/// (nome, dias que faltam). 0 = hoje.
pub type Left = (String, i64);

/// Dias desde 1970-01-01 (calendário gregoriano).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Confere se o dia existe no mês (31/04 e 29/02 de ano comum não existem).
/// Sem ano (y = 0) usa 2000, que é bissexto, para aceitar 29/02 de aniversário.
fn valid(y: i64, m: i64, d: i64) -> bool {
    let ano = if y == 0 { 2000 } else { y };
    let bissexto = (ano % 4 == 0 && ano % 100 != 0) || ano % 400 == 0;
    let dias = match m {
        2 if bissexto => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (1..=12).contains(&m) && (1..=dias).contains(&d)
}

/// "2026-12-20", "20/12/2026", "20/12", "20-12", "12-20" (com ano na frente).
/// Devolve (ano ou 0 = todo ano, mês, dia).
fn parse_date(s: &str) -> Option<(i64, i64, i64)> {
    let s = s.trim();
    let sep = if s.contains('/') { '/' } else { '-' };
    let p: Vec<i64> = s.split(sep).map(|x| x.trim().parse::<i64>().ok()).collect::<Option<Vec<_>>>()?;
    let (y, m, d) = match p.as_slice() {
        // ano só de 4 dígitos: ano enorme estoura a conta de dias
        [a, b, c] if (1000..=9999).contains(a) => (*a, *b, *c),
        [a, b, c] if (1000..=9999).contains(c) => (*c, *b, *a),
        [a, b] => (0, *b, *a), // dia/mês
        _ => return None,
    };
    valid(y, m, d).then_some((y, m, d))
}

/// Lê a lista e devolve as datas que ainda vão chegar, mais perto primeiro.
/// `today` = (ano, mês, dia) local.
pub fn upcoming(list: &str, today: (i64, i64, i64)) -> Vec<Left> {
    let t = days_from_civil(today.0, today.1, today.2);
    let mut out: Vec<Left> = Vec::new();
    for part in list.split(['|', ';', '\n']) {
        let Some((name, date)) = part.split_once('=') else { continue };
        let name = name.trim();
        let Some((y, m, d)) = parse_date(date) else { continue };
        if name.is_empty() {
            continue;
        }
        let left = if y > 0 {
            days_from_civil(y, m, d) - t
        } else {
            let this = days_from_civil(today.0, m, d) - t;
            if this >= 0 { this } else { days_from_civil(today.0 + 1, m, d) - t }
        };
        if left >= 0 {
            out.push((name.to_string(), left));
        }
    }
    out.sort_by_key(|(_, l)| *l);
    out
}

/// "Férias em 12 dias", "Amanhã: Aniversário da mãe", "Hoje: Férias".
pub fn label(name: &str, left: i64) -> String {
    match left {
        0 => format!("Hoje: {name}"),
        1 => format!("Amanhã: {name}"),
        n => format!("{name} em {n} dias"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1) - days_from_civil(2000, 2, 28), 2); // bissexto
    }

    #[test]
    fn lists() {
        let today = (2026, 12, 4);
        let v = upcoming("Férias=2026-12-20 | Aniversário da mãe=05/12 | Natal=25-12 | passou=2026-01-01 | lixo | x=99/99", today);
        assert_eq!(v, vec![("Aniversário da mãe".into(), 1), ("Férias".into(), 16), ("Natal".into(), 21)]);
        // todo ano: já passou este ano -> o do ano que vem
        let v = upcoming("Ano novo=01/01", today);
        assert_eq!(v[0].1, 28);
        assert_eq!(upcoming("Hoje=04/12/2026", today)[0].1, 0);
        assert_eq!(label("Férias", 12), "Férias em 12 dias");
        assert_eq!(label("Mãe", 1), "Amanhã: Mãe");
    }

    #[test]
    fn datas_invalidas_sao_recusadas() {
        let today = (2026, 12, 4);
        assert!(upcoming("X=31/04", today).is_empty());
        assert!(upcoming("X=29/02/2026", today).is_empty());
        assert!(parse_date("29/02").is_some()); // aniversário sem ano: 29/02 é aceito
        assert!(upcoming("X=99999999999999999-01-01", today).is_empty());
    }
}
