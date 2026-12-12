//! Modelo puro da página e do editor. "Linha" 0 é o título, a linha n é `blocos[n-1]`;
//! `car` conta chars.

use super::blocos::TipoBloco;
use super::quadro::Forma;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Bloco {
    pub texto: String,
    #[serde(default, skip_serializing_if = "TipoBloco::e_paragrafo")]
    pub tipo: TipoBloco,
    /// Só vale em `Tarefa`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub marcado: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Tipo {
    #[default]
    Texto,
    Desenho,
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct Pagina {
    #[serde(default)] // quem manda é o nome do arquivo
    pub id: String,
    #[serde(default)]
    pub titulo: String,
    #[serde(default)]
    pub blocos: Vec<Bloco>,
    #[serde(default)]
    pub tipo: Tipo,
    /// Só nas páginas de desenho.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub formas: Vec<Forma>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub linha: usize,
    pub car: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mov {
    Esq,
    Dir,
    PalavraEsq,
    PalavraDir,
}

/// Memória aproximada do desfazer: quanto maior a página, menos passos (de 10 a 200).
const LIMITE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone)]
struct Estado {
    pagina: Pagina,
    cursor: Pos,
    ancora: Option<Pos>,
}

pub struct Editor {
    pub pagina: Pagina,
    pub cursor: Pos,
    ancora: Option<Pos>,
    // shortcut: cada passo guarda a página inteira; trocar por diferenças se páginas enormes pesarem
    passado: Vec<Estado>,
    futuro: Vec<Estado>,
    /// A última ação foi digitar: a próxima letra entra no mesmo passo.
    agrupa: bool,
}

/// O caractere se prende ao anterior (não se separa dele).
fn estende(c: char) -> bool {
    matches!(c,
        '\u{200D}'                    // ZWJ
        | '\u{FE00}'..='\u{FE0F}'      // seletores de variação (VS16)
        | '\u{1F3FB}'..='\u{1F3FF}'    // tons de pele
        | '\u{0300}'..='\u{036F}'      // marcas combinantes
        | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}'
        | '\u{20D0}'..='\u{20FF}'      // inclui o keycap (U+20E3)
        | '\u{FE20}'..='\u{FE2F}'
        | '\u{E0020}'..='\u{E007F}')   // tags (bandeiras de região)
}

fn bandeira(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}')
}

/// Índices, em chars, onde o cursor pode parar: nunca no meio de um emoji ou letra acentuada.
// shortcut: não é o UAX #29 inteiro (faltam escritas como hangul e as índicas); usar uma crate se precisar
pub fn limites(texto: &str) -> Vec<usize> {
    let mut v = vec![0];
    let mut anterior = None;
    let mut bandeiras = 0; // indicadores regionais seguidos até aqui
    let mut n = 0;
    for c in texto.chars() {
        if let Some(a) = anterior {
            let junta = estende(c) || a == '\u{200D}' || (bandeira(c) && bandeiras % 2 == 1);
            if !junta {
                v.push(n);
            }
        }
        bandeiras = if bandeira(c) { bandeiras + 1 } else { 0 };
        anterior = Some(c);
        n += 1;
    }
    if n > 0 {
        v.push(n);
    }
    v
}

/// Posição em bytes do char `car`.
fn byte(s: &str, car: usize) -> usize {
    s.char_indices().nth(car).map_or(s.len(), |(i, _)| i)
}

/// 0 espaço, 1 letra ou número, 2 o resto.
fn classe(s: &str, car: usize) -> u8 {
    match s.chars().nth(car) {
        Some(c) if c.is_whitespace() => 0,
        Some(c) if c.is_alphanumeric() || c == '_' => 1,
        _ => 2,
    }
}

impl Editor {
    pub fn novo(mut pagina: Pagina) -> Editor {
        if pagina.blocos.is_empty() {
            pagina.blocos.push(Bloco::default());
        }
        Editor {
            pagina,
            cursor: Pos { linha: 0, car: 0 },
            ancora: None,
            passado: Vec::new(),
            futuro: Vec::new(),
            agrupa: false,
        }
    }

