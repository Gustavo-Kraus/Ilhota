//! Modelo puro da página e do editor. "Linha" 0 é o título, a linha n é `blocos[n-1]`;
//! `car` conta chars.

use super::blocos::{ler_prefixo, prefixo, tipo_do_atalho, TipoBloco};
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
    /// Recuo (0 a 6): sobe com Tab; os blocos seguintes de recuo maior são seus filhos.
    #[serde(default, skip_serializing_if = "recuo_zero")]
    pub nivel: u8,
    /// Só vale em `Alternar`: filhos à mostra.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub aberto: bool,
    /// `Chamada`: o emoji. `Pagina`: o id da subpágina.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dado: String,
}

const NIVEL_MAX: u8 = 6;

fn recuo_zero(n: &u8) -> bool {
    *n == 0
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
    /// Id da página de que esta é subpágina (aparece aninhada na barra lateral).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pai: Option<String>,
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

fn abre(b: &Bloco, id: &str) -> bool {
    b.tipo == TipoBloco::Pagina && b.dado == id
}

impl Estado {
    fn ligar(&mut self, id: &str) -> bool {
        let b = &mut self.pagina.blocos;
        if b.iter().any(|b| abre(b, id)) {
            return false;
        }
        // o parágrafo vazio do fim continua sendo o último, para seguir escrevendo
        let sobra = b.last().is_some_and(|u| u.tipo == TipoBloco::Paragrafo && u.texto.is_empty());
        let linha = b.len() + usize::from(!sobra);
        b.insert(linha - 1, Bloco { tipo: TipoBloco::Pagina, dado: id.into(), ..Default::default() });
        for p in [Some(&mut self.cursor), self.ancora.as_mut()].into_iter().flatten() {
            p.linha += usize::from(p.linha >= linha);
        }
        true
    }

    fn desligar(&mut self, id: &str) -> bool {
        let b = &mut self.pagina.blocos;
        if !b.iter().any(|b| abre(b, id)) {
            return false;
        }
        self.ancora = None;
        let l = self.cursor.linha;
        if l > 0 && abre(&b[l - 1], id) {
            self.cursor.car = 0;
        }
        self.cursor.linha -= b[..l.saturating_sub(1)].iter().filter(|b| abre(b, id)).count();
        b.retain(|b| !abre(b, id));
        if b.is_empty() {
            b.push(Bloco::default());
        }
        normalizar(b);
        if self.cursor.linha > b.len() {
            self.cursor = Pos { linha: b.len(), car: 0 };
        }
        true
    }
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
    /// Ctrl+V em andamento: um espaço colado não dispara atalho de markdown.
    pub colando: bool,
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

/// Recuo válido: no máximo o do bloco de cima + 1 (0 no primeiro), nunca em título, até 6.
fn normalizar(blocos: &mut [Bloco]) {
    let mut acima: Option<u8> = None;
    for b in blocos {
        let teto = acima.map_or(0, |a| (a + 1).min(NIVEL_MAX));
        b.nivel = if b.tipo.e_titulo() { 0 } else { b.nivel.min(teto) };
        acima = Some(b.nivel);
    }
}

impl Editor {
    pub fn novo(mut pagina: Pagina) -> Editor {
        if pagina.blocos.is_empty() {
            pagina.blocos.push(Bloco::default());
        }
        normalizar(&mut pagina.blocos);
        Editor {
            pagina,
            cursor: Pos { linha: 0, car: 0 },
            ancora: None,
            passado: Vec::new(),
            futuro: Vec::new(),
            agrupa: false,
            colando: false,
        }
    }

    /// Tipo do bloco da linha (a 0, o título, é sempre parágrafo).
    pub fn tipo(&self, linha: usize) -> TipoBloco {
        linha.checked_sub(1).map_or(TipoBloco::Paragrafo, |n| self.pagina.blocos[n].tipo)
    }

    pub fn marcado(&self, linha: usize) -> bool {
        linha.checked_sub(1).is_some_and(|n| self.pagina.blocos[n].marcado)
    }

    /// Recuo do bloco (0 no título).
    pub fn nivel(&self, linha: usize) -> u8 {
        linha.checked_sub(1).map_or(0, |n| self.pagina.blocos[n].nivel)
    }

    /// Toggle aberto (só em `Alternar`).
    pub fn aberto(&self, linha: usize) -> bool {
        linha.checked_sub(1).is_some_and(|n| self.pagina.blocos[n].aberto)
    }

    /// Emoji da `Chamada` ou id da `Pagina`; vazio nos outros.
    pub fn dado(&self, linha: usize) -> &str {
        linha.checked_sub(1).map_or("", |n| &self.pagina.blocos[n].dado)
    }

    /// Posição numa lista numerada: 1 para o primeiro de uma sequência de `Numerada` do mesmo recuo
    /// (os filhos, de recuo maior, não interrompem a sequência).
    pub fn numero(&self, linha: usize) -> usize {
        let nv = self.nivel(linha);
        let mut n = 1;
        for l in (1..linha).rev() {
            match self.nivel(l).cmp(&nv) {
                std::cmp::Ordering::Greater => {}
                std::cmp::Ordering::Equal if self.tipo(l) == TipoBloco::Numerada => n += 1,
                _ => break,
            }
        }
        n
    }

    /// Última linha do bloco com seus filhos (os seguintes de recuo maior). Título e fora do intervalo: a própria linha.
    pub fn fim_do_bloco(&self, linha: usize) -> usize {
        if linha == 0 || linha >= self.linhas() {
            return linha;
        }
        let nv = self.nivel(linha);
        let mut fim = linha;
        while fim + 1 < self.linhas() && self.nivel(fim + 1) > nv {
            fim += 1;
        }
        fim
    }

    /// Falso se algum ancestral `Alternar` está fechado.
    // o desenho usa a versão em lote, `blocos_ui::visiveis`
    pub fn visivel(&self, linha: usize) -> bool {
        let mut nv = self.nivel(linha);
        for l in (1..linha).rev() {
            if nv == 0 {
                break;
            }
            if self.nivel(l) < nv {
                if self.tipo(l) == TipoBloco::Alternar && !self.aberto(l) {
                    return false;
                }
                nv = self.nivel(l);
            }
        }
        true
    }

    /// Se `linha` está escondida, abre os `Alternar` acima dela (um passo) e devolve `true`.
    fn revelar(&mut self, linha: usize) -> bool {
        if self.visivel(linha) {
            return false;
        }
        self.guardar();
        let mut nv = self.nivel(linha);
        for l in (1..linha).rev() {
            if self.nivel(l) < nv {
                if self.tipo(l) == TipoBloco::Alternar {
                    self.pagina.blocos[l - 1].aberto = true;
                }
                nv = self.nivel(l);
            }
        }
        self.agrupa = false;
        true
    }

    /// Tab: recua o bloco e seus filhos um nível (um passo). `false`, sem passo, se não pode:
    /// título, linha 0, primeiro bloco, já no máximo (o de cima + 1) ou algum filho passaria de 6.
    pub fn recuar(&mut self, linha: usize) -> bool {
        if linha < 2 || linha >= self.linhas() || self.tipo(linha).e_titulo() {
            return false;
        }
        let fim = self.fim_do_bloco(linha);
        let nv = self.nivel(linha);
        let maior = (linha..=fim).map(|l| self.nivel(l)).max().unwrap_or(0);
        if nv > self.nivel(linha - 1) || maior >= NIVEL_MAX {
            return false;
        }
        self.deslocar(linha, fim, 1);
        true
    }

    /// Shift+Tab: o inverso de `recuar`. `false` se o recuo já é 0.
    pub fn desrecuar(&mut self, linha: usize) -> bool {
        if linha == 0 || linha >= self.linhas() || self.nivel(linha) == 0 {
            return false;
        }
        let fim = self.fim_do_bloco(linha);
        self.deslocar(linha, fim, -1);
        true
    }

    fn deslocar(&mut self, de: usize, ate: usize, d: i8) {
        self.guardar();
        for b in &mut self.pagina.blocos[de - 1..ate] {
            b.nivel = b.nivel.saturating_add_signed(d);
        }
        self.agrupa = false;
    }

    /// Abre ou fecha um `Alternar` (um passo).
    pub fn alternar_aberto(&mut self, linha: usize) {
        if linha == 0 || linha >= self.linhas() || self.tipo(linha) != TipoBloco::Alternar {
            return;
        }
        self.guardar();
        let b = &mut self.pagina.blocos[linha - 1];
        b.aberto = !b.aberto;
        self.agrupa = false;
    }

    /// Emoji da chamada ou id da subpágina. Preencher um `dado` ainda vazio (a janela ao criar a
    /// página) não gasta passo: fica no passo da criação.
    pub fn definir_dado(&mut self, linha: usize, dado: &str) {
        if linha == 0 || linha >= self.linhas() || !matches!(self.tipo(linha), TipoBloco::Chamada | TipoBloco::Pagina) || self.dado(linha) == dado {
            return;
        }
        if !self.dado(linha).is_empty() {
            self.guardar();
        }
        self.pagina.blocos[linha - 1].dado = dado.into();
        self.agrupa = false;
    }

    /// Troca o tipo do bloco (um passo de desfazer). A divisória perde o texto.
    pub fn definir_tipo(&mut self, linha: usize, tipo: TipoBloco) {
        if linha == 0 || linha >= self.linhas() || self.tipo(linha) == tipo {
            return;
        }
        self.guardar();
        self.por_tipo(linha, tipo);
        self.agrupa = false;
    }

    /// Escolha no menu `/`: apaga da `/` (char `barra`) até o cursor e troca o tipo, num passo só.
    pub fn aplicar_menu(&mut self, linha: usize, barra: usize, tipo: TipoBloco) {
        if linha == 0 || linha >= self.linhas() {
            return;
        }
        self.guardar();
        let fim = if self.cursor.linha == linha { self.cursor.car } else { self.tamanho(linha) };
        let ini = barra.min(fim);
        let t = self.texto_mut(linha);
        let (a, b) = (byte(t, ini), byte(t, fim));
        t.replace_range(a..b, "");
        if self.cursor.linha == linha {
            self.cursor.car = ini;
        }
        self.ancora = None;
        self.agrupa = false;
        self.por_tipo(linha, tipo);
        if tipo.sem_texto() {
            self.paragrafo_depois(linha);
        }
    }

    /// Liga ou desliga a caixa de uma tarefa (um passo de desfazer).
    pub fn alternar_marcado(&mut self, linha: usize) {
        if linha == 0 || linha >= self.linhas() || self.tipo(linha) != TipoBloco::Tarefa {
            return;
        }
        self.guardar();
        let b = &mut self.pagina.blocos[linha - 1];
        b.marcado = !b.marcado;
        self.agrupa = false;
    }

    /// Troca o tipo sem guardar passo. Só tarefa fica marcada, só alternar aberto, `dado` some ao
    /// mudar de tipo (chamada nasce com 💡); divisória e página não têm texto; título não recua.
    fn por_tipo(&mut self, linha: usize, tipo: TipoBloco) {
        let b = &mut self.pagina.blocos[linha - 1];
        if b.tipo != tipo {
            b.dado = if tipo == TipoBloco::Chamada { "💡".into() } else { String::new() };
        }
        b.tipo = tipo;
        b.marcado &= tipo == TipoBloco::Tarefa;
        b.aberto &= tipo == TipoBloco::Alternar;
        normalizar(&mut self.pagina.blocos);
        if tipo.sem_texto() {
            let b = &mut self.pagina.blocos[linha - 1];
            b.texto.clear();
            if self.cursor.linha == linha {
                self.cursor.car = 0;
            }
            if self.ancora.is_some_and(|a| a.linha == linha) {
                self.ancora = None;
            }
        }
    }

    /// Insere um parágrafo vazio depois da linha e leva o cursor para ele.
    fn paragrafo_depois(&mut self, linha: usize) {
        let nivel = self.nivel(linha);
        self.pagina.blocos.insert(linha, Bloco { nivel, ..Default::default() });
        self.cursor = Pos { linha: linha + 1, car: 0 };
        self.ancora = None;
        self.agrupa = false;
    }

    /// Insere um parágrafo com `texto` depois do bloco `linha` e dos filhos dele, com o recuo do bloco
    /// (um passo), e leva o cursor ao fim dele. Devolve a linha nova (0 se `linha` não é bloco).
    pub fn inserir_paragrafo_apos(&mut self, linha: usize, texto: &str) -> usize {
        if linha == 0 || linha >= self.linhas() {
            return 0;
        }
        self.guardar();
        let (nivel, fim) = (self.nivel(linha), self.fim_do_bloco(linha));
        self.paragrafo_depois(fim);
        let b = &mut self.pagina.blocos[fim];
        (b.nivel, b.texto) = (nivel, texto.into());
        self.cursor.car = texto.chars().count();
        fim + 1
    }

    /// Apaga as linhas `de..=ate` (um passo). `cursor` diz onde o cursor fica.
    fn tirar(&mut self, de: usize, ate: usize, cursor: impl Fn(&Editor) -> Pos) {
        self.guardar();
        self.pagina.blocos.drain(de - 1..ate);
        if self.pagina.blocos.is_empty() {
            self.pagina.blocos.push(Bloco::default());
        }
        normalizar(&mut self.pagina.blocos);
        self.cursor = cursor(self);
        self.ancora = None;
        self.agrupa = false;
    }

    /// Apaga o bloco com seus filhos (um passo); se era o único, sobra um parágrafo vazio. Linha 0 e fora do intervalo: nada.
    pub fn apagar_bloco(&mut self, linha: usize) {
        if linha == 0 || linha >= self.linhas() {
            return;
        }
        if self.linhas() == 2 && self.texto(1).is_empty() && self.tipo(1) == TipoBloco::Paragrafo {
            return; // já é o parágrafo vazio de uma página vazia
        }
        self.tirar(linha, self.fim_do_bloco(linha), |e| {
            if linha < e.linhas() { Pos { linha, car: 0 } } else { Pos { linha: linha - 1, car: e.tamanho(linha - 1) } }
        });
    }

    /// Copia o bloco com seus filhos logo abaixo (um passo) e leva o cursor ao fim da cópia do bloco.
    pub fn duplicar_bloco(&mut self, linha: usize) {
        if linha == 0 || linha >= self.linhas() {
            return;
        }
        self.guardar();
        let fim = self.fim_do_bloco(linha);
        let copia = self.pagina.blocos[linha - 1..fim].to_vec();
        self.pagina.blocos.splice(fim..fim, copia);
        self.cursor = Pos { linha: fim + 1, car: self.tamanho(fim + 1) };
        self.ancora = None;
        self.agrupa = false;
    }

    /// Põe no fim o bloco `Página` que abre `id`, se ainda não há um.
    pub fn ligar_pagina(&mut self, id: &str) -> bool {
        self.em_todo_passo(|e| e.ligar(id))
    }

    /// Tira os blocos `Página` que abrem `id`; os blocos recuados embaixo deles ficam.
    pub fn desligar_pagina(&mut self, id: &str) -> bool {
        self.em_todo_passo(|e| e.desligar(id))
    }

    /// Muda a página e os passos de desfazer e refazer: o link acompanha o lugar da subpágina, que
    /// o Ctrl+Z não desfaz. `true` se a página de agora mudou.
    fn em_todo_passo(&mut self, f: impl Fn(&mut Estado) -> bool) -> bool {
        for e in self.passado.iter_mut().chain(&mut self.futuro) {
            f(e);
        }
        let mut e = self.estado();
        let mudou = f(&mut e);
        if mudou {
            self.voltar(e);
        }
        mudou
    }

    /// Leva o bloco com seus filhos para a linha `destino` (onde o bloco fica depois de mover).
    /// Cursor e âncora acompanham; o recuo é ajustado se não couber no novo lugar.
    /// `false` (sem passo) se alguma linha é 0 ou fora do intervalo, se o bloco não cabe ou se nada muda.
    pub fn mover_bloco(&mut self, linha: usize, destino: usize) -> bool {
        let n = self.linhas();
        let fim = self.fim_do_bloco(linha);
        if linha == 0 || destino == 0 || linha >= n || destino + (fim - linha) >= n || linha == destino {
            return false;
        }
        self.guardar();
        // ordem[i] = linha de origem do bloco que passa a ser a linha i + 1
        let mut ordem: Vec<usize> = (1..n).collect();
        let movidos: Vec<usize> = ordem.drain(linha - 1..fim).collect();
        ordem.splice(destino - 1..destino - 1, movidos);
        self.pagina.blocos = ordem.iter().map(|&o| self.pagina.blocos[o - 1].clone()).collect();
        normalizar(&mut self.pagina.blocos);
        let nova = |l: usize| ordem.iter().position(|&o| o == l).map_or(l, |i| i + 1);
        self.cursor.linha = nova(self.cursor.linha);
        if let Some(a) = &mut self.ancora {
            a.linha = nova(a.linha);
        }
        self.agrupa = false;
        true
    }

    /// Sobe o bloco para antes do irmão (com os filhos dele) ou do pai de cima.
    pub fn mover_para_cima(&mut self, linha: usize) -> bool {
        if linha < 2 || linha >= self.linhas() {
            return false;
        }
        let mut p = linha - 1;
        while p > 1 && self.nivel(p) > self.nivel(linha) {
            p -= 1;
        }
        self.mover_bloco(linha, p)
    }

    /// Desce o bloco para depois do bloco seguinte (com os filhos dele).
    pub fn mover_para_baixo(&mut self, linha: usize) -> bool {
        let seguinte = self.fim_do_bloco(linha) + 1;
        if linha == 0 || seguinte >= self.linhas() {
            return false;
        }
        self.mover_bloco(linha, linha + self.fim_do_bloco(seguinte) - seguinte + 1)
    }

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
        // várias linhas levam o prefixo markdown dos blocos cujo começo está na seleção
        let md = de.linha != ate.linha;
        let linhas: Vec<String> = (de.linha..=ate.linha)
            .map(|l| {
                let s = self.texto(l);
                let ini = if l == de.linha { byte(s, de.car) } else { 0 };
                let fim = if l == ate.linha { byte(s, ate.car) } else { s.len() };
                let inclui = md && l >= 1 && (l != de.linha || de.car == 0) && (l != ate.linha || ate.car > 0);
                let p = if inclui { prefixo(self.tipo(l), self.marcado(l), self.numero(l)) } else { String::new() };
                format!("{p}{}", &s[ini..fim])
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
        let (mut de, mut ate) = selecao.unwrap_or((self.cursor, self.cursor));
        let em_divisoria = de.linha >= 1 && self.tipo(de.linha).sem_texto();
        let em_codigo = de.linha >= 1 && self.tipo(de.linha) == TipoBloco::Codigo;
        if em_divisoria || !(letra && self.agrupa && selecao.is_none()) {
            self.guardar();
        }
        if em_divisoria {
            // a divisória não tem texto: o que entra vai para um parágrafo depois dela
            if selecao.is_none() {
                self.paragrafo_depois(de.linha);
                (de, ate) = (self.cursor, self.cursor);
            } else {
                self.por_tipo(de.linha, TipoBloco::Paragrafo);
            }
        }
        // atalho de markdown: um espaço digitado depois de exatamente `#`, `-`, `1.`... num parágrafo
        let atalho = (unico == Some(' ') && !self.colando && selecao.is_none() && de.linha >= 1 && self.tipo(de.linha) == TipoBloco::Paragrafo)
            .then(|| {
                let antes: String = self.texto(de.linha).chars().take(de.car).collect();
                tipo_do_atalho(&antes).map(|t| (t, de.car + 1))
            })
            .flatten();
        // várias linhas coladas: lê os prefixos markdown (uma linha só entra literal)
        let mut lidos: Vec<Option<(TipoBloco, bool)>> = Vec::new();
        let mut texto = limpo.clone();
        if limpo.contains('\n') {
            let resto = self.texto(ate.linha);
            let resto_vazio = byte(resto, ate.car) == resto.len();
            let primeira = de.linha >= 1 && de.car == 0 && self.tipo(de.linha) == TipoBloco::Paragrafo;
            // dentro de código tudo entra literal
            let partes: Vec<&str> = limpo.split('\n').collect();
            let ultima = partes.len() - 1;
            texto.clear();
            for (i, p) in partes.iter().enumerate() {
                // divisória no fim só se não sobra texto depois dela
                let lido = ((i > 0 && !em_codigo) || primeira)
                    .then(|| ler_prefixo(p))
                    .flatten()
                    .filter(|(t, ..)| *t != TipoBloco::Divisoria || i < ultima || resto_vazio);
                if i > 0 {
                    texto.push('\n');
                }
                texto.push_str(lido.map_or(*p, |l| l.2));
                lidos.push(lido.map(|l| (l.0, l.1)));
            }
        }
        self.substituir(de, ate, &texto);
        for (i, l) in lidos.iter().enumerate() {
            if let Some((t, m)) = *l {
                self.por_tipo(de.linha + i, t);
                self.pagina.blocos[de.linha + i - 1].marcado = m;
            }
        }
        if em_codigo {
            // as linhas novas de um código também são código
            for b in &mut self.pagina.blocos[de.linha..self.cursor.linha] {
                b.tipo = TipoBloco::Codigo;
            }
        }
        self.agrupa = letra || unico == Some(' ');
        if let Some((t, n)) = atalho {
            // passo próprio: desfazer volta ao texto digitado ("# ")
            self.agrupa = false;
            self.guardar();
            let linha = self.cursor.linha;
            let s = self.texto_mut(linha);
            *s = s.chars().skip(n).collect();
            self.cursor.car = 0;
            self.por_tipo(linha, t);
        }
    }

    pub fn enter(&mut self) {
        // página nova: o parágrafo vazio já está lá, não cria outro
        let fim_do_titulo = Pos { linha: 0, car: self.tamanho(0) };
        if self.selecao().is_none() && self.cursor == fim_do_titulo && self.linhas() == 2 && self.texto(1).is_empty() {
            self.ir_para(Pos { linha: 1, car: 0 }, false);
            return;
        }
        let selecao = self.selecao();
        let (de, _) = selecao.unwrap_or((self.cursor, self.cursor));
        let l = de.linha;
        if selecao.is_none() && l >= 1 {
            let (tipo, n) = (self.tipo(l), self.tamanho(l));
            let divisoria = tipo == TipoBloco::Paragrafo && self.texto(l) == "---" && de.car == 3;
            if tipo.sem_texto() || divisoria {
                self.guardar();
                if divisoria {
                    self.por_tipo(l, TipoBloco::Divisoria);
                }
                self.paragrafo_depois(l);
                return;
            }
            let nivel = self.nivel(l);
            if n == 0 && nivel > 0 && (tipo.sai_no_vazio() || tipo == TipoBloco::Paragrafo) {
                self.desrecuar(l);
                return;
            }
            if n == 0 && tipo.sai_no_vazio() {
                return self.definir_tipo(l, TipoBloco::Paragrafo);
            }
            if de.car == 0 && n > 0 {
                // bloco acima, o atual fica como está
                self.guardar();
                let acima = if tipo.e_lista() || tipo == TipoBloco::Codigo { tipo } else { TipoBloco::Paragrafo };
                self.pagina.blocos.insert(l - 1, Bloco { tipo: acima, nivel, ..Default::default() });
                self.cursor = Pos { linha: l + 1, car: 0 };
                self.ancora = None;
                self.agrupa = false;
                return;
            }
        }
        let (tipo, nivel) = (self.tipo(l), self.nivel(l));
        self.inserir("\n");
        if l >= 1 && self.cursor.linha > l {
            let novo = &mut self.pagina.blocos[self.cursor.linha - 1];
            if tipo.e_lista() {
                novo.tipo = tipo; // o bloco novo herda só o tipo de lista (código herda em `inserir`)
            } else if tipo == TipoBloco::Alternar {
                // vira filho do toggle, que abre
                novo.nivel = (nivel + 1).min(NIVEL_MAX);
                self.pagina.blocos[l - 1].aberto = true;
            }
        }
    }

    pub fn apagar_atras(&mut self) {
        let l = self.cursor.linha;
        if self.selecao().is_none() && l >= 1 {
            let tipo = self.tipo(l);
            if tipo.sem_texto() {
                if self.revelar(l - 1) {
                    return;
                }
                return self.tirar(l, l, |e| Pos { linha: l - 1, car: e.tamanho(l - 1) });
            }
            if self.cursor.car == 0 && !tipo.e_paragrafo() {
                return self.definir_tipo(l, TipoBloco::Paragrafo);
            }
            // não funde (nem apaga) o que está escondido: abre o alternar e para aí
            if self.cursor.car == 0 && tipo.e_paragrafo() && self.revelar(l - 1) {
                return;
            }
            if self.cursor.car == 0 && l >= 2 && self.tipo(l - 1).sem_texto() {
                return self.tirar(l - 1, l - 1, |_| Pos { linha: l - 1, car: 0 });
            }
        }
        self.apagar(self.anterior(self.cursor), self.cursor);
    }

    pub fn apagar_frente(&mut self) {
        let l = self.cursor.linha;
        if self.selecao().is_none() && l >= 1 && self.tipo(l).sem_texto() {
            return self.tirar(l, l, |e| {
                if l < e.linhas() { Pos { linha: l, car: 0 } } else { Pos { linha: l - 1, car: e.tamanho(l - 1) } }
            });
        }
        let fim = self.selecao().is_none() && self.cursor.car == self.tamanho(l);
        if fim && l + 1 < self.linhas() && self.revelar(l + 1) {
            return;
        }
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
        // divisória e página não guardam texto: o que sobrar delas vira parágrafo
        if de.linha >= 1 && self.tipo(de.linha).sem_texto() {
            self.por_tipo(de.linha, TipoBloco::Paragrafo);
        }
        let nivel = self.nivel(de.linha);
        self.pagina.blocos.drain(de.linha..ate.linha);
        let primeira = self.texto_mut(de.linha);
        primeira.truncate(byte(primeira, de.car));
        let mut partes = s.split('\n');
        primeira.push_str(partes.next().unwrap_or(""));
        let mut linha = de.linha;
        for parte in partes {
            self.pagina.blocos.insert(linha, Bloco { texto: parte.into(), nivel, ..Default::default() });
            linha += 1;
        }
        let car = self.tamanho(linha);
        self.texto_mut(linha).push_str(&resto);
        if self.pagina.blocos.is_empty() {
            self.pagina.blocos.push(Bloco::default());
        }
        normalizar(&mut self.pagina.blocos);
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

    use TipoBloco::{Alternar, Chamada, Citacao, Codigo, Divisoria, Marcador, Numerada, Paragrafo, Tarefa, Titulo1, Titulo2, Titulo3, Titulo4};

    fn editor_t(blocos: &[(&str, TipoBloco)]) -> Editor {
        Editor::novo(Pagina {
            titulo: "T".into(),
            blocos: blocos.iter().map(|(t, tipo)| Bloco { texto: (*t).into(), tipo: *tipo, ..Default::default() }).collect(),
            ..Default::default()
        })
    }

    fn tipos(e: &Editor) -> Vec<TipoBloco> {
        (1..e.linhas()).map(|l| e.tipo(l)).collect()
    }

    #[test]
    fn enter_em_lista_continua_e_item_vazio_sai() {
        let mut e = editor_t(&[("ab", Tarefa)]);
        e.alternar_marcado(1);
        e.ir_para(pos(1, 2), false);
        e.enter();
        assert_eq!((linhas(&e), tipos(&e)), (vec!["T".into(), "ab".into(), "".into()], vec![Tarefa, Tarefa]));
        assert_eq!((e.marcado(1), e.marcado(2), e.cursor), (true, false, pos(2, 0)));
        e.enter(); // item vazio vira parágrafo
        assert_eq!((tipos(&e), e.cursor), (vec![Tarefa, Paragrafo], pos(2, 0)));
        // numerada continua e conta
        let mut e = editor_t(&[("a", Numerada)]);
        e.ir_para(pos(1, 1), false);
        e.enter();
        assert_eq!((tipos(&e), e.numero(2)), (vec![Numerada, Numerada], 2));
        // desfazer: um passo por Enter
        assert!(e.desfazer());
        assert_eq!(linhas(&e), ["T", "a"]);
    }

    #[test]
    fn enter_no_meio_herda_lista_mas_nao_titulo() {
        // não parte o emoji
        let mut e = editor_t(&[("a👍🏽é", Marcador)]);
        e.ir_para(pos(1, 3), false);
        assert_eq!(e.cursor, pos(1, 3));
        e.enter();
        assert_eq!((linhas(&e), tipos(&e)), (vec!["T".into(), "a👍🏽".into(), "é".into()], vec![Marcador, Marcador]));
        for t in [Titulo1, Titulo3, Titulo4, Citacao, Chamada] {
            let mut e = editor_t(&[("abçd", t)]);
            e.ir_para(pos(1, 2), false);
            e.enter();
            assert_eq!((linhas(&e), tipos(&e)), (vec!["T".into(), "ab".into(), "çd".into()], vec![t, Paragrafo]));
            // no fim também cria parágrafo
            let mut e = editor_t(&[("ab", t)]);
            e.ir_para(pos(1, 2), false);
            e.enter();
            assert_eq!(tipos(&e), [t, Paragrafo]);
        }
    }

    #[test]
    fn enter_no_comeco_insere_bloco_acima() {
        let mut e = editor_t(&[("ção", Titulo2), ("x", Marcador)]);
        e.ir_para(pos(1, 0), false);
        e.enter();
        assert_eq!((linhas(&e), tipos(&e), e.cursor), (vec!["T".into(), "".into(), "ção".into(), "x".into()], vec![Paragrafo, Titulo2, Marcador], pos(2, 0)));
        e.ir_para(pos(3, 0), false);
        e.enter();
        assert_eq!((tipos(&e), e.cursor), (vec![Paragrafo, Titulo2, Marcador, Marcador], pos(4, 0)));
        assert!(e.desfazer());
        assert_eq!(tipos(&e), [Paragrafo, Titulo2, Marcador]);
        // citação vazia: Enter sai dela (vira parágrafo)
        let mut e = editor_t(&[("", Citacao)]);
        e.ir_para(pos(1, 0), false);
        e.enter();
        assert_eq!((tipos(&e), e.cursor), (vec![Paragrafo], pos(1, 0)));
    }

    #[test]
    fn backspace_no_comeco_vira_paragrafo_sem_juntar() {
        let mut e = editor_t(&[("a", Paragrafo), ("bç", Titulo1)]);
        e.ir_para(pos(2, 0), false);
        e.apagar_atras();
        assert_eq!((linhas(&e), tipos(&e), e.cursor), (vec!["T".into(), "a".into(), "bç".into()], vec![Paragrafo, Paragrafo], pos(2, 0)));
        e.apagar_atras(); // agora junta
        assert_eq!(linhas(&e), ["T", "abç"]);
        assert!(e.desfazer());
        assert!(e.desfazer());
        assert_eq!(tipos(&e), [Paragrafo, Titulo1]);
        // no meio do texto, só apaga a letra
        e.ir_para(pos(2, 1), false);
        e.apagar_atras();
        assert_eq!((e.texto(2), e.tipo(2)), ("ç", Titulo1));
    }

    #[test]
    fn divisoria_cursor_para_nela_e_digitar_cria_paragrafo() {
        let mut e = editor_t(&[("a", Paragrafo), ("", Divisoria), ("b", Paragrafo)]);
        e.ir_para(pos(1, 1), false);
        e.mover(Mov::Dir, false);
        assert_eq!(e.cursor, pos(2, 0));
        e.mover(Mov::Dir, false);
        assert_eq!(e.cursor, pos(3, 0));
        e.mover(Mov::Esq, false);
        digitar(&mut e, "oi");
        assert_eq!((linhas(&e), tipos(&e), e.cursor), (vec!["T".into(), "a".into(), "".into(), "oi".into(), "b".into()], vec![Paragrafo, Divisoria, Paragrafo, Paragrafo], pos(3, 2)));
        // criar o parágrafo e digitar nele é um passo só
        assert!(e.desfazer());
        assert_eq!((tipos(&e), e.cursor), (vec![Paragrafo, Divisoria, Paragrafo], pos(2, 0)));
        // Enter nela cria parágrafo depois
        let mut e = editor_t(&[("", Divisoria)]);
        e.ir_para(pos(1, 0), false);
        e.enter();
        assert_eq!((tipos(&e), e.cursor), (vec![Divisoria, Paragrafo], pos(2, 0)));
        // colar nela
        let mut e = editor_t(&[("", Divisoria)]);
        e.ir_para(pos(1, 0), false);
        e.inserir("x");
        assert_eq!((tipos(&e), e.texto(2)), (vec![Divisoria, Paragrafo], "x"));
    }

    #[test]
    fn divisoria_backspace_e_delete_apagam() {
        // Backspace nela
        let mut e = editor_t(&[("a", Paragrafo), ("", Divisoria), ("b", Paragrafo)]);
        e.ir_para(pos(2, 0), false);
        e.apagar_atras();
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "a".into(), "b".into()], pos(1, 1)));
        assert!(e.desfazer());
        assert_eq!(tipos(&e), [Paragrafo, Divisoria, Paragrafo]);
        // Delete nela: o cursor fica no bloco seguinte
        e.ir_para(pos(2, 0), false);
        e.apagar_frente();
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "a".into(), "b".into()], pos(2, 0)));
        // Backspace no começo do bloco logo depois
        let mut e = editor_t(&[("a", Paragrafo), ("", Divisoria), ("b", Paragrafo)]);
        e.ir_para(pos(3, 0), false);
        e.apagar_atras();
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "a".into(), "b".into()], pos(2, 0)));
        // única divisória: sobra um parágrafo
        let mut e = editor_t(&[("", Divisoria)]);
        e.ir_para(pos(1, 0), false);
        e.apagar_frente();
        assert_eq!((linhas(&e), tipos(&e)), (vec!["T".into(), "".into()], vec![Paragrafo]));
        // Delete na última divisória volta ao fim do bloco de cima
        let mut e = editor_t(&[("ab", Paragrafo), ("", Divisoria)]);
        e.ir_para(pos(2, 0), false);
        e.apagar_frente();
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "ab".into()], pos(1, 2)));
    }

    #[test]
    fn atalhos_de_markdown() {
        for (prefixo, tipo) in [("#", Titulo1), ("##", Titulo2), ("###", Titulo3), ("-", Marcador), ("*", Marcador), ("1.", Numerada), ("27.", Numerada), ("[]", Tarefa), (">", Citacao), ("####", Titulo4), (">>", Alternar), ("```", Codigo)] {
            let mut e = editor_t(&[("", Paragrafo)]);
            e.ir_para(pos(1, 0), false);
            digitar(&mut e, prefixo);
            digitar(&mut e, " ");
            assert_eq!((e.tipo(1), e.texto(1), e.cursor), (tipo, "", pos(1, 0)), "{prefixo}");
            digitar(&mut e, "ação");
            // Ctrl+Z desfaz a letra e volta a "# "
            e.desfazer();
            assert_eq!((e.tipo(1), e.texto(1)), (tipo, ""));
            e.desfazer();
            assert_eq!((e.tipo(1), e.texto(1)), (Paragrafo, format!("{prefixo} ").as_str()), "{prefixo}");
            e.desfazer();
            assert_eq!(e.texto(1), prefixo);
            assert!(e.refazer() && e.refazer());
            assert_eq!(e.tipo(1), tipo);
        }
        // o texto depois do cursor fica
        let mut e = editor_t(&[("fim", Paragrafo)]);
        e.ir_para(pos(1, 0), false);
        digitar(&mut e, "# ");
        assert_eq!((e.tipo(1), e.texto(1)), (Titulo1, "fim"));
    }

    #[test]
    fn atalho_so_vale_digitado_no_comeco_de_paragrafo() {
        // título (linha 0), colar, texto antes, outro tipo, seleção, dois espaços
        let mut e = editor_t(&[("", Paragrafo)]);
        digitar(&mut e, "# ");
        assert_eq!((e.texto(0), e.tipo(1)), ("# T", Paragrafo));
        e.ir_para(pos(1, 0), false);
        e.inserir("# ");
        assert_eq!((e.texto(1), e.tipo(1)), ("# ", Paragrafo));
        for (texto, tipo) in [("a#", Paragrafo), (" #", Paragrafo), ("#", Citacao)] {
            let mut e = editor_t(&[("", tipo)]);
            e.ir_para(pos(1, 0), false);
            digitar(&mut e, texto);
            digitar(&mut e, " ");
            assert_eq!((e.tipo(1), e.texto(1)), (tipo, format!("{texto} ").as_str()), "{texto}");
        }
        let mut e = editor_t(&[("#", Paragrafo)]);
        e.ir_para(pos(1, 1), false);
        e.inserir(" ");
        e.inserir(" ");
        assert_eq!((e.tipo(1), e.texto(1)), (Titulo1, " "));
        // "1.5 " não vira lista, "a." também não
        for t in ["1.5", "a.", "."] {
            assert!(tipo_do_atalho(t).is_none(), "{t}");
        }
    }

    #[test]
    fn tres_tracos_e_enter_viram_divisoria() {
        let mut e = editor_t(&[("", Paragrafo)]);
        e.ir_para(pos(1, 0), false);
        digitar(&mut e, "---");
        assert_eq!(e.tipo(1), Paragrafo);
        e.enter();
        assert_eq!((tipos(&e), linhas(&e), e.cursor), (vec![Divisoria, Paragrafo], vec!["T".into(), "".into(), "".into()], pos(2, 0)));
        assert!(e.desfazer());
        assert_eq!((tipos(&e), e.texto(1)), (vec![Paragrafo], "---"));
        // "----" não vale
        let mut e = editor_t(&[("----", Paragrafo)]);
        e.ir_para(pos(1, 4), false);
        e.enter();
        assert_eq!(tipos(&e), [Paragrafo, Paragrafo]);
    }

    #[test]
    fn definir_tipo_marcar_e_menu_com_desfazer() {
        let mut e = editor_t(&[("ação", Paragrafo)]);
        e.definir_tipo(0, Titulo1);
        e.definir_tipo(1, Paragrafo); // mesmo tipo: nada
        assert!(!e.desfazer());
        e.definir_tipo(1, Tarefa);
        e.alternar_marcado(1);
        assert!(e.marcado(1));
        e.alternar_marcado(0);
        e.definir_tipo(1, Citacao);
        assert!(!e.marcado(1));
        assert!(e.desfazer() && e.desfazer());
        assert_eq!((e.tipo(1), e.marcado(1)), (Tarefa, false));
        assert!(e.desfazer());
        assert_eq!(e.tipo(1), Paragrafo);
        // só tarefa marca
        e.alternar_marcado(1);
        assert!(!e.marcado(1));
        // divisória perde o texto e o cursor vai ao começo
        e.ir_para(pos(1, 2), false);
        e.definir_tipo(1, Divisoria);
        assert_eq!((e.texto(1), e.cursor), ("", pos(1, 0)));
        assert!(e.desfazer());
        assert_eq!(e.texto(1), "ação");
        assert_eq!(e.cursor, pos(1, 2));
        // menu: apaga da barra até o cursor num passo só
        let mut e = editor_t(&[("", Paragrafo)]);
        e.ir_para(pos(1, 0), false);
        digitar(&mut e, "/tít");
        e.aplicar_menu(1, 0, Titulo2);
        assert_eq!((e.tipo(1), e.texto(1), e.cursor), (Titulo2, "", pos(1, 0)));
        assert!(e.desfazer());
        assert_eq!((e.tipo(1), e.texto(1), e.cursor), (Paragrafo, "/tít", pos(1, 4)));
        assert!(e.refazer());
        assert_eq!(e.tipo(1), Titulo2);
        // menu com Divisória: cursor num parágrafo novo depois
        let mut e = editor_t(&[("", Paragrafo), ("x", Paragrafo)]);
        e.ir_para(pos(1, 0), false);
        digitar(&mut e, "/di");
        e.aplicar_menu(1, 0, Divisoria);
        assert_eq!((tipos(&e), linhas(&e), e.cursor), (vec![Divisoria, Paragrafo, Paragrafo], vec!["T".into(), "".into(), "".into(), "x".into()], pos(2, 0)));
        assert!(e.desfazer());
        assert_eq!((tipos(&e), e.texto(1)), (vec![Paragrafo, Paragrafo], "/di"));
        // texto antes da barra fica; escolha fora da linha do cursor não quebra
        let mut e = editor_t(&[("ab/x", Paragrafo)]);
        e.ir_para(pos(1, 4), false);
        e.aplicar_menu(1, 2, Marcador);
        assert_eq!((e.texto(1), e.tipo(1), e.cursor), ("ab", Marcador, pos(1, 2)));
        e.aplicar_menu(9, 0, Citacao);
        e.aplicar_menu(0, 0, Citacao);
    }

    #[test]
    fn tipos_vao_para_o_json_so_quando_fogem_do_padrao() {
        let json = r#"{"id":"p","titulo":"T","blocos":[{"texto":"a"},{"texto":"b","tipo":"Tarefa","marcado":true},{"texto":"c","tipo":"Gaveta"}]}"#;
        let p: Pagina = serde_json::from_str(json).unwrap();
        assert_eq!((p.blocos[1].tipo, p.blocos[1].marcado, p.blocos[2].tipo), (Tarefa, true, Paragrafo));
        let fase1 = r#"{"id":"p","titulo":"T","blocos":[{"texto":"a"},{"texto":"b"}]}"#;
        let p: Pagina = serde_json::from_str(fase1).unwrap();
        let saida = serde_json::to_string(&p).unwrap();
        assert!(!saida.contains("Paragrafo") && !saida.contains("marcado"), "{saida}");
        // editar sem usar tipos não muda o formato dos blocos
        let mut e = Editor::novo(p);
        e.ir_para(pos(1, 1), false);
        e.enter();
        digitar(&mut e, "z");
        assert!(!serde_json::to_string(&e.pagina).unwrap().contains("tipo\":\"P"));
    }

    #[test]
    fn copiar_com_prefixos_e_colar_volta_igual() {
        let mut e = editor_t(&[
            ("Título", Titulo1),
            ("sub", Titulo3),
            ("um", Marcador),
            ("dois ❤️", Numerada),
            ("tres", Numerada),
            ("fazer", Tarefa),
            ("feito", Tarefa),
            ("", Divisoria),
            ("fala é", Citacao),
            ("texto", Paragrafo),
            ("sub4", Titulo4),
            ("abre", Alternar),
            ("x = 1", Codigo),
        ]);
        e.alternar_marcado(7);
        e.selecionar_tudo();
        let copiado = e.texto_selecionado();
        assert_eq!(copiado, "T\n# Título\n### sub\n- um\n1. dois ❤️\n2. tres\n[ ] fazer\n[x] feito\n---\n> fala é\ntexto\n#### sub4\n>> abre\n``` x = 1");
        // cola numa página vazia: o primeiro pedaço (o título) é literal
        let mut v = editor_t(&[]);
        v.selecionar_tudo();
        v.inserir(&copiado);
        assert_eq!(v.pagina.blocos, e.pagina.blocos);
        assert_eq!(e.tipo(13), Codigo);
        assert_eq!(v.pagina.titulo, "T");
        assert_eq!(v.cursor, pos(13, 5));
        // um passo só
        assert!(v.desfazer());
        assert_eq!((v.linhas(), v.texto(0)), (2, "T"));
        assert!(!v.desfazer());
        assert!(v.refazer());
        assert_eq!(v.linhas(), 14);
    }

    #[test]
    fn colar_uma_linha_e_literal_e_varias_leem_prefixos() {
        let mut e = editor_t(&[("", Paragrafo)]);
        e.ir_para(pos(1, 0), false);
        e.inserir("# solto");
        assert_eq!((e.tipo(1), e.texto(1)), (Paragrafo, "# solto"));
        // várias linhas no começo de um parágrafo vazio: a primeira também vale
        let mut e = editor_t(&[("", Paragrafo)]);
        e.ir_para(pos(1, 0), false);
        e.inserir("- a\n> b\n#semespaco\n12. c");
        assert_eq!((tipos(&e), linhas(&e)), (vec![Marcador, Citacao, Paragrafo, Numerada], vec!["T".into(), "a".into(), "b".into(), "#semespaco".into(), "c".into()]));
        // no meio do texto, a primeira linha é literal e o resto do bloco vai para o fim
        let mut e = editor_t(&[("abcd", Paragrafo)]);
        e.ir_para(pos(1, 2), false);
        e.inserir("- x\n- y");
        assert_eq!((tipos(&e), linhas(&e)), (vec![Paragrafo, Marcador], vec!["T".into(), "ab- x".into(), "ycd".into()]));
        // divisória colada no fim com texto depois fica literal
        let mut e = editor_t(&[("zz", Paragrafo)]);
        e.ir_para(pos(1, 0), false);
        e.inserir("a\n---");
        assert_eq!((tipos(&e), e.texto(2)), (vec![Paragrafo, Paragrafo], "---zz"));
        // em bloco que já tem tipo, a primeira linha não troca o tipo
        let mut e = editor_t(&[("", Citacao)]);
        e.ir_para(pos(1, 0), false);
        e.inserir("- a\n- b");
        assert_eq!(tipos(&e), [Citacao, Marcador]);
        // seleção parcial e uma linha só: sem prefixos
        let mut e = editor_t(&[("abc", Titulo1)]);
        e.ir_para(pos(1, 0), false);
        e.ir_para(pos(1, 2), true);
        assert_eq!(e.texto_selecionado(), "ab");
        // seleção que termina no começo de um bloco não leva o prefixo dele
        let mut e = editor_t(&[("a", Marcador), ("b", Marcador)]);
        e.ir_para(pos(1, 0), false);
        e.ir_para(pos(2, 0), true);
        assert_eq!(e.texto_selecionado(), "- a\n");
    }

    #[test]
    fn corrigidos_ancora_divisoria_e_espaco_colado() {
        // Enter no começo não deixa seleção fantasma
        let mut e = editor_t(&[("ab", Paragrafo)]);
        e.ir_para(pos(1, 0), false);
        e.ir_para(pos(1, 0), true);
        e.enter();
        assert!(e.selecao().is_none());
        e.inserir("x");
        assert_eq!(linhas(&e), ["T", "", "xab"]);
        // apagar seleção que começa na divisória não deixa texto nela
        for frente in [false, true] {
            let mut e = editor_t(&[("a", Paragrafo), ("", Divisoria), ("bcd", Paragrafo)]);
            e.ir_para(pos(2, 0), false);
            e.ir_para(pos(3, 1), true);
            if frente { e.apagar_frente() } else { e.apagar_atras() }
            assert_eq!((linhas(&e), tipos(&e)), (vec!["T".into(), "a".into(), "cd".into()], vec![Paragrafo, Paragrafo]));
            e.enter();
            assert_eq!(linhas(&e).len(), 4);
        }
        // espaço colado não vira atalho; digitado vira
        let mut e = editor_t(&[("#", Paragrafo)]);
        e.ir_para(pos(1, 1), false);
        e.colando = true;
        e.inserir(" ");
        assert_eq!((e.texto(1), e.tipo(1)), ("# ", Paragrafo));
        let mut e = editor_t(&[("#", Paragrafo)]);
        e.ir_para(pos(1, 1), false);
        e.inserir(" ");
        assert_eq!((e.texto(1), e.tipo(1)), ("", Titulo1));
    }

    #[test]
    fn apagar_bloco_cursor_limites_e_ultimo() {
        let mut e = editor("T", &["aé", "b👨‍👩‍👧", "c"]);
        e.apagar_bloco(0);
        e.apagar_bloco(9);
        assert_eq!(linhas(&e), ["T", "aé", "b👨‍👩‍👧", "c"]);
        assert!(!e.desfazer());
        e.apagar_bloco(2);
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "aé".into(), "c".into()], pos(2, 0)));
        e.apagar_bloco(2); // o último: cursor no fim do anterior
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "aé".into()], pos(1, 2)));
        e.apagar_bloco(1);
        assert_eq!((linhas(&e), e.cursor, e.tipo(1)), (vec!["T".into(), "".into()], pos(1, 0), Paragrafo));
        e.apagar_bloco(1); // único e já vazio: continua um parágrafo vazio
        assert_eq!(linhas(&e), ["T", ""]);
        assert!(e.desfazer() && e.desfazer() && e.desfazer() && !e.desfazer());
        assert_eq!(linhas(&e), ["T", "aé", "b👨‍👩‍👧", "c"]);
        assert!(e.refazer());
        assert_eq!(linhas(&e), ["T", "aé", "c"]);
    }

    #[test]
    fn apagar_divisoria_e_tarefa() {
        let mut e = editor_t(&[("a", Paragrafo), ("", Divisoria), ("t", Tarefa)]);
        e.apagar_bloco(2);
        assert_eq!(tipos(&e), [Paragrafo, Tarefa]);
        e.apagar_bloco(1);
        e.apagar_bloco(1);
        assert_eq!((tipos(&e), e.linhas()), (vec![Paragrafo], 2));
    }

    #[test]
    fn duplicar_bloco_copia_tipo_e_marcado() {
        let mut e = editor_t(&[("a😀", Tarefa), ("", Divisoria)]);
        e.pagina.blocos[0].marcado = true;
        e.duplicar_bloco(0);
        e.duplicar_bloco(3);
        assert_eq!(e.linhas(), 3);
        e.duplicar_bloco(1);
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "a😀".into(), "a😀".into(), "".into()], pos(2, 2)));
        assert_eq!(tipos(&e), [Tarefa, Tarefa, Divisoria]);
        assert!(e.marcado(1) && e.marcado(2));
        e.duplicar_bloco(3);
        assert_eq!((tipos(&e), e.cursor), (vec![Tarefa, Tarefa, Divisoria, Divisoria], pos(4, 0)));
        assert!(e.desfazer() && e.desfazer());
        assert_eq!(e.linhas(), 3);
        assert!(e.refazer());
        assert_eq!(e.linhas(), 4);
    }

    #[test]
    fn mover_bloco_cursor_ancora_numeracao_e_limites() {
        let mut e = editor_t(&[("a", Numerada), ("é", Numerada), ("😀", Numerada), ("", Divisoria), ("z", Paragrafo)]);
        assert_eq!((e.numero(1), e.numero(3)), (1, 3));
        e.ir_para(pos(3, 1), false);
        e.ancora = Some(pos(2, 0));
        assert!(e.mover_bloco(3, 1)); // 😀 sobe para o topo
        assert_eq!(linhas(&e), ["T", "😀", "a", "é", "", "z"]);
        assert_eq!((e.cursor, e.ancora), (pos(1, 1), Some(pos(3, 0))));
        assert_eq!((e.numero(1), e.numero(3)), (1, 3));
        assert!(e.mover_bloco(1, 5)); // para baixo, passando pela divisória
        assert_eq!(linhas(&e), ["T", "a", "é", "", "z", "😀"]);
        assert_eq!((e.cursor, e.ancora), (pos(5, 1), Some(pos(2, 0))));
        assert_eq!((e.numero(1), e.numero(2), e.numero(3), e.numero(5)), (1, 2, 3, 1));
        // limites: nada muda e nada vai para o histórico
        let n = e.passado.len();
        assert!(!e.mover_bloco(0, 2) && !e.mover_bloco(2, 0) && !e.mover_bloco(2, 2) && !e.mover_bloco(2, 6) && !e.mover_bloco(6, 2));
        assert!(!e.mover_para_cima(1) && !e.mover_para_cima(0) && !e.mover_para_baixo(5) && !e.mover_para_baixo(0));
        assert_eq!(e.passado.len(), n);
        assert!(e.mover_para_cima(2) && e.mover_para_baixo(1));
        assert_eq!(linhas(&e), ["T", "a", "é", "", "z", "😀"]);
        // um passo cada
        assert!(e.desfazer() && e.desfazer());
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "a".into(), "é".into(), "".into(), "z".into(), "😀".into()], pos(5, 1)));
        assert!(e.desfazer());
        assert_eq!(linhas(&e), ["T", "😀", "a", "é", "", "z"]);
        assert!(e.refazer());
        assert_eq!((e.numero(2), e.cursor), (2, pos(5, 1)));
    }

    #[test]
    fn mover_com_cursor_no_titulo_ou_em_outro_bloco() {
        let mut e = editor("T", &["a", "b", "c"]);
        assert!(e.mover_bloco(1, 3)); // b c a; cursor no título fica
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "b".into(), "c".into(), "a".into()], pos(0, 0)));
        e.ir_para(pos(2, 1), false); // em "c"
        assert!(e.mover_para_cima(3)); // a sobe: c desce, cursor em c acompanha
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "b".into(), "a".into(), "c".into()], pos(3, 1)));
        assert!(e.mover_para_baixo(1)); // b desce sobre a; c não se mexe
        assert_eq!(e.cursor, pos(3, 1));
    }

    fn niveis(e: &Editor) -> Vec<u8> {
        (1..e.linhas()).map(|l| e.nivel(l)).collect()
    }

    #[test]
    fn recuo_regras_filhos_e_desfazer() {
        let mut e = editor_t(&[("a", Marcador), ("b", Marcador), ("c", Marcador), ("T", Titulo1), ("d", Paragrafo)]);
        assert!(!e.recuar(0) && !e.recuar(1) && !e.recuar(4) && !e.recuar(9)); // título, primeiro, Título 1
        assert!(!e.desrecuar(2));
        assert!(e.recuar(2));
        assert!(!e.recuar(2)); // já é o de cima + 1
        assert!(e.recuar(3)); // c sob b
        assert_eq!(niveis(&e), [0, 1, 1, 0, 0]);
        assert!(e.recuar(3) && !e.recuar(3)); // c sob b: até 2
        assert!(e.desfazer());
        // b leva c ao mover o recuo
        assert!(e.desrecuar(2));
        assert_eq!(niveis(&e), [0, 0, 1, 0, 0]);
        assert!(e.recuar(2)); // volta, com o filho
        assert_eq!(niveis(&e), [0, 1, 2, 0, 0]);
        assert_eq!(e.fim_do_bloco(2), 3);
        assert_eq!((e.fim_do_bloco(1), e.fim_do_bloco(0), e.fim_do_bloco(9)), (3, 0, 9));
        assert!(e.desfazer() && e.desfazer());
        assert_eq!(niveis(&e), [0, 1, 1, 0, 0]);
        assert!(e.refazer());
        // título nunca recua mesmo depois de definir_tipo
        e.definir_tipo(2, Titulo2);
        assert_eq!(niveis(&e)[1], 0);
        // JSON bagunçado é normalizado ao abrir
        let p: Pagina = serde_json::from_str(r#"{"blocos":[{"texto":"a","nivel":5},{"texto":"b","nivel":9}]}"#).unwrap();
        assert_eq!(niveis(&Editor::novo(p)), [0, 1]);
    }

    #[test]
    fn recuo_maximo_e_seis() {
        let mut e = editor_t(&[("", Marcador); 9]);
        for l in 2..=8 {
            for _ in 0..l {
                e.recuar(l);
            }
        }
        assert_eq!(niveis(&e), [0, 1, 2, 3, 4, 5, 6, 6, 0]);
        assert!(!e.recuar(8));
        assert!(!e.recuar(7));
    }

    #[test]
    fn apagar_duplicar_e_mover_levam_os_filhos() {
        let mk = || {
            let mut e = editor_t(&[("a", Paragrafo), ("b", Paragrafo), ("c", Paragrafo), ("d", Paragrafo), ("e", Paragrafo)]);
            e.recuar(3); // c sob b
            e.recuar(4);
            e.recuar(4); // d sob c (nivel 2)
            e
        };
        assert_eq!(niveis(&mk()), [0, 0, 1, 2, 0]);
        let mut e = mk();
        e.apagar_bloco(2);
        assert_eq!((linhas(&e), e.cursor), (vec!["T".into(), "a".into(), "e".into()], pos(2, 0)));
        assert!(e.desfazer());
        assert_eq!(e.linhas(), 6);
        let mut e = mk();
        e.duplicar_bloco(2);
        assert_eq!((linhas(&e), niveis(&e), e.cursor), (vec!["T", "a", "b", "c", "d", "b", "c", "d", "e"].into_iter().map(String::from).collect(), vec![0, 0, 1, 2, 0, 1, 2, 0], pos(5, 1)));
        // mover para baixo passa pelo bloco seguinte
        let mut e = mk();
        assert!(e.mover_para_baixo(2));
        assert_eq!((linhas(&e), niveis(&e)), (vec!["T", "a", "e", "b", "c", "d"].into_iter().map(String::from).collect(), vec![0, 0, 0, 1, 2]));
        assert!(!e.mover_para_baixo(3)); // b (com c, d) já é o último
        assert!(e.mover_para_cima(3));
        assert_eq!(linhas(&e)[2], "b");
        // mover o bloco com filhos para o fim: não cabe além de n - tamanho
        let mut e = mk();
        assert!(!e.mover_bloco(2, 4));
        assert!(e.mover_bloco(2, 3));
        assert_eq!(linhas(&e), ["T", "a", "e", "b", "c", "d"]);
        assert!(e.desfazer());
        assert_eq!(niveis(&e), [0, 0, 1, 2, 0]);
        // filho solto sob outro pai perde o excesso de recuo
        let mut e = mk();
        assert!(e.mover_bloco(4, 1)); // d (nivel 2) vai ao topo
        assert_eq!(niveis(&e), [0, 0, 0, 1, 0]);
    }

    #[test]
    fn numero_conta_irmaos_do_mesmo_nivel() {
        let mut e = editor_t(&[("a", Numerada), ("b", Numerada), ("c", Numerada), ("d", Numerada), ("e", Numerada)]);
        e.recuar(3);
        e.recuar(4);
        e.recuar(4); // c nivel 1, d nivel 2
        assert_eq!(niveis(&e), [0, 0, 1, 2, 0]);
        assert_eq!([1, 2, 3, 4, 5].map(|l| e.numero(l)), [1, 2, 1, 1, 3]);
        // um parágrafo no mesmo nivel quebra a sequência
        let e = editor_t(&[("a", Numerada), ("x", Paragrafo), ("b", Numerada)]);
        assert_eq!(e.numero(3), 1);
    }

    #[test]
    fn toggle_visivel_abrir_e_enter() {
        let mut e = editor_t(&[("pai", Alternar), ("fora", Paragrafo)]);
        e.ir_para(pos(1, 3), false);
        e.enter(); // cria filho e abre
        assert_eq!((tipos(&e), niveis(&e), e.aberto(1), e.cursor), (vec![Alternar, Paragrafo, Paragrafo], vec![0, 1, 0], true, pos(2, 0)));
        digitar(&mut e, "filho");
        assert!(e.visivel(2));
        e.alternar_aberto(1);
        assert!(!e.visivel(2) && e.visivel(1) && e.visivel(3) && e.visivel(0));
        e.alternar_aberto(2); // não é toggle: nada
        assert!(e.desfazer());
        assert!(e.visivel(2));
        // neto: fechado em qualquer ancestral esconde
        e.recuar(3);
        assert_eq!(niveis(&e), [0, 1, 1]);
        e.ir_para(pos(2, 5), false);
        e.enter(); // parágrafo: mesmo nivel
        assert_eq!(niveis(&e)[2], 1);
        e.enter(); // vazio com nivel 1: desrecua
        assert_eq!(niveis(&e), [0, 1, 0, 1]);
        assert_eq!(e.tipo(3), Paragrafo);
        // sair do tipo limpa os campos
        e.alternar_aberto(1);
        e.definir_tipo(1, Marcador);
        assert!(!e.aberto(1));
        // enter em toggle vazio sai para parágrafo
        let mut e = editor_t(&[("", Alternar)]);
        e.ir_para(pos(1, 0), false);
        e.enter();
        assert_eq!(tipos(&e), [Paragrafo]);
    }

    #[test]
    fn enter_chamada_citacao_codigo_e_listas_com_nivel() {
        for t in [Chamada, Citacao] {
            let mut e = editor_t(&[("a", Marcador), ("ção", t)]);
            e.recuar(2);
            e.ir_para(pos(2, 3), false);
            e.enter();
            assert_eq!((tipos(&e), niveis(&e)), (vec![Marcador, t, Paragrafo], vec![0, 1, 1]));
            e.enter(); // parágrafo vazio nivel 1: desrecua
            assert_eq!(niveis(&e), [0, 1, 0]);
        }
        // lista mantém nivel; item vazio desrecua e depois vira parágrafo
        let mut e = editor_t(&[("a", Marcador), ("b", Marcador)]);
        e.recuar(2);
        e.ir_para(pos(2, 1), false);
        e.enter();
        assert_eq!((tipos(&e), niveis(&e)), (vec![Marcador; 3], vec![0, 1, 1]));
        e.enter();
        assert_eq!((tipos(&e), niveis(&e)), (vec![Marcador; 3], vec![0, 1, 0]));
        e.enter();
        assert_eq!(tipos(&e), [Marcador, Marcador, Paragrafo]);
        // código: Enter cria outro código; em vazio vira parágrafo; sem atalho nem prefixo
        let mut e = editor_t(&[("fn é", Codigo)]);
        e.ir_para(pos(1, 4), false);
        e.enter();
        assert_eq!(tipos(&e), [Codigo, Codigo]);
        digitar(&mut e, "# ");
        assert_eq!((e.tipo(2), e.texto(2)), (Codigo, "# "));
        e.inserir("- a\n> b\n### c");
        assert_eq!((tipos(&e), e.texto(3), e.texto(4)), (vec![Codigo; 4], "> b", "### c"));
        assert_eq!(e.texto(2), "# - a");
        let mut e = editor_t(&[("x", Codigo), ("", Codigo)]);
        e.ir_para(pos(2, 0), false);
        e.enter();
        assert_eq!(tipos(&e), [Codigo, Paragrafo]);
        // Enter no começo de código com texto: código vazio acima
        let mut e = editor_t(&[("x", Codigo)]);
        e.ir_para(pos(1, 0), false);
        e.enter();
        assert_eq!((tipos(&e), e.cursor), (vec![Codigo, Codigo], pos(2, 0)));
    }

    #[test]
    fn pagina_sem_texto_dado_e_menu() {
        let mut e = editor_t(&[("a", Paragrafo)]);
        e.ir_para(pos(1, 1), false);
        digitar(&mut e, "/pá");
        e.aplicar_menu(1, 1, TipoBloco::Pagina);
        assert_eq!((tipos(&e), e.texto(1), e.cursor), (vec![TipoBloco::Pagina, Paragrafo], "", pos(2, 0)));
        e.definir_dado(1, "id1");
        assert_eq!(e.dado(1), "id1");
        // mesmo passo da criação
        assert!(e.desfazer());
        assert_eq!((tipos(&e), e.texto(1)), (vec![Paragrafo], "a/pá"));
        // página: backspace no bloco depois apaga; digitar nela cria parágrafo; sair limpa o dado
        let mut e = editor_t(&[("", TipoBloco::Pagina), ("b", Paragrafo)]);
        e.definir_dado(1, "p9");
        e.ir_para(pos(1, 0), false);
        e.inserir("é");
        assert_eq!((tipos(&e), e.texto(2)), (vec![TipoBloco::Pagina, Paragrafo, Paragrafo], "é"));
        e.ir_para(pos(2, 0), false);
        e.apagar_atras();
        assert_eq!(tipos(&e), [Paragrafo, Paragrafo]);
        let mut e = editor_t(&[("x", Paragrafo)]);
        e.definir_tipo(1, Chamada);
        assert_eq!(e.dado(1), "💡");
        e.definir_dado(1, "🔥");
        assert!(e.desfazer());
        assert_eq!(e.dado(1), "💡");
        e.definir_tipo(1, Citacao);
        assert_eq!(e.dado(1), "");
        e.definir_dado(1, "zz"); // só chamada e página
        assert_eq!(e.dado(1), "");
        e.definir_tipo(1, TipoBloco::Pagina);
        assert_eq!((e.texto(1), e.dado(1)), ("", ""));
    }

    #[test]
    fn json_dos_campos_novos_so_quando_fogem_do_padrao() {
        let p: Pagina = serde_json::from_str(r#"{"titulo":"T","blocos":[{"texto":"a","tipo":"Alternar","aberto":true,"nivel":0},{"texto":"b","tipo":"Futuro","nivel":1,"dado":"x"}]}"#).unwrap();
        assert_eq!((p.blocos[0].aberto, p.blocos[1].tipo, p.blocos[1].nivel, p.blocos[1].dado.as_str()), (true, Paragrafo, 1, "x"));
        let antigo: Pagina = serde_json::from_str(r#"{"titulo":"T","blocos":[{"texto":"a","tipo":"Tarefa"}]}"#).unwrap();
        let saida = serde_json::to_string(&antigo).unwrap();
        assert!(!saida.contains("nivel") && !saida.contains("aberto") && !saida.contains("dado"), "{saida}");
        let mut e = editor_t(&[("a", Paragrafo), ("b", Paragrafo)]);
        e.recuar(2);
        assert!(serde_json::to_string(&e.pagina).unwrap().contains("\"nivel\":1"));
    }

    #[test]
    fn apagar_na_beira_do_escondido_so_abre_o_alternar() {
        use TipoBloco::{Alternar, Divisoria, Paragrafo};
        let blocos = |t| {
            let b = |texto: &str, tipo, nivel| Bloco { texto: texto.into(), tipo, nivel, ..Default::default() };
            Editor::novo(Pagina { id: "p".into(), blocos: vec![b("pai", Alternar, 0), b("filho", Paragrafo, 1), b("", t, 0)], ..Default::default() })
        };
        // Backspace no começo do bloco depois do alternar fechado (inclusive numa divisória)
        for t in [Paragrafo, Divisoria] {
            let mut e = blocos(t);
            e.ir_para(Pos { linha: 3, car: 0 }, false);
            let antes = e.pagina.clone();
            e.apagar_atras();
            assert!(e.aberto(1) && e.linhas() == 4 && e.cursor == Pos { linha: 3, car: 0 });
            assert!(e.desfazer() && e.pagina == antes);
        }
        // Delete no fim do título do alternar fechado
        let mut e = blocos(Paragrafo);
        e.ir_para(Pos { linha: 1, car: 3 }, false);
        e.apagar_frente();
        assert!(e.aberto(1) && (e.texto(1), e.texto(2)) == ("pai", "filho"));
    }
}
