//! Tipos de bloco do texto (títulos, listas, citação...) e a lista do menu `/`.

use serde::{Deserialize, Serialize};

/// O que um bloco é. Valor desconhecido (de uma versão futura) abre como parágrafo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TipoBloco {
    Titulo1,
    Titulo2,
    Titulo3,
    Titulo4,
    Marcador,
    Numerada,
    Tarefa,
    Citacao,
    Divisoria,
    /// Toggle: os blocos com recuo maior logo abaixo somem quando fechado.
    Alternar,
    /// Callout: `dado` guarda o emoji.
    Chamada,
    Codigo,
    /// Link de subpágina: `dado` guarda o id; não tem texto.
    Pagina,
    #[default]
    #[serde(other)]
    Paragrafo,
}

impl TipoBloco {
    pub fn e_paragrafo(&self) -> bool {
        *self == TipoBloco::Paragrafo
    }

    /// Lista: Enter continua o tipo e Enter no item vazio sai dela.
    pub fn e_lista(self) -> bool {
        matches!(self, TipoBloco::Marcador | TipoBloco::Numerada | TipoBloco::Tarefa)
    }

    pub fn e_titulo(self) -> bool {
        matches!(self, TipoBloco::Titulo1 | TipoBloco::Titulo2 | TipoBloco::Titulo3 | TipoBloco::Titulo4)
    }

    /// Bloco sem texto (o cursor só para no car 0).
    pub fn sem_texto(self) -> bool {
        matches!(self, TipoBloco::Divisoria | TipoBloco::Pagina)
    }

    /// Enter em bloco vazio deste tipo sai dele (ou desrecua).
    pub fn sai_no_vazio(self) -> bool {
        self.e_lista() || matches!(self, TipoBloco::Alternar | TipoBloco::Chamada | TipoBloco::Citacao | TipoBloco::Codigo)
    }

    /// Nome mostrado no menu `/`.
    pub fn nome(self) -> &'static str {
        match self {
            TipoBloco::Paragrafo => "Texto",
            TipoBloco::Titulo1 => "Título 1",
            TipoBloco::Titulo2 => "Título 2",
            TipoBloco::Titulo3 => "Título 3",
            TipoBloco::Titulo4 => "Título 4",
            TipoBloco::Marcador => "Lista com marcadores",
            TipoBloco::Numerada => "Lista numerada",
            TipoBloco::Tarefa => "Lista de tarefas",
            TipoBloco::Citacao => "Citação",
            TipoBloco::Divisoria => "Divisória",
            TipoBloco::Alternar => "Alternar",
            TipoBloco::Chamada => "Chamada",
            TipoBloco::Codigo => "Código",
            TipoBloco::Pagina => "Página",
        }
    }

    /// Dica curta do menu.
    pub fn dica(self) -> &'static str {
        match self {
            TipoBloco::Paragrafo => "Escreva texto simples",
            TipoBloco::Titulo1 => "# + espaço",
            TipoBloco::Titulo2 => "## + espaço",
            TipoBloco::Titulo3 => "### + espaço",
            TipoBloco::Titulo4 => "#### + espaço",
            TipoBloco::Marcador => "- + espaço",
            TipoBloco::Numerada => "1. + espaço",
            TipoBloco::Tarefa => "[] + espaço",
            TipoBloco::Citacao => "> + espaço",
            TipoBloco::Divisoria => "---",
            TipoBloco::Alternar => ">> + espaço",
            TipoBloco::Chamada => "Destaque o texto",
            TipoBloco::Codigo => "``` + espaço",
            TipoBloco::Pagina => "Link para uma subpágina",
        }
    }

    /// Outras palavras que também acham o bloco no menu.
    fn apelidos(self) -> &'static str {
        match self {
            TipoBloco::Paragrafo => "texto paragrafo text",
            TipoBloco::Titulo1 => "h1 titulo grande heading",
            TipoBloco::Titulo2 => "h2 titulo medio heading",
            TipoBloco::Titulo3 => "h3 titulo pequeno heading",
            TipoBloco::Titulo4 => "h4 titulo mini heading",
            TipoBloco::Marcador => "lista bullet marcador ul",
            TipoBloco::Numerada => "lista numero ol",
            TipoBloco::Tarefa => "todo tarefa checkbox marcar",
            TipoBloco::Citacao => "quote citar",
            TipoBloco::Divisoria => "divisor linha hr",
            TipoBloco::Alternar => "toggle alternar recolher expandir",
            TipoBloco::Chamada => "callout chamada destaque aviso",
            TipoBloco::Codigo => "code codigo bloco",
            TipoBloco::Pagina => "page pagina subpagina",
        }
    }
}

/// Ordem do menu `/`.
pub const MENU: [TipoBloco; 14] = [
    TipoBloco::Paragrafo,
    TipoBloco::Titulo1,
    TipoBloco::Titulo2,
    TipoBloco::Titulo3,
    TipoBloco::Titulo4,
    TipoBloco::Marcador,
    TipoBloco::Numerada,
    TipoBloco::Tarefa,
    TipoBloco::Alternar,
    TipoBloco::Pagina,
    TipoBloco::Chamada,
    TipoBloco::Citacao,
    TipoBloco::Codigo,
    TipoBloco::Divisoria,
];

