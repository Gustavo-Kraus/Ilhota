//! Lógica da janela "Conexões", igual no Windows e no Linux: o que cada clique e tecla
//! faz com a lista e o formulário. A janela de cada sistema só entrega os eventos.

use super::cofre::{apagar_conexao, Cofre, MemCofre};
use super::desenho::*;
use super::modelo::{carregar_de, ordenar, Auth, Conexao};
use crate::render::{Rect, Renderer};
use std::path::PathBuf;

const VK_ESCAPE: u16 = 0x1B;
const VK_RETURN: u16 = 0x0D;
const VK_TAB: u16 = 0x09;
const VK_DOWN: u16 = 0x28;
const VK_UP: u16 = 0x26;
const VK_LEFT: u16 = 0x25;
const VK_RIGHT: u16 = 0x27;
const VK_SPACE: u16 = 0x20;
const VK_HOME: u16 = 0x24;
const VK_END: u16 = 0x23;
const VK_DELETE: u16 = 0x2E;
const VK_F4: u16 = 0x73;
pub const LARGURA: f32 = 760.0;
pub const ALTURA: f32 = 560.0;
pub const LARGURA_MIN: f32 = 560.0;
pub const ALTURA_MIN: f32 = 440.0;

pub struct Estado {
    pub pal: Pal,
    pub s: f32,
    /// Altura da janela em pixels.
    pub h: f32,
    pub v: Vista,
    pub hits: Vec<(Rect, Acao)>,
    pub hover: Option<Acao>,
    pub cofre: Box<dyn Cofre>,
    pub path: PathBuf,
    /// Algo mudou: a janela precisa ser pintada de novo.
    pub sujo: bool,
}

/// O que fazer fora do empréstimo do estado (outras janelas, conectar).
pub enum Efeito {
    Nada,
    Conectar(String),
    EscolherChave,
}

impl Estado {
    pub fn novo(pal: Pal, s: f32, cofre: Box<dyn Cofre>) -> Self {
        let path = super::modelo::arquivo();
        let mut lista = carregar_de(&path);
        ordenar(&mut lista);
        let v = Vista { lista, busca: String::new(), sel: None, form: None, erro: None, rolagem: 0.0 };
        Estado { pal, s, h: 0.0, v, hits: Vec::new(), hover: None, cofre, path, sujo: true }
    }

    fn invalidar(&mut self) {
        self.sujo = true;
    }

    pub fn desenhar(&mut self, r: &mut Renderer) {
        self.h = r.height as f32;
        let max = max_rolagem(&self.v, self.s, self.h);
        self.v.rolagem = self.v.rolagem.clamp(0.0, max);
        self.hits = desenhar(r, &self.pal, &self.v, self.hover);
    }