    /// Tipo do bloco da linha (a 0, o título, é sempre parágrafo).
    pub fn tipo(&self, linha: usize) -> TipoBloco {
        linha.checked_sub(1).map_or(TipoBloco::Paragrafo, |n| self.pagina.blocos[n].tipo)
    }

    pub fn marcado(&self, linha: usize) -> bool {
        linha.checked_sub(1).is_some_and(|n| self.pagina.blocos[n].marcado)
    }

    /// Posição numa lista numerada: 1 para o primeiro de uma sequência de blocos `Numerada`.
    pub fn numero(&self, linha: usize) -> usize {
        (1..linha).rev().take_while(|&l| self.tipo(l) == TipoBloco::Numerada).count() + 1
    }

    /// Troca o tipo do bloco (um passo de desfazer). A divisória perde o texto.
    pub fn definir_tipo(&mut self, _linha: usize, _tipo: TipoBloco) {}

    /// Escolha no menu `/`: apaga da `/` (char `barra`) até o cursor e troca o tipo, num passo só.
    pub fn aplicar_menu(&mut self, _linha: usize, _barra: usize, _tipo: TipoBloco) {}

    /// Liga ou desliga a caixa de uma tarefa (um passo de desfazer).
    pub fn alternar_marcado(&mut self, _linha: usize) {}

    pub fn linhas(&self) -> usize {
        self.pagina.blocos.len() + 1
    }

    pub fn texto(&self, linha: usize) -> &str {
        match linha {
            0 => &self.pagina.titulo,
            n => &self.pagina.blocos[n - 1].texto,
        }
    }

    fn texto_mut(&mut self, linha: usize) -> &mut String {
        match linha {
            0 => &mut self.pagina.titulo,
            n => &mut self.pagina.blocos[n - 1].texto,
        }
    }

    fn tamanho(&self, linha: usize) -> usize {
        self.texto(linha).chars().count()
    }

    pub fn selecao(&self) -> Option<(Pos, Pos)> {
        let a = self.ancora.filter(|a| *a != self.cursor)?;
        Some((a.min(self.cursor), a.max(self.cursor)))
    }

    pub fn texto_selecionado(&self) -> String {
        let Some((de, ate)) = self.selecao() else { return String::new() };
        let linhas: Vec<&str> = (de.linha..=ate.linha)
            .map(|l| {
                let s = self.texto(l);
                let ini = if l == de.linha { byte(s, de.car) } else { 0 };
                let fim = if l == ate.linha { byte(s, ate.car) } else { s.len() };
                &s[ini..fim]
            })
            .collect();
        linhas.join("\n")
    }

    pub fn inserir(&mut self, s: &str) {
        let limpo: String = s
            .replace("\r\n", "\n")
            .chars()
            .filter_map(|c| match c {
                '\r' | '\n' | '\u{2028}' | '\u{2029}' => Some('\n'),
                '\t' => Some(' '),
                c if c.is_control() => None,
                c => Some(c),
            })
            .collect();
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
        // página nova: o parágrafo vazio já está lá, não cria outro
        let fim_do_titulo = Pos { linha: 0, car: self.tamanho(0) };
        if self.selecao().is_none() && self.cursor == fim_do_titulo && self.linhas() == 2 && self.texto(1).is_empty() {
            self.ir_para(Pos { linha: 1, car: 0 }, false);
        } else {
            self.inserir("\n");
        }
    }

    pub fn apagar_atras(&mut self) {
        self.apagar(self.anterior(self.cursor), self.cursor);
    }

    pub fn apagar_frente(&mut self) {
        self.apagar(self.cursor, self.proximo(self.cursor));
    }

    /// Apaga a seleção; sem ela, o trecho `de..ate`.
    fn apagar(&mut self, de: Pos, ate: Pos) {
        let selecao = self.selecao();
        let (de, ate) = selecao.unwrap_or((de, ate));
        if de == ate {
            return;
        }
        // o único parágrafo, vazio, não se apaga: só o cursor volta ao título
        if selecao.is_none() && de.linha == 0 && ate.linha == 1 && self.linhas() == 2 && self.texto(1).is_empty() {
            self.ir_para(de, false);
            return;
        }
        self.guardar();
        self.substituir(de, ate, "");
    }

