//! Modelo puro de um campo de texto: uma `String` só (com '\n'), cursor e âncora em chars.
//! Cima/baixo e Home/End visuais ficam com quem desenha, que usa `ir_para`.

use super::modelo::{limites, Mov};

/// Memória aproximada do desfazer, como no `Editor` (de 10 a 200 passos).
const LIMITE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
struct Estado {
    texto: String,
    cursor: usize,
    ancora: Option<usize>,
}

pub struct Campo {
    texto: String,
    cursor: usize,
    ancora: Option<usize>,
    multilinha: bool,
    // shortcut: cada passo guarda o texto inteiro; trocar por diferenças se textos enormes pesarem
    passado: Vec<Estado>,
    futuro: Vec<Estado>,
    /// A última ação foi digitar: a próxima letra entra no mesmo passo.
    agrupa: bool,
}

/// Troca as quebras por '\n' (ou espaço, num campo de uma linha) e tira os controles.
fn limpar(s: &str, multilinha: bool) -> String {
    let quebra = if multilinha { '\n' } else { ' ' };
    s.replace("\r\n", "\n")
        .chars()
        .filter_map(|c| match c {
            '\r' | '\n' | '\u{2028}' | '\u{2029}' => Some(quebra),
            '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// Posição em bytes do char `car`.
fn byte(s: &str, car: usize) -> usize {
    s.char_indices().nth(car).map_or(s.len(), |(i, _)| i)
}

/// 0 espaço, 1 letra ou número, 2 o resto, 3 quebra de linha (palavra não a atravessa).
fn classe(s: &str, car: usize) -> u8 {
    match s.chars().nth(car) {
        Some('\n') => 3,
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_alphanumeric() || c == '_' => 1,
        _ => 2,
    }
}

impl Campo {
    pub fn novo(texto: String, multilinha: bool) -> Campo {
        Campo {
            texto: limpar(&texto, multilinha),
            cursor: 0,
            ancora: None,
            multilinha,
            passado: Vec::new(),
            futuro: Vec::new(),
            agrupa: false,
        }
    }

    pub fn texto(&self) -> &str {
        &self.texto
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn selecao(&self) -> Option<(usize, usize)> {
        let a = self.ancora.filter(|a| *a != self.cursor)?;
        Some((a.min(self.cursor), a.max(self.cursor)))
    }

    pub fn texto_selecionado(&self) -> String {
        let Some((de, ate)) = self.selecao() else { return String::new() };
        self.texto[byte(&self.texto, de)..byte(&self.texto, ate)].to_string()
    }

    pub fn inserir(&mut self, s: &str) {
        let limpo = limpar(s, self.multilinha);
        if limpo.is_empty() {
            return;
        }
        let mut chars = limpo.chars();
        let unico = chars.next().filter(|_| chars.next().is_none());
        let letra = unico.is_some_and(|c| !c.is_whitespace());
        let selecao = self.selecao();
        if !(letra && self.agrupa && selecao.is_none()) {
            self.guardar();
        }
        let (de, ate) = selecao.unwrap_or((self.cursor, self.cursor));
        self.substituir(de, ate, &limpo);
        self.agrupa = letra || unico == Some(' ');
    }

    pub fn enter(&mut self) {
        self.inserir("\n");
    }

    pub fn apagar_atras(&mut self) {
        self.apagar(self.anterior(self.cursor), self.cursor);
    }

    pub fn apagar_frente(&mut self) {
        self.apagar(self.cursor, self.proximo(self.cursor));
    }

    /// Apaga a seleção; sem ela, o trecho `de..ate`.
    fn apagar(&mut self, de: usize, ate: usize) {
        let (de, ate) = self.selecao().unwrap_or((de, ate));
        if de == ate {
            return;
        }
        self.guardar();
        self.substituir(de, ate, "");
    }

    fn substituir(&mut self, de: usize, ate: usize, s: &str) {
        let faixa = byte(&self.texto, de)..byte(&self.texto, ate);
        self.texto.replace_range(faixa, s);
        self.cursor = de + s.chars().count();
        self.ancora = None;
        self.agrupa = false;
    }

    /// Onde o cursor pode parar. Linha a linha, para nada se grudar no '\n'.
    fn paradas(&self) -> Vec<usize> {
        let mut v = Vec::new();
        let mut base = 0;
        for linha in self.texto.split('\n') {
            v.extend(limites(linha).into_iter().map(|i| base + i));
            base += linha.chars().count() + 1;
        }
        v
    }

    fn anterior(&self, p: usize) -> usize {
        self.paradas().into_iter().rfind(|&i| i < p).unwrap_or(p)
    }

    fn proximo(&self, p: usize) -> usize {
        self.paradas().into_iter().find(|&i| i > p).unwrap_or(p)
    }

    /// Começo da palavra à esquerda; no começo da linha, o fim da anterior.
    fn palavra_esq(&self, p: usize) -> usize {
        let s = &self.texto;
        let v = self.paradas();
        let mut i = v.partition_point(|&b| b < p);
        if i > 0 && classe(s, v[i - 1]) == 3 {
            return v[i - 1];
        }
        while i > 0 && classe(s, v[i - 1]) == 0 {
            i -= 1;
        }
        if i > 0 && classe(s, v[i - 1]) != 3 {
            let k = classe(s, v[i - 1]);
            while i > 0 && classe(s, v[i - 1]) == k {
                i -= 1;
            }
        }
        v[i]
    }

    /// Começo da próxima palavra (ou fim da linha); no fim da linha, o começo da seguinte.
    fn palavra_dir(&self, p: usize) -> usize {
        let s = &self.texto;
        let v = self.paradas();
        let fim = v.len() - 1;
        let mut i = v.partition_point(|&b| b < p);
        let k = classe(s, v[i]);
        if k == 3 {
            return v[i + 1];
        }
        while k != 0 && i < fim && classe(s, v[i]) == k {
            i += 1;
        }
        while i < fim && classe(s, v[i]) == 0 {
            i += 1;
        }
        v[i]
    }

    pub fn mover(&mut self, m: Mov, selecionando: bool) {
        let c = self.cursor;
        // sem Shift, a seta com seleção só vai para a ponta dela
        let ponta = self.selecao().filter(|_| !selecionando);
        let destino = match m {
            Mov::Esq => ponta.map_or_else(|| self.anterior(c), |s| s.0),
            Mov::Dir => ponta.map_or_else(|| self.proximo(c), |s| s.1),
            Mov::PalavraEsq => self.palavra_esq(c),
            Mov::PalavraDir => self.palavra_dir(c),
        };
        self.ir_para(destino, selecionando);
    }

    pub fn ir_para(&mut self, i: usize, selecionando: bool) {
        let destino = self.paradas().into_iter().rfind(|&p| p <= i).unwrap_or(0);
        self.ancora = selecionando.then(|| self.ancora.unwrap_or(self.cursor));
        self.cursor = destino;
        self.agrupa = false;
    }

    pub fn selecionar_tudo(&mut self) {
        self.ancora = Some(0);
        self.cursor = self.texto.chars().count();
        self.agrupa = false;
    }

    fn estado(&self) -> Estado {
        Estado { texto: self.texto.clone(), cursor: self.cursor, ancora: self.ancora }
    }

    fn voltar(&mut self, e: Estado) {
        self.texto = e.texto;
        self.cursor = e.cursor;
        self.ancora = e.ancora;
        self.agrupa = false;
    }

    /// Chamado antes de cada mudança.
    fn guardar(&mut self) {
        let teto = (LIMITE_BYTES / self.texto.len().max(1)).clamp(10, 200);
        // o texto pode ter crescido desde o último passo: o teto encolhe
        self.passado.drain(..(self.passado.len() + 1).saturating_sub(teto));
        self.passado.push(self.estado());
        self.futuro.clear();
    }

    pub fn desfazer(&mut self) -> bool {
        let Some(e) = self.passado.pop() else { return false };
        self.futuro.push(self.estado());
        self.voltar(e);
        true
    }

    pub fn refazer(&mut self) -> bool {
        let Some(e) = self.futuro.pop() else { return false };
        self.passado.push(self.estado());
        self.voltar(e);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn campo(texto: &str) -> Campo {
        Campo::novo(texto.into(), true)
    }

    fn digitar(c: &mut Campo, s: &str) {
        for ch in s.chars() {
            c.inserir(&ch.to_string());
        }
    }

    #[test]
    fn emoji_composto_some_inteiro() {
        for emoji in ["❤️", "👨‍👩‍👧", "👍🏽", "e\u{301}", "🇧🇷", "1️⃣"] {
            let texto = format!("a{emoji}b");
            let n = emoji.chars().count();

            let mut c = campo(&texto);
            c.ir_para(1 + n, false);
            c.apagar_atras();
            assert_eq!((c.texto(), c.cursor()), ("ab", 1), "backspace em {emoji}");

            let mut c = campo(&texto);
            c.ir_para(1, false);
            c.apagar_frente();
            assert_eq!(c.texto(), "ab", "delete em {emoji}");

            let mut c = campo(&texto);
            c.ir_para(1, false);
            c.mover(Mov::Dir, false);
            assert_eq!(c.cursor(), 1 + n, "direita em {emoji}");
            c.mover(Mov::Esq, false);
            assert_eq!(c.cursor(), 1, "esquerda em {emoji}");
            // cursor pedido no meio do conjunto vai para o começo dele
            for meio in 2..1 + n {
                c.ir_para(meio, false);
                assert_eq!(c.cursor(), 1, "ir_para em {emoji}");
            }
        }
    }

    #[test]
    fn inserir_cola_linhas_e_tira_controles() {
        let mut c = campo("");
        c.inserir("a\r\nb\tc");
        assert_eq!((c.texto(), c.cursor()), ("a\nb c", 5));
        c.inserir("\rd\u{1}\u{2028}e");
        assert_eq!(c.texto(), "a\nb c\nd\ne");
        c.ir_para(1, false);
        c.ir_para(3, true);
        assert_eq!((c.selecao(), c.texto_selecionado()), (Some((1, 3)), "\nb".into()));
        c.inserir("ç");
        assert_eq!((c.texto(), c.cursor()), ("aç c\nd\ne", 2));
        c.selecionar_tudo();
        c.apagar_frente();
        assert_eq!((c.texto(), c.cursor(), c.selecao()), ("", 0, None));
    }

    #[test]
    fn uma_linha_troca_quebra_por_espaco() {
        let mut c = Campo::novo("x\ny".into(), false);
        assert_eq!(c.texto(), "x y");
        assert!(!c.desfazer());
        c.ir_para(99, false);
        c.inserir("a\r\nb\u{2029}c");
        c.enter();
        assert_eq!(c.texto(), "x ya b c ");
    }

    #[test]
    fn controle_sozinho_nao_apaga_a_selecao() {
        let mut c = campo("abc");
        c.selecionar_tudo();
        c.inserir("\u{1}");
        assert_eq!(c.texto(), "abc");
        assert!(!c.desfazer());
    }

    #[test]
    fn mover_entre_linhas_palavras_e_selecao() {
        let mut c = campo("um dois\ntrês, quatro\n\n\u{301}x");
        c.ir_para(7, false);
        c.mover(Mov::Dir, false);
        assert_eq!(c.cursor(), 8);
        c.mover(Mov::PalavraEsq, false);
        assert_eq!(c.cursor(), 7);
        c.mover(Mov::PalavraEsq, false);
        assert_eq!(c.cursor(), 3);
        c.mover(Mov::PalavraDir, false);
        assert_eq!(c.cursor(), 7); // para no fim da linha
        c.mover(Mov::PalavraDir, false);
        assert_eq!(c.cursor(), 8);
        c.mover(Mov::PalavraDir, false);
        assert_eq!(c.cursor(), 12);
        // linha vazia: uma parada de cada vez
        c.ir_para(20, false);
        c.mover(Mov::PalavraDir, false);
        assert_eq!(c.cursor(), 21);
        c.mover(Mov::PalavraDir, false);
        assert_eq!(c.cursor(), 22);
        c.mover(Mov::PalavraEsq, false);
        assert_eq!(c.cursor(), 21);
        // acento solto no começo da linha não se gruda no '\n'
        c.ir_para(22, false);
        c.mover(Mov::Dir, false);
        assert_eq!(c.cursor(), 23);
        // seta com seleção, sem Shift, vai para a ponta
        c.ir_para(1, false);
        c.mover(Mov::Dir, true);
        c.mover(Mov::Dir, true);
        assert_eq!(c.texto_selecionado(), "m ");
        c.mover(Mov::Esq, false);
        assert_eq!((c.cursor(), c.selecao()), (1, None));
        // limites do texto
        c.ir_para(999, false);
        c.mover(Mov::Dir, false);
        c.mover(Mov::PalavraDir, false);
        assert_eq!(c.cursor(), 24);
        c.ir_para(0, false);
        c.mover(Mov::Esq, false);
        c.mover(Mov::PalavraEsq, false);
        assert_eq!(c.cursor(), 0);
    }

    #[test]
    fn desfazer_e_refazer_agrupando_letras() {
        let mut c = campo("");
        assert!(!c.desfazer());
        digitar(&mut c, "ab cd");
        assert!(c.desfazer());
        assert_eq!(c.texto(), "ab");
        assert!(c.desfazer());
        assert_eq!(c.texto(), "");
        assert!(!c.desfazer());
        assert!(c.refazer());
        assert!(c.refazer());
        assert_eq!((c.texto(), c.cursor()), ("ab cd", 5));
        assert!(!c.refazer());
        // mover o cursor, apagar e colar começam outro passo
        c.ir_para(99, false);
        digitar(&mut c, "e");
        c.apagar_atras();
        c.inserir("XY");
        digitar(&mut c, "z");
        for esperado in ["ab cdXY", "ab cd", "ab cde", "ab cd"] {
            assert!(c.desfazer());
            assert_eq!(c.texto(), esperado);
        }
        // editar depois de desfazer descarta o refazer
        digitar(&mut c, "!");
        assert!(!c.refazer());
    }

    #[test]
    fn apagar_sem_efeito_nao_gasta_o_historico() {
        let mut c = campo("");
        digitar(&mut c, "x");
        assert!(c.desfazer());
        c.apagar_atras();
        c.apagar_frente();
        assert!(c.refazer());
        assert_eq!(c.texto(), "x");
    }

    #[test]
    fn historico_tem_teto() {
        let mut c = campo("");
        for _ in 0..205 {
            c.inserir(" ");
        }
        let mut n = 0;
        while c.desfazer() {
            n += 1;
        }
        assert_eq!((n, c.texto().len()), (200, 5));
        // texto grande guarda só os 10 passos mínimos
        let mut c = campo(&"a".repeat(5_000_000));
        for _ in 0..12 {
            c.inserir(" ");
        }
        assert_eq!(c.passado.len(), 10);
    }
}