fn sem_acento(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' => 'a',
            'é' | 'ê' => 'e',
            'í' => 'i',
            'ó' | 'ô' | 'õ' => 'o',
            'ú' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Itens do menu que combinam com o que foi digitado depois da `/` (vazio: todos).
pub fn filtrar_menu(filtro: &str) -> Vec<TipoBloco> {
    let f = sem_acento(filtro.trim());
    MENU.into_iter().filter(|t| f.is_empty() || sem_acento(t.nome()).contains(&f) || t.apelidos().split(' ').any(|a| a.starts_with(&f))).collect()
}

/// Atalho de markdown: o que foi digitado antes do espaço (`#`, `1.`...) e o tipo que ele cria.
pub fn tipo_do_atalho(antes: &str) -> Option<TipoBloco> {
    Some(match antes {
        "#" => TipoBloco::Titulo1,
        "##" => TipoBloco::Titulo2,
        "###" => TipoBloco::Titulo3,
        "####" => TipoBloco::Titulo4,
        ">>" => TipoBloco::Alternar,
        "```" => TipoBloco::Codigo,
        "-" | "*" => TipoBloco::Marcador,
        "[]" => TipoBloco::Tarefa,
        ">" => TipoBloco::Citacao,
        s if s.len() >= 2 && s.ends_with('.') && s[..s.len() - 1].bytes().all(|b| b.is_ascii_digit()) => TipoBloco::Numerada,
        _ => return None,
    })
}

/// Prefixo markdown de uma linha copiada (`numero` só vale na numerada).
pub fn prefixo(tipo: TipoBloco, marcado: bool, numero: usize) -> String {
    match tipo {
        TipoBloco::Paragrafo => String::new(),
        TipoBloco::Titulo1 => "# ".into(),
        TipoBloco::Titulo2 => "## ".into(),
        TipoBloco::Titulo3 => "### ".into(),
        TipoBloco::Titulo4 => "#### ".into(),
        TipoBloco::Alternar => ">> ".into(),
        TipoBloco::Codigo => "``` ".into(),
        TipoBloco::Chamada | TipoBloco::Pagina => String::new(),
        TipoBloco::Marcador => "- ".into(),
        TipoBloco::Numerada => format!("{numero}. "),
        TipoBloco::Tarefa => if marcado { "[x] " } else { "[ ] " }.into(),
        TipoBloco::Citacao => "> ".into(),
        TipoBloco::Divisoria => "---".into(),
    }
}

/// Lê o prefixo markdown de uma linha colada: (tipo, marcado, resto). Sem prefixo, `None`.
pub fn ler_prefixo(linha: &str) -> Option<(TipoBloco, bool, &str)> {
    if linha == "---" {
        return Some((TipoBloco::Divisoria, false, ""));
    }
    let simples = [
        ("#### ", TipoBloco::Titulo4, false),
        ("### ", TipoBloco::Titulo3, false),
        ("## ", TipoBloco::Titulo2, false),
        ("# ", TipoBloco::Titulo1, false),
        ("- ", TipoBloco::Marcador, false),
        ("* ", TipoBloco::Marcador, false),
        (">> ", TipoBloco::Alternar, false),
        ("``` ", TipoBloco::Codigo, false),
        ("> ", TipoBloco::Citacao, false),
        ("[ ] ", TipoBloco::Tarefa, false),
        ("[x] ", TipoBloco::Tarefa, true),
        ("[X] ", TipoBloco::Tarefa, true),
    ];
    if let Some(r) = simples.iter().find_map(|(p, t, m)| linha.strip_prefix(p).map(|r| (*t, *m, r))) {
        return Some(r);
    }
    let n = linha.bytes().take_while(u8::is_ascii_digit).count();
    (n > 0 && n <= 9).then(|| linha[n..].strip_prefix(". ")).flatten().map(|r| (TipoBloco::Numerada, false, r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtro_acha_por_nome_apelido_e_sem_acento() {
        assert_eq!(filtrar_menu("").len(), MENU.len());
        assert_eq!(MENU.len(), 14);
        assert_eq!(filtrar_menu("toggle"), [TipoBloco::Alternar]);
        assert_eq!(filtrar_menu("Página"), [TipoBloco::Pagina]);
        assert_eq!(filtrar_menu("codigo"), [TipoBloco::Codigo]);
        assert_eq!(filtrar_menu("callout"), [TipoBloco::Chamada]);
        assert_eq!(filtrar_menu("h4"), [TipoBloco::Titulo4]);
        assert_eq!(filtrar_menu("titulo")[..3], [TipoBloco::Titulo1, TipoBloco::Titulo2, TipoBloco::Titulo3]);
        assert_eq!(filtrar_menu("titulo")[3], TipoBloco::Titulo4);
        assert_eq!(filtrar_menu("h2"), [TipoBloco::Titulo2]);
        assert_eq!(filtrar_menu("Citação"), [TipoBloco::Citacao]);
        assert_eq!(filtrar_menu("todo"), [TipoBloco::Tarefa]);
        assert!(filtrar_menu("zzz").is_empty());
    }

    #[test]
    fn tipo_desconhecido_vira_paragrafo_e_json_antigo_nao_muda() {
        let t: TipoBloco = serde_json::from_str("\"Gaveta\"").unwrap();
        assert_eq!(t, TipoBloco::Paragrafo);
        assert_eq!(serde_json::to_string(&TipoBloco::Tarefa).unwrap(), "\"Tarefa\"");
        assert_eq!(serde_json::to_string(&TipoBloco::Alternar).unwrap(), "\"Alternar\"");
        assert_eq!(tipo_do_atalho("####"), Some(TipoBloco::Titulo4));
        assert_eq!(ler_prefixo(">> x"), Some((TipoBloco::Alternar, false, "x")));
        assert_eq!(ler_prefixo("``` x"), Some((TipoBloco::Codigo, false, "x")));
        assert_eq!(ler_prefixo("#### x"), Some((TipoBloco::Titulo4, false, "x")));
    }
}