    /// Troca `de..ate` por `s`; cada `\n` abre um bloco.
    fn substituir(&mut self, de: Pos, ate: Pos, s: &str) {
        let resto = self.texto(ate.linha);
        let resto = resto[byte(resto, ate.car)..].to_string();
        self.pagina.blocos.drain(de.linha..ate.linha);
        let primeira = self.texto_mut(de.linha);
        primeira.truncate(byte(primeira, de.car));
        let mut partes = s.split('\n');
        primeira.push_str(partes.next().unwrap_or(""));
        let mut linha = de.linha;
        for parte in partes {
            self.pagina.blocos.insert(linha, Bloco { texto: parte.into(), ..Default::default() });
            linha += 1;
        }
        let car = self.tamanho(linha);
        self.texto_mut(linha).push_str(&resto);
        if self.pagina.blocos.is_empty() {
            self.pagina.blocos.push(Bloco::default());
        }
        self.cursor = Pos { linha, car };
        self.ancora = None;
        self.agrupa = false;
    }

    /// Uma parada antes de `p`, passando para a linha de cima.
    fn anterior(&self, p: Pos) -> Pos {
        match limites(self.texto(p.linha)).into_iter().rfind(|&i| i < p.car) {
            Some(car) => Pos { car, ..p },
            None if p.linha > 0 => Pos { linha: p.linha - 1, car: self.tamanho(p.linha - 1) },
            None => p,
        }
    }

    fn proximo(&self, p: Pos) -> Pos {
        match limites(self.texto(p.linha)).into_iter().find(|&i| i > p.car) {
            Some(car) => Pos { car, ..p },
            None if p.linha + 1 < self.linhas() => Pos { linha: p.linha + 1, car: 0 },
            None => p,
        }
    }

    /// Começo da palavra à esquerda.
    fn palavra_esq(&self, p: Pos) -> Pos {
        if p.car == 0 {
            return self.anterior(p);
        }
        let s = self.texto(p.linha);
        let v = limites(s);
        let mut i = v.partition_point(|&b| b < p.car);
        while i > 0 && classe(s, v[i - 1]) == 0 {
            i -= 1;
        }
        if i > 0 {
            let k = classe(s, v[i - 1]);
            while i > 0 && classe(s, v[i - 1]) == k {
                i -= 1;
            }
        }
        Pos { car: v[i], ..p }
    }

