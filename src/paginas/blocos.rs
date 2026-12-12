//! Tipos de bloco do texto (títulos, listas, citação...) e a lista do menu `/`.

use serde::{Deserialize, Serialize};

/// O que um bloco é. Valor desconhecido (de uma versão futura) abre como parágrafo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TipoBloco {
    Titulo1,
    Titulo2,
    Titulo3,
    Marcador,
    Numerada,
    Tarefa,
    Citacao,
    Divisoria,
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
        matches!(self, TipoBloco::Titulo1 | TipoBloco::Titulo2 | TipoBloco::Titulo3)
    }

    /// Nome mostrado no menu `/`.
    pub fn nome(self) -> &'static str {
        match self {
            TipoBloco::Paragrafo => "Texto",
            TipoBloco::Titulo1 => "Título 1",
            TipoBloco::Titulo2 => "Título 2",
            TipoBloco::Titulo3 => "Título 3",
            TipoBloco::Marcador => "Lista com marcadores",
            TipoBloco::Numerada => "Lista numerada",
            TipoBloco::Tarefa => "Lista de tarefas",
            TipoBloco::Citacao => "Citação",
            TipoBloco::Divisoria => "Divisória",
        }
    }

    /// Dica curta do menu.
    pub fn dica(self) -> &'static str {
        match self {
            TipoBloco::Paragrafo => "Escreva texto simples",
            TipoBloco::Titulo1 => "# + espaço",
            TipoBloco::Titulo2 => "## + espaço",
            TipoBloco::Titulo3 => "### + espaço",
            TipoBloco::Marcador => "- + espaço",
            TipoBloco::Numerada => "1. + espaço",
            TipoBloco::Tarefa => "[] + espaço",
            TipoBloco::Citacao => "> + espaço",
            TipoBloco::Divisoria => "---",
        }
    }

    /// Outras palavras que também acham o bloco no menu.
    fn apelidos(self) -> &'static str {
        match self {
            TipoBloco::Paragrafo => "texto paragrafo text",
            TipoBloco::Titulo1 => "h1 titulo grande heading",
            TipoBloco::Titulo2 => "h2 titulo medio heading",
            TipoBloco::Titulo3 => "h3 titulo pequeno heading",
            TipoBloco::Marcador => "lista bullet marcador ul",
            TipoBloco::Numerada => "lista numero ol",
            TipoBloco::Tarefa => "todo tarefa checkbox marcar",
            TipoBloco::Citacao => "quote citar",
            TipoBloco::Divisoria => "divisor linha hr",
        }
    }
}

/// Ordem do menu `/`.
pub const MENU: [TipoBloco; 9] = [
    TipoBloco::Paragrafo,
    TipoBloco::Titulo1,
    TipoBloco::Titulo2,
    TipoBloco::Titulo3,
    TipoBloco::Marcador,
    TipoBloco::Numerada,
    TipoBloco::Tarefa,
    TipoBloco::Citacao,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filtro_acha_por_nome_apelido_e_sem_acento() {
        assert_eq!(filtrar_menu("").len(), 9);
        assert_eq!(filtrar_menu("titulo")[..3], [TipoBloco::Titulo1, TipoBloco::Titulo2, TipoBloco::Titulo3]);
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
    }
}
