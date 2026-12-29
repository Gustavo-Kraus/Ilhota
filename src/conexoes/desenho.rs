//! Desenho (puro) da janela "Conexões": lista agrupada e formulário. Devolve as
//! áreas clicáveis; a janela Win32 (`janela.rs`) só liga mouse e teclado a isto.
//! A senha nunca é desenhada: só bolinhas.

use super::cofre::Cofre;
use super::modelo::{novo_id, ordenar, porta_do_tipo, salvar_em, separar_host_porta, validar, Auth, Conexao};
/// Segundos desde a época Unix (usado pela janela de conexões e pela ilha).
pub use super::modelo::agora;
use crate::render::{with_alpha, Align, Color, Rect, Renderer};
use std::path::Path;

// medidas em px lógicos
const TOPO_H: f32 = 56.0;
const STATUS_H: f32 = 28.0;
pub const GRUPO_H: f32 = 30.0;
pub const LINHA_H: f32 = 40.0;
const MARGEM_LISTA: f32 = 8.0;

const G_BUSCA: char = '\u{E721}';
const G_ADD: char = '\u{E710}';
const G_TERMINAL: char = '\u{E756}';

/// Limite do blob do cofre do Windows (CredWrite): 2560 bytes de UTF-16.
const SENHA_MAX_UNIDADES: usize = 1280;

/// Rótulos dos campos do formulário, na ordem de `Form::texto`.
pub const CAMPOS: [&str; 10] = ["Tipo", "Nome", "Grupo", "Endereço", "Porta", "Usuário", "Autenticação", "Senha", "Frase da chave", "Observação"];
/// Tipos de conexão: (chave, nome no formulário).
#[cfg(target_os = "linux")]
pub const TIPOS: &[(&str, &str)] = &[("ssh", "SSH"), ("rdp", "RDP"), ("pc", "PC")];
#[cfg(windows)]
pub const TIPOS: &[(&str, &str)] = &[("ssh", "SSH"), ("rdp", "RDP")];
/// Índice do tipo (SSH/RDP/PC). Não tem texto, como a autenticação.
pub const CAMPO_TIPO: usize = 0;
pub const CAMPO_NOME: usize = 1;
pub const CAMPO_GRUPO: usize = 2;
pub const CAMPO_HOST: usize = 3;
pub const CAMPO_PORTA: usize = 4;
pub const CAMPO_USUARIO: usize = 5;
/// Índice do campo de autenticação (Senha/Chave/Nenhuma). Não aparece no RDP.
pub const CAMPO_AUTH: usize = 6;
/// Índice do campo "Senha" ou "Arquivo da chave".
pub const CAMPO_SEGREDO: usize = 7;
/// Índice da frase da chave (só com autenticação por chave).
pub const CAMPO_FRASE: usize = 8;
/// Índice da observação.
pub const CAMPO_OBS: usize = 9;

/// Cores da janela (as mesmas do explorador).
pub struct Pal {
    pub bar: Color,
    pub raised: Color,
    pub bg: Color,
    pub side: Color,
    pub fg: Color,
    pub dim: Color,
    pub line: Color,
    pub hover: Color,
    pub sel: Color,
    pub accent: Color,
    pub field: Color,
    pub erro: Color,
}