    pub fn acao_em(&self, x: f32, y: f32) -> Option<Acao> {
        self.hits.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, a)| *a)
    }

    pub fn recarregar(&mut self) {
        let id = self.v.sel.and_then(|i| self.v.lista.get(i)).map(|c| c.id.clone());
        let mut l = carregar_de(&self.path);
        ordenar(&mut l);
        self.v.lista = l;
        self.v.sel = id.and_then(|id| self.v.lista.iter().position(|c| c.id == id));
    }

    fn selecionar_id(&mut self, id: &str) {
        self.v.sel = self.v.lista.iter().position(|c| c.id == id);
    }

    pub fn sel_conexao(&self) -> Option<Conexao> {
        self.v.sel.and_then(|i| self.v.lista.get(i)).cloned()
    }

    fn nova(&mut self) {
        self.v.erro = None;
        self.v.form = Some(Form::novo());
    }

    pub fn editar(&mut self, i: usize) {
        if let Some(c) = self.v.lista.get(i) {
            self.v.erro = None;
            self.v.form = Some(Form::editar(c, self.cofre.as_ref()));
        }
    }

    pub fn duplicar(&mut self, i: usize) {
        if let Some(c) = self.v.lista.get(i) {
            self.v.erro = None;
            self.v.form = Some(Form::duplicar(c, self.cofre.as_ref()));
        }
    }

    fn salvar(&mut self) {
        if self.v.form.is_none() {
            return;
        }
        // a lista é relida do disco: o lançador pode ter gravado o `ultimo_uso` desde a última leitura
        let (antes, sel) = (self.v.lista.clone(), self.v.sel);
        self.recarregar();
        let Some(f) = self.v.form.as_ref() else { return };
        let id = f.c.id.clone();
        match salvar_form(f, &mut self.v.lista, self.cofre.as_ref(), &self.path) {
            Ok(()) => {
                self.v.form = None;
                self.v.erro = None;
                self.selecionar_id(&id);
            }
            Err(e) => {
                // ler o disco pode ter falhado (lista vazia): a tela volta à lista que tinha
                self.v.lista = antes;
                self.v.sel = sel;
                self.v.erro = Some(e);
            }
        }
    }

    pub fn apagar(&mut self, i: usize) {
        let Some(c) = self.v.lista.get(i).cloned() else { return };
        let mut nova = self.v.lista.clone();
        match apagar_conexao(&mut nova, &c.id, self.cofre.as_ref(), &self.path) {
            Ok(()) => {
                self.v.lista = nova;
                self.v.sel = None;
                self.v.erro = None;
            }
            Err(e) => self.v.erro = Some(e),
        }
    }

    /// Clique/ação numa área desenhada.
    pub fn agir(&mut self, a: Acao) -> Efeito {
        match a {
            Acao::Linha(i) => self.v.sel = Some(i),
            Acao::Nova => self.nova(),
            Acao::Buscar => {}
            Acao::Campo(i) => {
                if let Some(f) = self.v.form.as_mut() {
                    f.ir_para(i);
                }
            }
            Acao::Tipo(t) => {
                if let Some(f) = self.v.form.as_mut() {
                    f.definir_tipo(t);
                    f.ir_para(CAMPO_TIPO);
                }
            }
            Acao::Auth(a) => {
                if let Some(f) = self.v.form.as_mut() {
                    f.c.auth = a;
                    // o campo de frase/segredo pode ter sumido com a troca: foco volta para a autenticação
                    f.ir_para(CAMPO_AUTH);
                }
            }
            Acao::EscolherChave => return Efeito::EscolherChave,
            Acao::Salvar => self.salvar(),
            Acao::Cancelar => {
                self.v.form = None;
                self.v.erro = None;
            }
        }
        self.invalidar();
        Efeito::Nada
    }

    fn rolar_ate_sel(&mut self) {
        if let Some(i) = self.v.sel {
            self.v.rolagem = rolar_para(&self.v, i, self.s, self.h);
        }
    }

    /// Setas na lista: anda pela ordem em que as linhas aparecem.
    fn mover_sel(&mut self, delta: i32) {
        let ordem: Vec<usize> = itens(&self.v).into_iter().filter_map(|i| if let Item::Con(c) = i { Some(c) } else { None }).collect();
        if ordem.is_empty() {
            return;
        }
        let pos = self.v.sel.and_then(|s| ordem.iter().position(|&i| i == s));
        let novo = match pos {
            None => if delta > 0 { 0 } else { ordem.len() - 1 },
            Some(p) => (p as i32 + delta).clamp(0, ordem.len() as i32 - 1) as usize,
        };
        self.v.sel = Some(ordem[novo]);
        self.rolar_ate_sel();
    }

    pub fn caractere(&mut self, ch: u32) {
        // emoji (duas metades UTF-16): edit_char junta
        if let Some(f) = self.v.form.as_mut() {
            let caret = f.caret;
            let mut novo = caret;
            if let Some(t) = f.texto_ativo() {
                crate::edit_char(t, &mut novo, ch);
            }
            f.caret = novo;
        } else if ch == 0x0E {
            self.nova();
        } else if ch >= 0x20 || ch == 0x08 || ch == 0x16 {
            let mut caret = self.v.busca.chars().count();
            crate::edit_char(&mut self.v.busca, &mut caret, ch);
            self.v.rolagem = 0.0;
            // a seleção segue o primeiro resultado
            self.v.sel = filtrar(&self.v.lista, &self.v.busca).first().copied();
        }
        self.invalidar();
    }

    /// `vk`: código do Windows. Devolve (tratou, efeito).
    pub fn tecla(&mut self, vk: u16, ctrl: bool, shift: bool) -> (bool, Efeito) {
        if ctrl && vk == b'N' as u16 && self.v.form.is_none() {
            self.nova();
            self.invalidar();
            return (true, Efeito::Nada);
        }
        if self.v.form.is_some() {
            let mut efeito = Efeito::Nada;
            let f = self.v.form.as_mut().unwrap();
            let campo = f.campo;
            match vk {
                v if v == VK_ESCAPE => {
                    self.v.form = None;
                    self.v.erro = None;
                }
                v if v == VK_RETURN => self.salvar(),
                v if v == VK_TAB || v == VK_DOWN || v == VK_UP => f.proximo(if v == VK_UP || (v == VK_TAB && shift) { -1 } else { 1 }),
                v if (v == VK_LEFT || v == VK_RIGHT || v == VK_SPACE) && campo == CAMPO_TIPO => {
                    let n = TIPOS.len();
                    let p = TIPOS.iter().position(|t| t.0 == f.c.tipo).unwrap_or(0);
                    f.definir_tipo(TIPOS[(p + if vk == VK_LEFT { n - 1 } else { 1 }) % n].0);
                }
                v if (v == VK_LEFT || v == VK_RIGHT) && campo == CAMPO_AUTH => {
                    let ordem = [Auth::Senha, Auth::Chave, Auth::Nenhuma];
                    let p = ordem.iter().position(|a| *a == f.c.auth).unwrap_or(0) as i32;
                    f.c.auth = ordem[(p + if v == VK_LEFT { -1 } else { 1 }).clamp(0, 2) as usize];
                }
                v if v == VK_LEFT => f.caret = f.caret.saturating_sub(1),
                v if v == VK_RIGHT => {
                    let n = f.texto_ativo().map(|t| t.chars().count()).unwrap_or(0);
                    f.caret = (f.caret + 1).min(n);
                }
                v if v == VK_HOME => f.caret = 0,
                v if v == VK_END => f.caret = f.texto_ativo().map(|t| t.chars().count()).unwrap_or(0),
                v if v == VK_DELETE => {
                    let caret = f.caret;
                    if let Some(t) = f.texto_ativo() {
                        let mut c: Vec<char> = t.chars().collect();
                        if caret < c.len() {
                            c.remove(caret);
                            *t = c.into_iter().collect();
                        }
                    }
                }
                v if v == VK_SPACE && campo == CAMPO_AUTH => {}
                v if v == VK_F4 && campo == CAMPO_SEGREDO && f.c.auth == Auth::Chave => efeito = Efeito::EscolherChave,
                _ => return (false, Efeito::Nada),
            }
            self.invalidar();
            return (true, efeito);
        }
        match vk {
            v if v == VK_ESCAPE => {
                if !self.v.busca.is_empty() {
                    self.v.busca.clear();
                    self.v.rolagem = 0.0;
                    self.invalidar();
                    return (true, Efeito::Nada);
                }
                (false, Efeito::Nada)
            }
            v if v == VK_RETURN => match self.sel_conexao() {
                Some(c) => (true, Efeito::Conectar(c.id)),
                None => (true, Efeito::Nada),
            },
            v if v == VK_DOWN || v == VK_UP => {
                self.mover_sel(if v == VK_DOWN { 1 } else { -1 });
                self.invalidar();
                (true, Efeito::Nada)
            }
            _ => (false, Efeito::Nada),
        }
    }

    /// Botão direito: seleciona a linha e diz qual foi.
    pub fn linha_do_menu(&mut self, x: f32, y: f32) -> Option<usize> {
        let Some(Acao::Linha(i)) = self.acao_em(x, y).filter(|_| self.v.form.is_none()) else { return None };
        self.v.sel = Some(i);
        self.invalidar();
        Some(i)
    }

    pub fn passar_mouse(&mut self, a: Option<Acao>) {
        if a != self.hover {
            self.hover = a;
            self.invalidar();
        }
    }

    pub fn roda(&mut self, dentes: f32) {
        if self.v.form.is_none() {
            self.v.rolagem -= dentes * 64.0 * self.s;
            self.invalidar();
        }
    }

    pub fn chave_escolhida(&mut self, p: String) {
        if let Some(f) = self.v.form.as_mut() {
            f.texto[CAMPO_SEGREDO] = p;
            f.ir_para(CAMPO_SEGREDO);
        }
        self.invalidar();
    }

    pub fn conectou(&mut self, res: Result<(), String>) {
        match res {
            Ok(()) => {
                self.v.erro = None;
                self.recarregar(); // "há X" e a ordem mudam
            }
            Err(m) => self.v.erro = Some(m),
        }
        self.invalidar();
    }
}

