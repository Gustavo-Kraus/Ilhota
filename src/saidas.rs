//! Saídas de som: o tipo e a escolha pelo nome ("fone", "tv"), iguais nos dois sistemas.

/// Uma saída de som ligada.
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// Palavras que querem dizer o mesmo aparelho ("fone" acha "Headphones").
fn synonyms(word: &str) -> Vec<String> {
    let w = crate::launcher::fold(word.trim());
    match w.as_str() {
        "fone" | "fones" | "headset" | "headphone" | "headphones" => ["fone", "headset", "headphone", "auricular"].map(String::from).to_vec(),
        "caixa" | "caixas" | "speaker" | "speakers" | "alto-falante" | "alto-falantes" => ["alto-falante", "speaker", "caixa", "realtek"].map(String::from).to_vec(),
        "tv" | "monitor" | "hdmi" => ["hdmi", "tv", "monitor", "nvidia", "display"].map(String::from).to_vec(),
        _ => vec![w],
    }
}

/// Qual saída usar: `want` vazio = a próxima depois da atual (só as de
/// `allowed`, se tiver); senão, a primeira com esse nome.
pub fn choose(list: &[Output], want: &str, allowed: &str) -> Option<usize> {
    let names: Vec<String> = list.iter().map(|o| crate::launcher::fold(&o.name)).collect();
    if !want.trim().is_empty() {
        let keys = synonyms(want);
        return names.iter().position(|n| keys.iter().any(|k| n.contains(k.as_str())));
    }
    let allow: Vec<String> = allowed.split(',').map(|a| crate::launcher::fold(a.trim())).filter(|a| !a.is_empty()).collect();
    let ok = |i: usize| allow.is_empty() || allow.iter().any(|a| names[i].contains(a.as_str()));
    let cur = list.iter().position(|o| o.default).unwrap_or(0);
    (1..=list.len()).map(|k| (cur + k) % list.len()).find(|&i| i != cur && ok(i))
}

#[cfg(test)]
mod output_tests {
    use super::*;

    #[test]
    fn chooses_next_and_by_name() {
        let o = |n: &str, d: bool| Output { id: n.into(), name: n.into(), default: d };
        let list = vec![o("Alto-falantes (Realtek(R) Audio)", true), o("Fones de ouvido (CORSAIR HS80)", false), o("LG TV (NVIDIA High Definition Audio)", false)];
        assert_eq!(choose(&list, "", ""), Some(1));
        assert_eq!(choose(&list, "", "realtek, corsair"), Some(1));
        assert_eq!(choose(&list, "", "realtek"), None); // só tem a atual
        assert_eq!(choose(&list, "fone", ""), Some(1));
        assert_eq!(choose(&list, "tv", ""), Some(2));
        assert_eq!(choose(&list, "caixa", ""), Some(0));
        assert_eq!(choose(&list, "nada", ""), None);
    }
}