impl Pal {
    pub fn new(accent: Color) -> Pal {
        Pal {
            bar: [0.118, 0.122, 0.138, 1.0],
            raised: [0.2, 0.205, 0.228, 1.0],
            bg: [0.137, 0.141, 0.16, 1.0],
            side: [0.078, 0.081, 0.093, 1.0],
            fg: [0.94, 0.94, 0.96, 1.0],
            dim: [0.6, 0.61, 0.66, 1.0],
            line: [1.0, 1.0, 1.0, 0.065],
            hover: [1.0, 1.0, 1.0, 0.055],
            sel: [accent[0], accent[1], accent[2], 0.22],
            accent,
            field: [1.0, 1.0, 1.0, 0.055],
            erro: [0.96, 0.45, 0.45, 1.0],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Form {
    pub c: Conexao,
    pub campo: usize,
    /// Um texto por campo (`CAMPOS`). O da autenticação fica vazio; o do segredo
    /// guarda o arquivo da chave (a senha digitada vai em `senha_nova`).
    pub texto: Vec<String>,
    pub caret: usize,
    /// Já existe senha no cofre para esta conexão (autenticação por senha).
    pub tem_senha: bool,
    /// Senha digitada agora. `None` ou vazia: mantém a que já está no cofre.
    pub senha_nova: Option<String>,
    /// Já existe frase da chave no cofre (autenticação por chave).
    pub tem_frase: bool,
    /// Frase digitada agora. `None` ou vazia: mantém a do cofre.
    pub frase_nova: Option<String>,
    pub novo: bool,
}

impl Form {
    fn montar(c: Conexao, tem_segredo: bool, novo: bool) -> Form {
        let (tem_senha, tem_frase) = (tem_segredo && c.auth == Auth::Senha, tem_segredo && c.auth == Auth::Chave);
        let texto = vec![
            String::new(),
            c.nome.clone(),
            c.grupo.clone(),
            c.host.clone(),
            c.porta.to_string(),
            c.usuario.clone(),
            String::new(),
            c.chave.clone(),
            String::new(),
            c.obs.clone(),
        ];
        let campo = CAMPO_NOME;
        let caret = texto[campo].chars().count();
        Form { c, campo, texto, caret, tem_senha, senha_nova: None, tem_frase, frase_nova: None, novo }
    }

    /// Troca o tipo. No RDP a autenticação é sempre senha; a porta padrão acompanha
    /// o tipo, mas só se ainda estiver a padrão (não mexe numa porta digitada).
    pub fn definir_tipo(&mut self, tipo: &str) {
        if self.c.tipo == tipo {
            return;
        }
        if self.texto[CAMPO_PORTA] == porta_do_tipo(&self.c.tipo).to_string() {
            self.texto[CAMPO_PORTA] = porta_do_tipo(tipo).to_string();
        }
        if self.c.pc() || tipo == "rdp" {
            self.c.auth = Auth::Senha;
        }
        self.c.tipo = tipo.into();
        if self.c.pc() {
            self.c.auth = Auth::Nenhuma; // o código só aparece na primeira vez
        }
    }

    pub fn novo() -> Form {
        let c = Conexao {
            id: novo_id(),
            tipo: "ssh".into(),
            nome: String::new(),
            grupo: String::new(),
            host: String::new(),
            porta: 22,
            usuario: String::new(),
            auth: Auth::Senha,
            chave: String::new(),
            obs: String::new(),
            ultimo_uso: 0,
        };
        Form::montar(c, false, true)
    }

    pub fn editar(c: &Conexao, cofre: &dyn Cofre) -> Form {
        Form::montar(c.clone(), cofre.ler(&c.id).is_some(), false)
    }

    /// Cópia como conexão nova (id novo); a senha, se houver, vai junto ao salvar.
    pub fn duplicar(c: &Conexao, cofre: &dyn Cofre) -> Form {
        let mut n = c.clone();
        n.id = novo_id();
        n.ultimo_uso = 0;
        n.nome = if n.nome.is_empty() { String::new() } else { format!("{} (cópia)", n.nome) };
        let mut f = Form::montar(n, false, true);
        let segredo = cofre.ler(&c.id).filter(|s| !s.is_empty());
        match c.auth {
            Auth::Senha => f.senha_nova = segredo,
            Auth::Chave => f.frase_nova = segredo,
            Auth::Nenhuma => {}
        }
        f
    }

    /// O texto que o teclado edita agora (`None`: campo sem texto).
    pub fn texto_ativo(&mut self) -> Option<&mut String> {
        match self.campo {
            CAMPO_TIPO | CAMPO_AUTH => None,
            CAMPO_SEGREDO => match self.c.auth {
                Auth::Senha => Some(self.senha_nova.get_or_insert_with(String::new)),
                Auth::Chave => Some(&mut self.texto[CAMPO_SEGREDO]),
                Auth::Nenhuma => None,
            },
            CAMPO_FRASE => match self.c.auth {
                Auth::Chave => Some(self.frase_nova.get_or_insert_with(String::new)),
                _ => None,
            },
            i => self.texto.get_mut(i),
        }
    }

    /// Foca um campo e põe o cursor no fim do texto.
    pub fn ir_para(&mut self, campo: usize) {
        self.campo = campo.min(CAMPOS.len() - 1);
        self.caret = self.texto_ativo().map(|t| t.chars().count()).unwrap_or(0);
    }

    /// Campos que o Tab visita.
    fn ordem(&self) -> Vec<usize> {
        (0..CAMPOS.len()).filter(|&i| self.visivel(i)).collect()
    }

    /// Campos que aparecem no formulário com a autenticação atual.
    pub fn visivel(&self, i: usize) -> bool {
        match i {
            CAMPO_AUTH => !self.c.rdp() && !self.c.pc(),
            CAMPO_USUARIO => !self.c.pc(),
            CAMPO_SEGREDO => self.c.auth != Auth::Nenhuma,
            CAMPO_FRASE => self.c.auth == Auth::Chave,
            _ => true,
        }
    }

    pub fn proximo(&mut self, delta: i32) {
        let o = self.ordem();
        let pos = o.iter().position(|&i| i == self.campo).unwrap_or(0) as i32;
        let n = o.len() as i32;
        self.ir_para(o[(pos + delta).rem_euclid(n) as usize]);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Acao {
    Linha(usize),
    Nova,
    Buscar,
    Campo(usize),
    Tipo(&'static str),
    Auth(Auth),
    EscolherChave,
    Salvar,
    Cancelar,
}

pub struct Vista {
    pub lista: Vec<Conexao>,
    pub busca: String,
    pub sel: Option<usize>,
    pub form: Option<Form>,
    pub erro: Option<String>,
    pub rolagem: f32,
}

/// Índices (em `lista`) das conexões que casam com a busca: todas as palavras,
/// sem acento nem maiúsculas, em nome, grupo, host ou usuário.
pub fn filtrar(lista: &[Conexao], busca: &str) -> Vec<usize> {
    let b = crate::launcher::fold(busca);
    let termos: Vec<&str> = b.split_whitespace().collect();
    lista
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            let palheiro = crate::launcher::fold(&format!("{} {} {} {}", c.nome, c.grupo, c.host, c.usuario));
            termos.iter().all(|t| palheiro.contains(t))
        })
        .map(|(i, _)| i)
        .collect()
}

/// Valida e grava o formulário: lista (já ordenada), `conexoes.toml` e cofre.
/// Em erro nada é gravado (a lista também fica como estava).
pub fn salvar_form(f: &Form, lista: &mut Vec<Conexao>, cofre: &dyn Cofre, path: &Path) -> Result<(), String> {
    let t = |i: usize| f.texto.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
    let (host, porta_end) = separar_host_porta(&t(CAMPO_HOST));
    let padrao = porta_do_tipo(&f.c.tipo);
    let porta = match porta_end {
        Some(p) => p,
        None if t(CAMPO_PORTA).is_empty() => padrao,
        None => t(CAMPO_PORTA).parse::<u16>().map_err(|_| "Porta inválida: use um valor de 1 a 65535.".to_string())?,
    };
    let mut c = f.c.clone();
    c.nome = t(CAMPO_NOME);
    c.grupo = t(CAMPO_GRUPO);
    c.host = host;
    c.porta = porta;
    c.usuario = if c.pc() { String::new() } else { t(CAMPO_USUARIO) };
    if c.rdp() {
        c.auth = Auth::Senha;
    }
    c.chave = if c.pc() {
        // a chave vem do pareamento, que pode ter acabado com o formulário aberto
        lista.iter().find(|x| x.id == c.id).map_or(c.chave, |x| x.chave.clone())
    } else if c.auth == Auth::Chave { t(CAMPO_SEGREDO) } else { String::new() };
    c.obs = t(CAMPO_OBS);
    validar(&c)?;

    // o segredo depende da autenticação (senha ou frase da chave); vazio = manter o do cofre
    let (novo_segredo, tinha, nome_segredo) = match c.auth {
        Auth::Senha => (f.senha_nova.as_deref().filter(|s| !s.is_empty()), f.tem_senha, "Senha"),
        Auth::Chave => (f.frase_nova.as_deref().filter(|s| !s.is_empty()), f.tem_frase, "Frase"),
        Auth::Nenhuma => (None, false, ""),
    };
    if let Some(s) = novo_segredo {
        if s.encode_utf16().count() > SENHA_MAX_UNIDADES {
            return Err(format!("{nome_segredo} longa demais: o cofre aceita até {SENHA_MAX_UNIDADES} caracteres."));
        }
    }

    // RDP com senha salva precisa de usuário (o conectar recusa sem ele): avisa antes de gravar
    if c.rdp() && c.usuario.is_empty() && (novo_segredo.is_some() || tinha) {
        return Err("Informe o usuário para usar a senha salva.".into());
    }

    let mut nova = lista.clone();
    match nova.iter_mut().find(|x| x.id == c.id) {
        Some(x) => *x = c.clone(),
        None => nova.push(c.clone()),
    }
    ordenar(&mut nova);
    // credencial anterior, para desfazer se o arquivo não gravar
    let anterior = cofre.ler(&c.id);
    if let Some(s) = novo_segredo {
        cofre.gravar(&c.id, s)?;
    }
    if let Err(e) = salvar_em(path, &nova) {
        if novo_segredo.is_some() {
            match anterior {
                Some(a) => {
                    let _ = cofre.gravar(&c.id, &a);
                }
                None => cofre.apagar(&c.id),
            }
        }
        return Err(e);
    }
    // sem segredo que combine com a autenticação: tira o antigo (só depois de gravar o arquivo)
    if novo_segredo.is_none() && !tinha {
        cofre.apagar(&c.id);
    }
    *lista = nova;
    Ok(())
}

/// "há 3 h", "há 2 d"... `0` é "nunca".
pub fn ha(ultimo_uso: i64, agora: i64) -> String {
    if ultimo_uso <= 0 {
        return "nunca".into();
    }
    let d = (agora - ultimo_uso).max(0);
    match d {
        0..=59 => "agora".into(),
        60..=3599 => format!("há {} min", d / 60),
        3600..=86_399 => format!("há {} h", d / 3600),
        86_400..=5_183_999 => format!("há {} d", d / 86_400),
        _ => format!("há {} meses", d / 2_592_000),
    }
}

/// `usuario@host[:porta]` (sem a porta padrão do tipo, e sem `usuario@` se não houver).
pub fn detalhe(c: &Conexao) -> String {
    let usuario = if c.usuario.is_empty() { String::new() } else { format!("{}@", c.usuario) };
    let padrao = porta_do_tipo(&c.tipo);
    if c.porta == padrao {
        format!("{usuario}{}", c.host)
    } else {
        format!("{usuario}{}:{}", c.host, c.porta)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Grupo(String, usize),
    Con(usize),
}

/// A lista como aparece: cabeçalho a cada troca de grupo ("Sem grupo" por último).
pub fn itens(v: &Vista) -> Vec<Item> {
    let idx = filtrar(&v.lista, &v.busca);
    let mut out = Vec::new();
    let mut atual: Option<&str> = None;
    for &i in &idx {
        let g = v.lista[i].grupo.as_str();
        if atual != Some(g) {
            let n = idx.iter().filter(|&&j| v.lista[j].grupo == g).count();
            out.push(Item::Grupo(if g.is_empty() { "Sem grupo".into() } else { g.to_string() }, n));
            atual = Some(g);
        }
        out.push(Item::Con(i));
    }
    out
}

fn altura_itens(it: &[Item], s: f32) -> f32 {
    it.iter().map(|i| if matches!(i, Item::Grupo(..)) { GRUPO_H } else { LINHA_H }).sum::<f32>() * s + MARGEM_LISTA * 2.0 * s
}

/// Quanto dá para rolar (px) numa janela de `h` px de altura.
pub fn max_rolagem(v: &Vista, s: f32, h: f32) -> f32 {
    let area = h - (TOPO_H + STATUS_H) * s;
    (altura_itens(&itens(v), s) - area).max(0.0)
}

/// Quanto rolar para a linha `i` (da lista) ficar toda à vista.
pub fn rolar_para(v: &Vista, i: usize, s: f32, h: f32) -> f32 {
    let area = h - (TOPO_H + STATUS_H) * s;
    let mut y = MARGEM_LISTA * s;
    for it in itens(v) {
        match it {
            Item::Grupo(..) => y += GRUPO_H * s,
            Item::Con(j) => {
                if j == i {
                    let (topo, base) = (y, y + LINHA_H * s);
                    return if topo < v.rolagem {
                        topo - 4.0 * s
                    } else if base > v.rolagem + area {
                        base - area + 4.0 * s
                    } else {
                        v.rolagem
                    }
                    .clamp(0.0, max_rolagem(v, s, h));
                }
                y += LINHA_H * s;
            }
        }
    }
    v.rolagem
}

fn draw_edit(r: &mut Renderer, text: &str, caret: usize, rect: Rect, size: f32, fg: Color, accent: Color) {
    let s = r.scale;
    let antes: String = text.chars().take(caret).collect();
    let tw = r.text_width(&antes, size, false);
    let shift = (tw - rect.w + 4.0 * s).max(0.0);
    r.push_clip(rect);
    r.text_raw(text, rect.x - shift, rect.y, rect.h, size, fg, false);
    r.round_rect(Rect::new(rect.x - shift + tw, rect.y + rect.h * 0.22, 1.5 * s, rect.h * 0.56), 0.0, accent);
    r.pop_clip();
}

/// Desenha tudo e devolve as áreas clicáveis (a última da lista é a de cima).
pub fn desenhar(r: &mut Renderer, pal: &Pal, v: &Vista, hover: Option<Acao>) -> Vec<(Rect, Acao)> {
    let s = r.scale;
    let (w, h) = (r.width as f32, r.height as f32);
    let mut hits: Vec<(Rect, Acao)> = Vec::new();
    let com_form = v.form.is_some();
    let ativo = |a: Acao| hover == Some(a) && !com_form;
    r.begin();
    r.round_rect(Rect::new(0.0, 0.0, w, h), 0.0, pal.bg);

    // ----- topo: título, busca e "Nova" -----
    r.round_rect(Rect::new(0.0, 0.0, w, TOPO_H * s), 0.0, pal.bar);
    r.text("Conexões", Rect::new(20.0 * s, 0.0, 140.0 * s, TOPO_H * s), 16.0 * s, pal.fg, Align::Left, true);
    let nova = Rect::new(w - 20.0 * s - 104.0 * s, 12.0 * s, 104.0 * s, 32.0 * s);
    r.round_rect(nova, 8.0 * s, if ativo(Acao::Nova) { with_alpha(pal.accent, 0.9) } else { pal.accent });
    r.icon(G_ADD, Rect::new(nova.x + 10.0 * s, nova.y, 22.0 * s, nova.h), 11.0 * s, pal.side);
    r.text("Nova", Rect::new(nova.x + 34.0 * s, nova.y, nova.w - 40.0 * s, nova.h), 12.5 * s, pal.side, Align::Left, true);
    let busca = Rect::new((nova.x - 12.0 * s - 280.0 * s).max(170.0 * s), 12.0 * s, 280.0 * s, 32.0 * s);
    let busca = Rect::new(busca.x, busca.y, (nova.x - 12.0 * s - busca.x).min(280.0 * s), busca.h);
    r.round_rect(busca, 16.0 * s, pal.field);
    r.icon(G_BUSCA, Rect::new(busca.x + 8.0 * s, busca.y, 24.0 * s, busca.h), 11.0 * s, pal.dim);
    let bt = Rect::new(busca.x + 36.0 * s, busca.y, busca.w - 46.0 * s, busca.h);
    if !com_form {
        r.round_rect(Rect::new(busca.x + 14.0 * s, busca.y + busca.h - 2.0 * s, busca.w - 28.0 * s, 2.0 * s), 1.0 * s, with_alpha(pal.accent, 0.8));
    }
    if v.busca.is_empty() {
        r.text("Buscar conexões", bt, 12.0 * s, pal.dim, Align::Left, false);
    } else if com_form {
        r.text(&v.busca, bt, 12.5 * s, pal.fg, Align::Left, false);
    } else {
        draw_edit(r, &v.busca, v.busca.chars().count(), bt, 12.5 * s, pal.fg, pal.accent);
    }
    if !com_form {
        hits.push((busca, Acao::Buscar));
        hits.push((nova, Acao::Nova));
    }

    // ----- lista agrupada -----
    let area = Rect::new(0.0, TOPO_H * s, w, h - (TOPO_H + STATUS_H) * s);
    r.push_clip(area);
    let its = itens(v);
    if its.is_empty() {
        let (t1, t2) = if v.lista.is_empty() {
            ("Nenhuma conexão ainda".to_string(), "Clique em Nova (Ctrl+N) para adicionar um servidor SSH ou RDP.".to_string())
        } else {
            (format!("Nada encontrado para \"{}\"", v.busca), "Apague a busca para ver todas as conexões.".to_string())
        };
        r.text(&t1, Rect::new(area.x, area.y + area.h * 0.34, area.w, 28.0 * s), 15.0 * s, pal.fg, Align::Center, true);
        r.text(&t2, Rect::new(area.x, area.y + area.h * 0.34 + 28.0 * s, area.w, 24.0 * s), 12.0 * s, pal.dim, Align::Center, false);
    }
    let t_agora = agora();
    let mut y = area.y + MARGEM_LISTA * s - v.rolagem;
    for it in &its {
        let ih = if matches!(it, Item::Grupo(..)) { GRUPO_H } else { LINHA_H } * s;
        if y + ih >= area.y && y <= area.y + area.h {
            match it {
                Item::Grupo(nome, n) => {
                    r.text(&nome.to_uppercase(), Rect::new(24.0 * s, y + 6.0 * s, w - 120.0 * s, ih - 6.0 * s), 10.5 * s, pal.dim, Align::Left, true);
                    r.text(&n.to_string(), Rect::new(w - 80.0 * s, y + 6.0 * s, 56.0 * s, ih - 6.0 * s), 10.5 * s, pal.dim, Align::Right, false);
                }
                Item::Con(i) => {
                    let c = &v.lista[*i];
                    let linha = Rect::new(12.0 * s, y, w - 24.0 * s, ih);
                    let a = Acao::Linha(*i);
                    if v.sel == Some(*i) {
                        r.round_rect(linha, 8.0 * s, pal.sel);
                    } else if ativo(a) {
                        r.round_rect(linha, 8.0 * s, pal.hover);
                    }
                    if c.rdp() || c.pc() {
                        // selo: a área de trabalho remota não é terminal
                        let selo = Rect::new(linha.x + 8.0 * s, y + ih / 2.0 - 9.0 * s, 32.0 * s, 18.0 * s);
                        r.round_rect(selo, 5.0 * s, pal.accent);
                        r.text(c.sigla(), selo, 9.5 * s, pal.side, Align::Center, true);
                    } else {
                        r.icon(G_TERMINAL, Rect::new(linha.x + 8.0 * s, y, 28.0 * s, ih), 13.0 * s, pal.accent);
                    }
                    let x0 = linha.x + 46.0 * s;
                    let util = linha.w - 46.0 * s - 12.0 * s;
                    let nome = if c.nome.is_empty() { detalhe(c) } else { c.nome.clone() };
                    r.text(&nome, Rect::new(x0, y, util * 0.36, ih), 13.0 * s, pal.fg, Align::Left, true);
                    let dx = x0 + util * 0.36 + 10.0 * s;
                    r.text(&detalhe(c), Rect::new(dx, y, util * 0.64 - 90.0 * s, ih), 12.0 * s, pal.dim, Align::Left, false);
                    r.text(&ha(c.ultimo_uso, t_agora), Rect::new(linha.x + linha.w - 96.0 * s, y, 84.0 * s, ih), 11.5 * s, pal.dim, Align::Right, false);
                    if !com_form {
                        hits.push((linha, a));
                    }
                }
            }
        }
        y += ih;
    }
    r.pop_clip();

    // ----- barra de status -----
    let st = Rect::new(0.0, h - STATUS_H * s, w, STATUS_H * s);
    r.round_rect(st, 0.0, pal.bar);
    let n = v.lista.len();
    let resumo = if n == 1 { "1 conexão".to_string() } else { format!("{n} conexões") };
    r.text(&resumo, Rect::new(20.0 * s, st.y, 140.0 * s, st.h), 11.0 * s, pal.dim, Align::Left, false);
    match (&v.erro, com_form) {
        (Some(e), false) => r.text(e, Rect::new(160.0 * s, st.y, w - 180.0 * s, st.h), 11.0 * s, pal.erro, Align::Right, false),
        _ => r.text("Duplo clique: conectar  ·  Clique direito: mais opções  ·  Ctrl+N: nova", Rect::new(160.0 * s, st.y, w - 180.0 * s, st.h), 11.0 * s, pal.dim, Align::Right, false),
    }

    if let Some(f) = &v.form {
        desenhar_form(r, pal, f, v.erro.as_deref(), hover, &mut hits);
    }
    hits
}

/// O que o campo `i` mostra: (texto, é um aviso/modelo em vez de conteúdo).
fn exibir(f: &Form, i: usize) -> (String, bool) {
    if i == CAMPO_SEGREDO && f.c.auth == Auth::Senha {
        return match f.senha_nova.as_deref() {
            Some(s) if !s.is_empty() => ("•".repeat(s.chars().count()), false),
            _ if f.tem_senha => ("••••••".into(), true),
            _ => (String::new(), true),
        };
    }
    if i == CAMPO_FRASE {
        return match f.frase_nova.as_deref() {
            Some(s) if !s.is_empty() => ("•".repeat(s.chars().count()), false),
            _ if f.tem_frase => ("••••••".into(), true),
            _ => (String::new(), true),
        };
    }
    (f.texto[i].clone(), false)
}

fn modelo(f: &Form, i: usize) -> &'static str {
    let rdp = f.c.rdp();
    match i {
        CAMPO_NOME if rdp || f.c.pc() => "Opcional (se vazio, usa o endereço)",
        CAMPO_NOME => "Opcional (se vazio, usa usuário@host)",
        CAMPO_GRUPO => "Opcional, ex.: Cliente",
        CAMPO_HOST => "host ou host:porta",
        CAMPO_PORTA if rdp => "3389",
        CAMPO_PORTA if f.c.pc() => "47810",
        CAMPO_PORTA => "22",
        CAMPO_USUARIO if rdp => "opcional: pergunta se vazio",
        CAMPO_USUARIO => "usuário no servidor",
        CAMPO_SEGREDO if f.c.auth == Auth::Chave => "caminho do arquivo da chave privada",
        CAMPO_SEGREDO if rdp => "opcional (fica no cofre do sistema)",
        CAMPO_SEGREDO => "senha (fica no cofre do sistema)",
        CAMPO_FRASE => "Opcional: só se a chave tiver frase (fica no cofre)",
        CAMPO_OBS => "Opcional",
        _ => "",
    }
}

fn desenhar_form(r: &mut Renderer, pal: &Pal, f: &Form, erro: Option<&str>, hover: Option<Acao>, hits: &mut Vec<(Rect, Acao)>) {
    let s = r.scale;
    let (w, h) = (r.width as f32, r.height as f32);
    r.round_rect(Rect::new(0.0, 0.0, w, h), 0.0, [0.0, 0.0, 0.0, 0.55]);
    let pw = (540.0 * s).min(w - 32.0 * s);
    let titulo_h = 52.0 * s;
    let rodape_h = 62.0 * s;
    let erro_h = 38.0 * s;
    let visiveis: Vec<usize> = (0..CAMPOS.len()).filter(|&i| f.visivel(i)).collect();
    let nv = visiveis.len() as f32;
    let linha_h = ((h - 24.0 * s - titulo_h - rodape_h - erro_h) / nv).clamp(30.0 * s, 44.0 * s);
    let ph = titulo_h + linha_h * nv + erro_h + rodape_h;
    let painel = Rect::new((w - pw) / 2.0, ((h - ph) / 2.0).max(12.0 * s), pw, ph);
    r.round_rect(painel.inflate(1.0 * s), 13.0 * s, pal.line);
    r.round_rect(painel, 12.0 * s, pal.bar);
    r.text(if f.novo { "Nova conexão" } else { "Editar conexão" }, Rect::new(painel.x + 22.0 * s, painel.y, painel.w - 44.0 * s, titulo_h), 15.0 * s, pal.fg, Align::Left, true);
    r.round_rect(Rect::new(painel.x, painel.y + titulo_h - 1.0 * s, painel.w, 1.0 * s), 0.0, pal.line);

    let rot_w = 126.0 * s;
    let cx = painel.x + 22.0 * s + rot_w;
    let cw = painel.w - 44.0 * s - rot_w;
    for (pos, &i) in visiveis.iter().enumerate() {
        let y = painel.y + titulo_h + pos as f32 * linha_h;
        let rot = if i == CAMPO_SEGREDO && f.c.auth == Auth::Chave && !f.c.rdp() { "Arquivo da chave" } else { CAMPOS[i] };
        r.text(rot, Rect::new(painel.x + 22.0 * s, y, rot_w, linha_h), 12.0 * s, pal.dim, Align::Left, false);
        let caixa = Rect::new(cx, y + 4.0 * s, cw, linha_h - 8.0 * s);
        let foco = f.campo == i;
        if i == CAMPO_TIPO {
            let n = TIPOS.len() as f32;
            let seg = (caixa.w - 4.0 * s * (n - 1.0)) / n;
            for (k, (t, nome)) in TIPOS.iter().enumerate() {
                let b = Rect::new(caixa.x + k as f32 * (seg + 4.0 * s), caixa.y, seg, caixa.h);
                let marcado = f.c.tipo == *t;
                let cor = if marcado { pal.sel } else if hover == Some(Acao::Tipo(*t)) { pal.hover } else { pal.field };
                r.round_rect(b, 7.0 * s, cor);
                if marcado {
                    r.round_rect(Rect::new(b.x + 10.0 * s, b.y + b.h - 2.0 * s, b.w - 20.0 * s, 2.0 * s), 1.0 * s, pal.accent);
                }
                r.text(nome, b, 12.0 * s, if marcado { pal.fg } else { pal.dim }, Align::Center, marcado);
                hits.push((b, Acao::Tipo(*t)));
            }
            if foco {
                r.round_rect(Rect::new(caixa.x, caixa.y + caixa.h + 1.0 * s, caixa.w, 1.0 * s), 0.0, with_alpha(pal.accent, 0.6));
            }
            continue;
        }
        if i == CAMPO_AUTH {
            let seg = (caixa.w - 8.0 * s) / 3.0;
            for (k, (a, nome)) in [(Auth::Senha, "Senha"), (Auth::Chave, "Chave"), (Auth::Nenhuma, "Nenhuma")].iter().enumerate() {
                let b = Rect::new(caixa.x + k as f32 * (seg + 4.0 * s), caixa.y, seg, caixa.h);
                let marcado = f.c.auth == *a;
                let cor = if marcado { pal.sel } else if hover == Some(Acao::Auth(*a)) { pal.hover } else { pal.field };
                r.round_rect(b, 7.0 * s, cor);
                if marcado {
                    r.round_rect(Rect::new(b.x + 10.0 * s, b.y + b.h - 2.0 * s, b.w - 20.0 * s, 2.0 * s), 1.0 * s, pal.accent);
                }
                r.text(nome, b, 12.0 * s, if marcado { pal.fg } else { pal.dim }, Align::Center, marcado);
                hits.push((b, Acao::Auth(*a)));
            }
            if foco {
                r.round_rect(Rect::new(caixa.x, caixa.y + caixa.h + 1.0 * s, caixa.w, 1.0 * s), 0.0, with_alpha(pal.accent, 0.6));
            }
            continue;
        }
        if i == CAMPO_SEGREDO && f.c.auth == Auth::Nenhuma {
            r.text("Sem senha salva: o Ilhota pergunta ao conectar", caixa, 11.5 * s, pal.dim, Align::Left, false);
            continue;
        }
        let mut caixa_texto = caixa;
        if i == CAMPO_SEGREDO && f.c.auth == Auth::Chave {
            let bw = 92.0 * s;
            let b = Rect::new(caixa.x + caixa.w - bw, caixa.y, bw, caixa.h);
            r.round_rect(b, 7.0 * s, if hover == Some(Acao::EscolherChave) { pal.raised } else { pal.field });
            r.text("Escolher…", b, 12.0 * s, pal.fg, Align::Center, false);
            hits.push((b, Acao::EscolherChave));
            caixa_texto.w -= bw + 6.0 * s;
        }
        r.round_rect(caixa_texto, 7.0 * s, pal.field);
        if foco {
            r.round_rect(Rect::new(caixa_texto.x + 8.0 * s, caixa_texto.y + caixa_texto.h - 2.0 * s, caixa_texto.w - 16.0 * s, 2.0 * s), 1.0 * s, pal.accent);
        }
        let area_t = Rect::new(caixa_texto.x + 10.0 * s, caixa_texto.y, caixa_texto.w - 20.0 * s, caixa_texto.h);
        let (txt, aviso) = exibir(f, i);
        if txt.is_empty() || aviso {
            let (t, cor) = if txt.is_empty() { (modelo(f, i).to_string(), pal.dim) } else { (txt.clone(), pal.fg) };
            r.text(&t, area_t, 12.5 * s, cor, Align::Left, false);
            if aviso && !txt.is_empty() {
                r.text("salva · vazio mantém", Rect::new(area_t.x, area_t.y, area_t.w, area_t.h), 10.5 * s, pal.dim, Align::Right, false);
            }
            if foco {
                draw_edit(r, "", 0, area_t, 12.5 * s, pal.fg, pal.accent);
            }
        } else if foco {
            draw_edit(r, &txt, f.caret, area_t, 12.5 * s, pal.fg, pal.accent);
        } else {
            r.text(&txt, area_t, 12.5 * s, pal.fg, Align::Left, false);
        }
        hits.push((caixa_texto, Acao::Campo(i)));
    }

    let ey = painel.y + titulo_h + linha_h * nv;
    if let Some(e) = erro {
        r.text_wrap_left(e, Rect::new(painel.x + 22.0 * s, ey + 4.0 * s, painel.w - 44.0 * s, erro_h - 6.0 * s), 11.5 * s, pal.erro, false);
    }
    let by = ey + erro_h + 8.0 * s;
    let salvar = Rect::new(painel.x + painel.w - 22.0 * s - 112.0 * s, by, 112.0 * s, 34.0 * s);
    let cancelar = Rect::new(salvar.x - 10.0 * s - 100.0 * s, by, 100.0 * s, 34.0 * s);
    r.round_rect(cancelar, 8.0 * s, if hover == Some(Acao::Cancelar) { pal.raised } else { pal.field });
    r.text("Cancelar", cancelar, 12.5 * s, pal.fg, Align::Center, false);
    r.round_rect(salvar, 8.0 * s, if hover == Some(Acao::Salvar) { with_alpha(pal.accent, 0.9) } else { pal.accent });
    r.text("Salvar", salvar, 12.5 * s, pal.side, Align::Center, true);
    hits.push((cancelar, Acao::Cancelar));
    hits.push((salvar, Acao::Salvar));
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::conexoes::cofre::MemCofre;
    use crate::conexoes::modelo::{carregar_de, novo_id};
    use std::path::PathBuf;

    fn con(nome: &str, grupo: &str, host: &str, usuario: &str) -> Conexao {
        Conexao {
            id: novo_id(),
            tipo: "ssh".into(),
            nome: nome.into(),
            grupo: grupo.into(),
            host: host.into(),
            porta: 22,
            usuario: usuario.into(),
            auth: Auth::Senha,
            chave: String::new(),
            obs: String::new(),
            ultimo_uso: 0,
        }
    }

    fn tmp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("ilhota-conexoes-form-{}", novo_id()));
        std::fs::create_dir_all(&d).unwrap();
        d.join("conexoes.toml")
    }

    fn lista_demo() -> Vec<Conexao> {
        vec![
            con("Matriz", "Cliente Fafa", "200.14.141.7", "fafa"),
            con("Filial São Paulo", "Cliente Fafa", "10.0.0.5", "root"),
            con("Pessoal", "", "meu.vps.net", "gustavo"),
        ]
    }

    #[test]
    fn filtra_por_tudo() {
        let l = lista_demo();
        assert_eq!(filtrar(&l, "fafa"), vec![0, 1], "grupo e usuário");
        assert_eq!(filtrar(&l, "cliente"), vec![0, 1], "por grupo");
        assert_eq!(filtrar(&l, "14.141"), vec![0], "por host");
        assert_eq!(filtrar(&l, "sao"), vec![1], "fold: São Paulo");
        assert_eq!(filtrar(&l, "gustavo vps"), vec![2], "várias palavras");
        assert_eq!(filtrar(&l, "  "), vec![0, 1, 2], "vazia mostra tudo");
        assert!(filtrar(&l, "nada").is_empty());
    }

    #[test]
    fn form_mantem_senha() {
        let path = tmp();
        let cofre = MemCofre::default();
        let c = con("A", "", "srv.exemplo.com", "ana");
        cofre.gravar(&c.id, "antiga").unwrap();
        let mut lista = vec![c.clone()];

        let mut f = Form::editar(&c, &cofre);
        assert!(f.tem_senha);
        f.texto[CAMPO_NOME] = "A renomeada".into();
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        assert_eq!(cofre.ler(&c.id).as_deref(), Some("antiga"), "sem senha nova mantém");
        assert_eq!(lista[0].nome, "A renomeada");
        assert_eq!(lista.len(), 1, "editar não duplica");

        f.senha_nova = Some(String::new());
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        assert_eq!(cofre.ler(&c.id).as_deref(), Some("antiga"), "vazia também mantém");

        f.senha_nova = Some("n".into());
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        assert_eq!(cofre.ler(&c.id).as_deref(), Some("n"), "senha nova troca");
        assert_eq!(carregar_de(&path).len(), 1);
        f.senha_nova = Some("SEGREDO123".into());
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        let toml = std::fs::read_to_string(&path).unwrap();
        assert!(!toml.contains("SEGREDO123") && !toml.contains("antiga"), "a senha não vai para o toml");
    }

    #[test]
    fn form_endereco_com_porta() {
        let path = tmp();
        let cofre = MemCofre::default();
        let mut lista = Vec::new();
        let mut f = Form::novo();
        f.texto[CAMPO_HOST] = "1.2.3.4:2222".into();
        f.texto[CAMPO_USUARIO] = "root".into();
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        assert_eq!(lista[0].host, "1.2.3.4");
        assert_eq!(lista[0].porta, 2222);
        let lido = carregar_de(&path);
        assert_eq!((lido[0].host.as_str(), lido[0].porta), ("1.2.3.4", 2222));

        // campo Porta vale quando o endereço não traz porta
        let mut g = Form::novo();
        g.texto[CAMPO_HOST] = "5.6.7.8".into();
        g.texto[CAMPO_PORTA] = "2200".into();
        g.texto[CAMPO_USUARIO] = "root".into();
        salvar_form(&g, &mut lista, &cofre, &path).unwrap();
        assert!(lista.iter().any(|c| c.host == "5.6.7.8" && c.porta == 2200));
    }

    #[test]
    fn form_invalido_nao_salva() {
        let path = tmp();
        let cofre = MemCofre::default();
        let mut lista = Vec::new();
        let mut f = Form::novo();
        f.texto[CAMPO_HOST] = "srv.exemplo.com".into();
        f.texto[CAMPO_USUARIO] = "a;b".into();
        f.senha_nova = Some("segredo".into());
        let e = salvar_form(&f, &mut lista, &cofre, &path).unwrap_err();
        assert!(e.contains("Usuário"), "{e}");
        assert!(lista.is_empty());
        assert!(!path.exists(), "toml intacto");
        assert_eq!(cofre.ler(&f.c.id), None, "cofre intacto");

        f.texto[CAMPO_USUARIO] = "ana".into();
        f.texto[CAMPO_PORTA] = "99999".into();
        assert!(salvar_form(&f, &mut lista, &cofre, &path).unwrap_err().contains("Porta"));
        f.texto[CAMPO_PORTA] = "22".into();
        f.senha_nova = Some("x".repeat(1281));
        assert!(salvar_form(&f, &mut lista, &cofre, &path).unwrap_err().contains("longa"));
        assert!(!path.exists());
    }

    #[test]
    fn nova_conexao_guarda_senha_e_ordena() {
        let path = tmp();
        let cofre = MemCofre::default();
        let mut lista = lista_demo();
        ordenar(&mut lista);
        let mut f = Form::novo();
        f.texto[CAMPO_NOME] = "Nova".into();
        f.texto[CAMPO_GRUPO] = "Aaa".into();
        f.texto[CAMPO_HOST] = "h.exemplo.com".into();
        f.texto[CAMPO_USUARIO] = "u".into();
        f.senha_nova = Some("S3nh@ %&\"ç😀".into());
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        assert_eq!(lista[0].nome, "Nova", "grupo Aaa vem primeiro");
        assert_eq!(cofre.ler(&f.c.id).as_deref(), Some("S3nh@ %&\"ç😀"));
        assert_eq!(carregar_de(&path).len(), 4);
    }

    #[test]
    fn duplicar_leva_a_senha_com_id_novo() {
        let cofre = MemCofre::default();
        let c = con("Matriz", "G", "h.com", "u");
        cofre.gravar(&c.id, "abc").unwrap();
        let f = Form::duplicar(&c, &cofre);
        assert_ne!(f.c.id, c.id);
        assert!(f.novo);
        assert_eq!(f.texto[CAMPO_NOME], "Matriz (cópia)");
        assert_eq!(f.senha_nova.as_deref(), Some("abc"));
    }

    #[test]
    fn itens_agrupam_com_sem_grupo_no_fim() {
        let mut l = lista_demo();
        ordenar(&mut l);
        let v = Vista { lista: l, busca: String::new(), sel: None, form: None, erro: None, rolagem: 0.0 };
        let it = itens(&v);
        assert_eq!(it.len(), 5);
        assert_eq!(it[0], Item::Grupo("Cliente Fafa".into(), 2));
        assert_eq!(it[3], Item::Grupo("Sem grupo".into(), 1));
    }

    #[test]
    fn ha_em_portugues() {
        assert_eq!(ha(0, 1000), "nunca");
        assert_eq!(ha(1000, 1030), "agora");
        assert_eq!(ha(1000, 1000 + 5 * 60), "há 5 min");
        assert_eq!(ha(1000, 1000 + 2 * 3600 + 30), "há 2 h");
        assert_eq!(ha(1000, 1000 + 3 * 86_400), "há 3 d");
    }

    fn chave_tmp() -> String {
        let p = std::env::temp_dir().join(format!("ilhota-chave-{}", novo_id()));
        std::fs::write(&p, "k").unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn trocar_para_nenhuma_apaga_credencial() {
        let path = tmp();
        let cofre = MemCofre::default();
        let c = con("A", "", "srv.exemplo.com", "ana");
        cofre.gravar(&c.id, "antiga").unwrap();
        let mut lista = vec![c.clone()];
        let mut f = Form::editar(&c, &cofre);
        f.c.auth = Auth::Nenhuma;
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        assert_eq!(cofre.ler(&c.id), None);
        assert_eq!(lista[0].auth, Auth::Nenhuma);
    }

    #[test]
    fn trocar_senha_por_chave_sem_frase_apaga_a_senha() {
        let path = tmp();
        let cofre = MemCofre::default();
        let c = con("A", "", "srv.exemplo.com", "ana");
        cofre.gravar(&c.id, "senha-antiga").unwrap();
        let mut lista = vec![c.clone()];
        let mut f = Form::editar(&c, &cofre);
        f.c.auth = Auth::Chave;
        f.texto[CAMPO_SEGREDO] = chave_tmp();
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        assert_eq!(cofre.ler(&c.id), None, "a senha não vira frase");
    }

    #[test]
    fn frase_da_chave_grava_e_mantem() {
        let path = tmp();
        let cofre = MemCofre::default();
        let mut lista = Vec::new();
        let mut f = Form::novo();
        f.c.auth = Auth::Chave;
        f.texto[CAMPO_HOST] = "srv.exemplo.com".into();
        f.texto[CAMPO_USUARIO] = "ana".into();
        f.texto[CAMPO_SEGREDO] = chave_tmp();
        f.frase_nova = Some("frase secreta".into());
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        assert_eq!(cofre.ler(&f.c.id).as_deref(), Some("frase secreta"));
        let toml = std::fs::read_to_string(&path).unwrap();
        assert!(!toml.contains("frase secreta"), "a frase não vai para o toml");

        // editar sem digitar nada mantém a frase
        let c = lista[0].clone();
        let mut g = Form::editar(&c, &cofre);
        assert!(g.tem_frase && !g.tem_senha);
        g.texto[CAMPO_NOME] = "Renomeada".into();
        salvar_form(&g, &mut lista, &cofre, &path).unwrap();
        assert_eq!(cofre.ler(&c.id).as_deref(), Some("frase secreta"));
        // frase vazia digitada também mantém
        g.frase_nova = Some(String::new());
        salvar_form(&g, &mut lista, &cofre, &path).unwrap();
        assert_eq!(cofre.ler(&c.id).as_deref(), Some("frase secreta"));
        // voltar para senha sem digitar: a frase não serve de senha
        g.c.auth = Auth::Senha;
        salvar_form(&g, &mut lista, &cofre, &path).unwrap();
        assert_eq!(cofre.ler(&c.id), None);
    }

    #[test]
    fn falha_no_toml_desfaz_a_credencial() {
        let arq = std::env::temp_dir().join(format!("ilhota-form-falha-{}", novo_id()));
        std::fs::write(&arq, "x").unwrap();
        let path = arq.join("conexoes.toml");
        let cofre = MemCofre::default();
        let c = con("A", "", "srv.exemplo.com", "ana");
        cofre.gravar(&c.id, "antiga").unwrap();
        let mut lista = vec![c.clone()];
        let mut f = Form::editar(&c, &cofre);
        f.senha_nova = Some("nova".into());
        assert!(salvar_form(&f, &mut lista, &cofre, &path).is_err());
        assert_eq!(cofre.ler(&c.id).as_deref(), Some("antiga"));
        // trocar para Nenhuma e falhar: a credencial fica
        let mut g = Form::editar(&c, &cofre);
        g.c.auth = Auth::Nenhuma;
        assert!(salvar_form(&g, &mut lista, &cofre, &path).is_err());
        assert_eq!(cofre.ler(&c.id).as_deref(), Some("antiga"));
        let _ = std::fs::remove_file(&arq);
    }

    #[test]
    fn pc_guarda_o_pareamento_e_aceita_dois_enderecos() {
        let (path, cofre, mut lista) = (tmp(), MemCofre::default(), Vec::new());
        let mut f = Form::novo();
        f.definir_tipo("pc");
        assert_eq!(f.texto[CAMPO_PORTA], "47810");
        assert!(!f.visivel(CAMPO_USUARIO) && !f.visivel(CAMPO_AUTH) && !f.visivel(CAMPO_SEGREDO));
        f.texto[CAMPO_HOST] = "192.168.0.10, casa.exemplo.net".into();
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        // pareou com o formulário de edição já aberto
        let mut f = Form::editar(&lista[0], &cofre);
        lista[0].chave = "abcd".into();
        f.texto[CAMPO_NOME] = "Principal".into();
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        let c = &carregar_de(&path)[0];
        assert_eq!((c.nome.as_str(), c.chave.as_str(), c.sigla()), ("Principal", "abcd", "PC"));
        f.definir_tipo("ssh");
        assert!(f.visivel(CAMPO_USUARIO) && f.c.auth == Auth::Senha);
        assert!(salvar_form(&f, &mut lista, &cofre, &path).is_err(), "vírgula só vale para PC");
    }

    #[test]
    fn rdp_porta_padrao_senha_no_cofre() {
        let path = tmp();
        let cofre = MemCofre::default();
        let mut lista = Vec::new();
        let mut f = Form::novo();
        f.definir_tipo("rdp");
        assert_eq!(f.texto[CAMPO_PORTA], "3389");
        assert_eq!(f.c.auth, Auth::Senha);
        f.texto[CAMPO_HOST] = "10.0.0.1".into();
        f.texto[CAMPO_PORTA] = String::new();
        f.senha_nova = Some("segredo".into());
        // senha salva em RDP exige usuário: sem ele não grava
        assert!(salvar_form(&f, &mut lista, &cofre, &path).is_err());
        f.texto[CAMPO_USUARIO] = "admin".into();
        salvar_form(&f, &mut lista, &cofre, &path).unwrap();
        assert_eq!(lista.len(), 1);
        assert!(lista[0].rdp());
        assert_eq!(lista[0].porta, 3389);
        assert_eq!(detalhe(&lista[0]), "admin@10.0.0.1");
        assert_eq!(cofre.ler(&lista[0].id).as_deref(), Some("segredo"));
        // volta a SSH: a porta padrão acompanha o tipo
        let mut g = Form::editar(&lista[0], &cofre);
        g.definir_tipo("ssh");
        assert_eq!(g.texto[CAMPO_PORTA], "22");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn tab_pula_o_segredo_sem_autenticacao() {
        let mut f = Form::novo();
        f.c.auth = Auth::Nenhuma;
        f.ir_para(CAMPO_AUTH);
        f.proximo(1);
        assert_eq!(f.campo, CAMPO_OBS);
        f.proximo(-1);
        assert_eq!(f.campo, CAMPO_AUTH);
    }
}