/// Dados falsos das imagens de teste: nada vem do arquivo nem do cofre do usuário.
fn dados_falsos() -> (Vec<Conexao>, MemCofre) {
    let agora = super::modelo::agora();
    let mk = |id: &str, nome: &str, grupo: &str, host: &str, porta: u16, usuario: &str, uso: i64| Conexao {
        id: id.into(),
        tipo: "ssh".into(),
        nome: nome.into(),
        grupo: grupo.into(),
        host: host.into(),
        porta,
        usuario: usuario.into(),
        auth: Auth::Senha,
        chave: String::new(),
        obs: "Servidor de aplicação".into(),
        ultimo_uso: uso,
    };
    let mut lista = vec![
        mk("demo-matriz", "Matriz · Fafa", "Cliente Fafa", "200.14.141.7", 22, "fafa", agora - 2 * 3600 - 30),
        mk("demo-filial", "Filial São Paulo", "Cliente Fafa", "10.20.0.5", 2222, "root", agora - 3 * 86_400 - 60),
        mk("demo-vps", "VPS pessoal", "", "meu-vps.exemplo.net", 22, "admin", 0),
    ];
    ordenar(&mut lista);
    let cofre = MemCofre::default();
    let _ = cofre.gravar("demo-matriz", "senha-falsa-de-teste");
    (lista, cofre)
}