    /// Começo da próxima palavra (ou fim da linha).
    fn palavra_dir(&self, p: Pos) -> Pos {
        if p.car >= self.tamanho(p.linha) {
            return self.proximo(p);
        }
        let s = self.texto(p.linha);
        let v = limites(s);
        let fim = v.len() - 1;
        let mut i = v.partition_point(|&b| b < p.car);
        let k = classe(s, v[i]);
        while k != 0 && i < fim && classe(s, v[i]) == k {
            i += 1;
        }
        while i < fim && classe(s, v[i]) == 0 {
            i += 1;
        }
        Pos { car: v[i], ..p }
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

    pub fn ir_para(&mut self, p: Pos, selecionando: bool) {
        let linha = p.linha.min(self.linhas() - 1);
        let car = limites(self.texto(linha)).into_iter().rfind(|&i| i <= p.car).unwrap_or(0);
        self.ancora = selecionando.then(|| self.ancora.unwrap_or(self.cursor));
        self.cursor = Pos { linha, car };
        self.agrupa = false;
    }

    pub fn selecionar_tudo(&mut self) {
        let linha = self.linhas() - 1;
        self.ancora = Some(Pos { linha: 0, car: 0 });
        self.cursor = Pos { linha, car: self.tamanho(linha) };
        self.agrupa = false;
    }

    fn estado(&self) -> Estado {
        Estado { pagina: self.pagina.clone(), cursor: self.cursor, ancora: self.ancora }
    }

    fn voltar(&mut self, e: Estado) {
        self.pagina = e.pagina;
        self.cursor = e.cursor;
        self.ancora = e.ancora;
        self.agrupa = false;
    }

    /// Chamado antes de cada mudança.
    fn guardar(&mut self) {
        let tamanho: usize = (0..self.linhas()).map(|l| self.texto(l).len()).sum();
        let teto = (LIMITE_BYTES / tamanho.max(1)).clamp(10, 200);
        // a página pode ter crescido desde o último passo: o teto encolhe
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

    fn pos(linha: usize, car: usize) -> Pos {
        Pos { linha, car }
    }

    fn editor(titulo: &str, blocos: &[&str]) -> Editor {
        Editor::novo(Pagina {
            id: "p".into(),
            titulo: titulo.into(),
            blocos: blocos.iter().map(|t| Bloco { texto: (*t).into(), ..Default::default() }).collect(),
            ..Default::default()
        })
    }

    fn linhas(e: &Editor) -> Vec<String> {
        (0..e.linhas()).map(|i| e.texto(i).to_string()).collect()
    }

    fn digitar(e: &mut Editor, s: &str) {
        for c in s.chars() {
            e.inserir(&c.to_string());
        }
    }

    #[test]
    fn json_da_fase_1_abre_como_texto() {
        let json = r#"{"id":"p","titulo":"T","blocos":[{"texto":"a"},{"texto":"b"}]}"#;
        let p: Pagina = serde_json::from_str(json).unwrap();
        assert_eq!((p.tipo, p.formas.len()), (Tipo::Texto, 0));
        assert_eq!(p.blocos, [Bloco { texto: "a".into(), ..Default::default() }, Bloco { texto: "b".into(), ..Default::default() }]);
        assert!(!serde_json::to_string(&p).unwrap().contains("formas"));
        // desenho vai e volta com as formas
        let d = Pagina { tipo: Tipo::Desenho, formas: vec![Forma::default()], ..p };
        assert_eq!(serde_json::from_str::<Pagina>(&serde_json::to_string(&d).unwrap()).unwrap(), d);
    }

    #[test]
    fn nova_pagina_tem_um_bloco() {
        let e = editor("", &[]);
        assert_eq!(linhas(&e), ["", ""]);
        assert_eq!(e.cursor, pos(0, 0));
    }

    #[test]
    fn digitar_enter_e_backspace_unindo_linhas() {
        let mut e = editor("T", &[]);
        e.ir_para(pos(1, 0), false);
        digitar(&mut e, "ação");
        e.enter();
        digitar(&mut e, "fim");
        assert_eq!(linhas(&e), ["T", "ação", "fim"]);
        e.ir_para(pos(2, 0), false);
        e.apagar_atras();
        assert_eq!(linhas(&e), ["T", "açãofim"]);
        assert_eq!(e.cursor, pos(1, 4));
    }

    #[test]
    fn enter_no_titulo_vai_para_o_corpo() {
        // página nova: usa o bloco vazio que já existe
        let mut e = editor("", &[]);
        digitar(&mut e, "Oi");
        e.enter();
        assert_eq!(linhas(&e), ["Oi", ""]);
        assert_eq!(e.cursor, pos(1, 0));
        // no meio do título, o resto vira o primeiro parágrafo
        let mut e = editor("AB", &["c"]);
        e.ir_para(pos(0, 1), false);
        e.enter();
        assert_eq!(linhas(&e), ["A", "B", "c"]);
        assert_eq!(e.cursor, pos(1, 0));
    }

    #[test]
    fn sempre_sobra_um_bloco() {
        let mut e = editor("T", &[]);
        e.ir_para(pos(1, 0), false);
        e.apagar_atras();
        assert_eq!(linhas(&e), ["T", ""]);
        assert_eq!(e.cursor, pos(0, 1));
        e.apagar_frente();
        assert_eq!(linhas(&e), ["T", ""]);
        let mut e = editor("Ti", &["ab", "cd"]);
        e.ir_para(pos(0, 1), false);
        e.ir_para(pos(2, 1), true);
        e.apagar_atras();
        assert_eq!(linhas(&e), ["Td", ""]);
        assert_eq!(e.cursor, pos(0, 1));
    }

    #[test]
    fn apagar_selecao_de_varias_linhas() {
        let mut e = editor("T", &["um", "dois", "três"]);
        // selecionando de trás para a frente
        e.ir_para(pos(3, 2), false);
        e.ir_para(pos(1, 1), true);
        assert_eq!(e.selecao(), Some((pos(1, 1), pos(3, 2))));
        assert_eq!(e.texto_selecionado(), "m\ndois\ntr");
        e.apagar_frente();
        assert_eq!(linhas(&e), ["T", "uês"]);
        assert_eq!(e.cursor, pos(1, 1));
        assert_eq!(e.selecao(), None);
        e.selecionar_tudo();
        e.inserir("x");
        assert_eq!(linhas(&e), ["x", ""]);
    }

    #[test]
    fn inserir_divide_linhas_e_tira_controles() {
        let mut e = editor("", &[""]);
        e.ir_para(pos(1, 0), false);
        e.inserir("a\r\nb\tc");
        assert_eq!(linhas(&e), ["", "a", "b c"]);
        assert_eq!(e.cursor, pos(2, 3));
        e.inserir("\rd\u{1}\u{2028}e");
        assert_eq!(linhas(&e), ["", "a", "b c", "d", "e"]);
        // colar no título: a primeira linha fica nele
        let mut e = editor("", &["z"]);
        e.inserir("um\ndois");
        assert_eq!(linhas(&e), ["um", "dois", "z"]);
    }

    #[test]
    fn controle_sozinho_nao_apaga_a_selecao() {
        let mut e = editor("abc", &[]);
        e.selecionar_tudo();
        e.inserir("\u{1}");
        assert_eq!(e.texto(0), "abc");
        assert!(!e.desfazer());
    }

    #[test]
    fn emoji_composto_some_inteiro() {
        for emoji in ["❤️", "👨‍👩‍👧", "👍🏽", "e\u{301}", "🇧🇷", "1️⃣"] {
            let texto = format!("a{emoji}b");
            let n = emoji.chars().count();

            let mut e = editor(&texto, &[]);
            e.ir_para(pos(0, 1 + n), false);
            e.apagar_atras();
            assert_eq!(e.texto(0), "ab", "backspace em {emoji}");
            assert_eq!(e.cursor, pos(0, 1));

            let mut e = editor(&texto, &[]);
            e.ir_para(pos(0, 1), false);
            e.apagar_frente();
            assert_eq!(e.texto(0), "ab", "delete em {emoji}");

            let mut e = editor(&texto, &[]);
            e.ir_para(pos(0, 1), false);
            e.mover(Mov::Dir, false);
            assert_eq!(e.cursor, pos(0, 1 + n), "direita em {emoji}");
            e.mover(Mov::Esq, false);
            assert_eq!(e.cursor, pos(0, 1), "esquerda em {emoji}");
            // cursor pedido no meio do conjunto vai para o começo dele
            e.ir_para(pos(0, 2), false);
            assert_eq!(e.cursor, pos(0, 1), "ir_para em {emoji}");
        }
    }

    #[test]
    fn familia_inteira_com_dir_e_ir_para() {
        let familia = "👨\u{200D}👩\u{200D}👧";
        assert_eq!(limites(&format!("a{familia}b")), [0, 1, 6, 7]);
        assert_eq!(limites(""), [0]);
        assert_eq!(limites("🇧🇷🇵🇹"), [0, 2, 4]);
        assert_eq!(limites("🏴\u{E0067}\u{E007F}x"), [0, 3, 4]);
        let mut e = editor(&format!("a{familia}b"), &[]);
        e.ir_para(pos(0, 1), false);
        e.mover(Mov::Dir, false);
        assert_eq!(e.cursor, pos(0, 6));
        for meio in 2..6 {
            e.ir_para(pos(0, meio), false);
            assert_eq!(e.cursor, pos(0, 1));
        }
        e.mover(Mov::PalavraDir, false);
        assert_eq!(e.cursor, pos(0, 6));
        e.mover(Mov::PalavraEsq, false);
        assert_eq!(e.cursor, pos(0, 1));
    }

    #[test]
    fn mover_entre_linhas_palavras_e_selecao() {
        let mut e = editor("um dois", &["três, quatro"]);
        e.ir_para(pos(0, 99), false);
        assert_eq!(e.cursor, pos(0, 7));
        e.mover(Mov::Dir, false);
        assert_eq!(e.cursor, pos(1, 0));
        e.mover(Mov::Esq, false);
        assert_eq!(e.cursor, pos(0, 7));
        e.mover(Mov::PalavraEsq, false);
        assert_eq!(e.cursor, pos(0, 3));
        e.ir_para(pos(0, 0), false);
        e.mover(Mov::PalavraDir, false);
        assert_eq!(e.cursor, pos(0, 3));
        e.ir_para(pos(1, 0), false);
        e.mover(Mov::PalavraDir, false);
        assert_eq!(e.cursor, pos(1, 4));
        e.mover(Mov::PalavraEsq, false);
        assert_eq!(e.cursor, pos(1, 0));
        e.mover(Mov::PalavraEsq, false);
        assert_eq!(e.cursor, pos(0, 7));
        // seta com seleção, sem Shift, vai para a ponta
        e.ir_para(pos(0, 1), false);
        e.mover(Mov::Dir, true);
        e.mover(Mov::Dir, true);
        assert_eq!(e.texto_selecionado(), "m ");
        e.mover(Mov::Esq, false);
        assert_eq!((e.cursor, e.selecao()), (pos(0, 1), None));
        // limites do texto
        e.ir_para(pos(9, 99), false);
        assert_eq!(e.cursor, pos(1, 12));
        e.mover(Mov::Dir, false);
        assert_eq!(e.cursor, pos(1, 12));
    }

    #[test]
    fn desfazer_e_refazer_agrupando_letras() {
        let mut e = editor("", &[]);
        assert!(!e.desfazer());
        digitar(&mut e, "ab cd");
        assert!(e.desfazer());
        assert_eq!(e.texto(0), "ab");
        assert!(e.desfazer());
        assert_eq!(e.texto(0), "");
        assert!(!e.desfazer());
        assert!(e.refazer());
        assert!(e.refazer());
        assert_eq!(e.texto(0), "ab cd");
        assert_eq!(e.cursor, pos(0, 5));
        assert!(!e.refazer());
        // mover o cursor, apagar e colar começam outro passo
        e.ir_para(pos(0, 99), false);
        digitar(&mut e, "e");
        e.apagar_atras();
        e.inserir("XY");
        digitar(&mut e, "z");
        for esperado in ["ab cdXY", "ab cd", "ab cde", "ab cd"] {
            assert!(e.desfazer());
            assert_eq!(e.texto(0), esperado);
        }
        // editar depois de desfazer descarta o refazer
        digitar(&mut e, "!");
        assert!(!e.refazer());
    }

    #[test]
    fn apagar_sem_efeito_nao_gasta_o_historico() {
        let mut e = editor("", &["a"]);
        digitar(&mut e, "x");
        assert!(e.desfazer());
        e.apagar_atras();
        assert!(e.refazer());
        assert_eq!(e.texto(0), "x");
    }

    #[test]
    fn pagina_grande_guarda_menos_passos() {
        let grande = "a".repeat(200_000);
        let mut e = editor("", &[&grande]);
        for _ in 0..300 {
            e.inserir(" ");
        }
        assert_eq!(e.passado.len(), LIMITE_BYTES / (grande.len() + 299));
        assert!(e.desfazer());
        assert_eq!(e.texto(0).len(), 299);
        // acima de 1,6 MB ficam os 10 passos mínimos
        let mut e = editor("", &[&"a".repeat(5_000_000)]);
        for _ in 0..12 {
            e.inserir(" ");
        }
        assert_eq!(e.passado.len(), 10);
    }

    #[test]
    fn historico_guarda_200_passos() {
        let mut e = editor("", &[]);
        for _ in 0..205 {
            e.inserir(" ");
        }
        let mut n = 0;
        while e.desfazer() {
            n += 1;
        }
        assert_eq!(n, 200);
        assert_eq!(e.texto(0).len(), 5);
    }
}