/// `--conexoes-snapshot <pasta>`: `70-conexoes.png` e `71-conexao-editar.png`,
/// sem janela, com dados falsos (não lê o conexoes.toml nem o cofre do usuário).
pub fn snapshot(dir: &str) -> Result<(), String> {
    let _ = std::fs::create_dir_all(dir);
    let s = 1.5;
    let (lista, cofre) = dados_falsos();
    let mut r = Renderer::new((LARGURA * s) as i32, (ALTURA * s) as i32, s, "Segoe UI Variable Text").map_err(|e| format!("{e:?}"))?;
    let pal = Pal::new(crate::ui::COR_DESTAQUE_PADRAO);
    let sel = lista.iter().position(|c| c.id == "demo-matriz");
    let mut v = Vista { lista, busca: String::new(), sel, form: None, erro: None, rolagem: 0.0 };
    // cada quadro termina no save_png; o primeiro aquece as fontes
    for _ in 0..2 {
        desenhar(&mut r, &pal, &v, None);
        r.save_png(&format!("{dir}/70-conexoes.png")).map_err(|e| format!("{e:?}"))?;
    }

    let c = v.lista.iter().find(|c| c.id == "demo-matriz").cloned().ok_or("sem dados")?;
    let mut f = Form::editar(&c, &cofre);
    f.ir_para(CAMPO_SEGREDO);
    v.form = Some(f);
    for _ in 0..2 {
        desenhar(&mut r, &pal, &v, None);
        r.save_png(&format!("{dir}/71-conexao-editar.png")).map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}
